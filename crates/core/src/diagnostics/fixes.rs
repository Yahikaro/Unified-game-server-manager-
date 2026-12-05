//! Applying fixes with a journal so they can be rolled back and undone.
//!
//! Journal layout: `<journal_root>/<id>/record.json` (the [`FixRecord`] plus
//! what is needed to undo it) and `<journal_root>/<id>/files/<n>` (copies of
//! files whose content the fix changes). The journal is written before
//! anything is touched, so even a crash mid-fix leaves an undoable record.

use super::{Fix, kv, now_rfc3339};
use crate::fsutil::write_atomic;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const RECORD_FILE: &str = "record.json";
const FILES_DIR: &str = "files";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixRecord {
    /// Journal id: UTC timestamp plus a counter; sorts chronologically.
    pub id: String,
    pub fix: Fix,
    /// RFC 3339, UTC.
    pub applied_at: String,
    pub journal_dir: PathBuf,
}

/// Permission state of a file before the fix.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PermState {
    readonly: bool,
    /// Full Unix mode bits, so undo restores them exactly.
    #[serde(default)]
    unix_mode: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedFile {
    path: PathBuf,
    /// Name of the content copy under `files/`; `None` if only flags change.
    copy: Option<String>,
    perm: PermState,
}

/// What `record.json` holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    record: FixRecord,
    files: Vec<SavedFile>,
    /// Directories the fix creates, outermost first.
    created_dirs: Vec<PathBuf>,
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |e| Error::io(path, e)
}

fn perm_state(meta: &std::fs::Metadata) -> PermState {
    #[cfg(unix)]
    let unix_mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode())
    };
    #[cfg(not(unix))]
    let unix_mode = None;
    PermState {
        readonly: meta.permissions().readonly(),
        unix_mode,
    }
}

fn restore_perm(path: &Path, state: &PermState) -> std::io::Result<()> {
    let mut perm = std::fs::metadata(path)?.permissions();
    #[cfg(unix)]
    if let Some(mode) = state.unix_mode {
        use std::os::unix::fs::PermissionsExt;
        perm.set_mode(mode);
        return std::fs::set_permissions(path, perm);
    }
    perm.set_readonly(state.readonly);
    std::fs::set_permissions(path, perm)
}

/// Clear the read-only state: owner write bit on Unix (not world-writable),
/// the read-only attribute on Windows.
fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut perm = std::fs::metadata(path)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        perm.set_mode(perm.mode() | 0o200);
    }
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)] // Windows: just the attribute.
    perm.set_readonly(false);
    std::fs::set_permissions(path, perm)
}

/// Overwrite a file in place (keeps its attributes, ACLs and hard links).
fn write_in_place(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).truncate(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn new_journal_dir(journal_root: &Path) -> Result<(String, PathBuf)> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    std::fs::create_dir_all(journal_root).map_err(io_err(journal_root))?;
    let stamp = time::OffsetDateTime::now_utc()
        .format(time::macros::format_description!(
            "[year][month][day]T[hour][minute][second][subsecond digits:3]Z"
        ))
        .unwrap_or_default();
    loop {
        let id = format!("{stamp}-{:06}", COUNTER.fetch_add(1, Ordering::Relaxed) % 1_000_000);
        let dir = journal_root.join(&id);
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok((id, dir)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::io(&dir, e)),
        }
    }
}

fn write_journal(dir: &Path, journal: &Journal) -> Result<()> {
    let path = dir.join(RECORD_FILE);
    let json = serde_json::to_vec_pretty(journal).map_err(|e| Error::Json {
        path: path.clone(),
        source: e,
    })?;
    write_atomic(&path, &json)
}

fn read_journal(dir: &Path) -> Result<Journal> {
    let path = dir.join(RECORD_FILE);
    let bytes = std::fs::read(&path).map_err(io_err(&path))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Json { path, source: e })
}

fn require_absolute(p: &Path) -> Result<()> {
    if p.is_absolute() {
        Ok(())
    } else {
        Err(Error::op(
            "fix_failed_rolled_back",
            format!("path is not absolute: {}", p.display()),
        ))
    }
}

fn stale(detail: impl Into<String>) -> Error {
    Error::op("fix_stale", detail)
}

/// Record the current state of everything the fix touches and copy files
/// whose content changes into the journal. Fails with `fix_stale` if the
/// world no longer matches what the fix expects.
fn prepare(fix: &Fix, dir: &Path) -> Result<(Vec<SavedFile>, Vec<PathBuf>)> {
    match fix {
        Fix::EditKeyValue { file, key, from, .. } => {
            require_absolute(file)?;
            let meta = std::fs::metadata(file).map_err(|_| stale(format!("{} no longer exists", file.display())))?;
            let bytes = std::fs::read(file).map_err(io_err(file))?;
            let current = kv::get_value(&bytes, key).unwrap_or_default();
            if current != *from {
                return Err(stale(format!("{key} is now {current:?}, expected {from:?}")));
            }
            let files_dir = dir.join(FILES_DIR);
            std::fs::create_dir_all(&files_dir).map_err(io_err(&files_dir))?;
            let copy = files_dir.join("0");
            std::fs::write(&copy, &bytes).map_err(io_err(&copy))?;
            Ok((
                vec![SavedFile {
                    path: file.clone(),
                    copy: Some("0".into()),
                    perm: perm_state(&meta),
                }],
                vec![],
            ))
        }
        Fix::ClearReadOnly { paths } => {
            let mut saved = Vec::new();
            for p in paths {
                require_absolute(p)?;
                let meta = std::fs::metadata(p).map_err(|_| stale(format!("{} no longer exists", p.display())))?;
                saved.push(SavedFile {
                    path: p.clone(),
                    copy: None,
                    perm: perm_state(&meta),
                });
            }
            Ok((saved, vec![]))
        }
        Fix::CreateDirectory { path } => {
            require_absolute(path)?;
            if path.exists() && !path.is_dir() {
                return Err(stale(format!("{} exists and is not a directory", path.display())));
            }
            let mut created: Vec<PathBuf> = path.ancestors().take_while(|a| !a.exists()).map(Path::to_path_buf).collect();
            created.reverse();
            Ok((vec![], created))
        }
    }
}

/// Test seam: called after each step of applying; an error simulates a
/// failure at that point.
type StepHook<'a> = &'a dyn Fn(usize) -> std::io::Result<()>;

fn apply_steps(fix: &Fix, hook: StepHook) -> std::io::Result<()> {
    match fix {
        Fix::EditKeyValue { file, key, to, .. } => {
            let bytes = std::fs::read(file)?;
            write_in_place(file, &kv::set_value(&bytes, key, to))?;
            hook(0)
        }
        Fix::ClearReadOnly { paths } => {
            for (i, p) in paths.iter().enumerate() {
                make_writable(p)?;
                hook(i)?;
            }
            Ok(())
        }
        Fix::CreateDirectory { path } => {
            std::fs::create_dir_all(path)?;
            hook(0)
        }
    }
}

/// Put back everything recorded in the journal. Best effort: every step is
/// tried; the first error is reported.
fn revert(dir: &Path, journal: &Journal) -> std::io::Result<()> {
    let mut first_err = None;
    let mut note = |r: std::io::Result<()>| {
        if let Err(e) = r {
            first_err.get_or_insert(e);
        }
    };
    for f in &journal.files {
        if let Some(copy) = &f.copy {
            note(std::fs::read(dir.join(FILES_DIR).join(copy)).and_then(|bytes| {
                // The file may have been made read-only meanwhile; the original
                // flags are restored right after.
                let _ = make_writable(&f.path);
                write_in_place(&f.path, &bytes)
            }));
        }
        note(restore_perm(&f.path, &f.perm));
    }
    for d in journal.created_dirs.iter().rev() {
        // Only remove what is still there and empty; never delete content.
        if d.is_dir() && std::fs::read_dir(d).map(|mut it| it.next().is_none()).unwrap_or(false) {
            note(std::fs::remove_dir(d));
        }
    }
    first_err.map_or(Ok(()), Err)
}

/// Apply `fix`, journaling it under `journal_root`. On failure everything is
/// rolled back and `fix_failed_rolled_back` is returned; if the files no
/// longer match the fix, `fix_stale`.
pub fn apply_fix(fix: &Fix, journal_root: &Path) -> Result<FixRecord> {
    apply_fix_with(fix, journal_root, &|_| Ok(()))
}

fn apply_fix_with(fix: &Fix, journal_root: &Path, hook: StepHook) -> Result<FixRecord> {
    let (id, dir) = new_journal_dir(journal_root)?;
    let discard = |e: Error| {
        let _ = std::fs::remove_dir_all(&dir);
        e
    };
    let (files, created_dirs) = prepare(fix, &dir).map_err(discard)?;
    let journal = Journal {
        record: FixRecord {
            id,
            fix: fix.clone(),
            applied_at: now_rfc3339(),
            journal_dir: dir.clone(),
        },
        files,
        created_dirs,
    };
    write_journal(&dir, &journal).map_err(discard)?;

    if let Err(e) = apply_steps(fix, hook) {
        return match revert(&dir, &journal) {
            Ok(()) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(Error::op("fix_failed_rolled_back", e.to_string()))
            }
            // Keep the journal so the user can still undo by hand.
            Err(re) => Err(Error::op("fix_failed_rolled_back", format!("{e}; rollback incomplete: {re}"))),
        };
    }
    tracing::info!(id = %journal.record.id, fix = ?fix, "diagnostics fix applied");
    Ok(journal.record)
}

/// Journal directory of `id`, refusing ids that could escape `journal_root`.
fn journal_dir_of(journal_root: &Path, id: &str) -> Option<PathBuf> {
    let valid = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    valid.then(|| journal_root.join(id))
}

/// Revert a previously applied fix and delete its journal.
pub fn undo_fix(journal_root: &Path, id: &str) -> Result<()> {
    let dir = journal_dir_of(journal_root, id)
        .filter(|d| d.join(RECORD_FILE).is_file())
        .ok_or_else(|| Error::op("fix_undo_missing", id.to_string()))?;
    let journal = read_journal(&dir)?;
    revert(&dir, &journal).map_err(io_err(&dir))?;
    std::fs::remove_dir_all(&dir).map_err(io_err(&dir))?;
    tracing::info!(id, "diagnostics fix undone");
    Ok(())
}

/// Applied fixes that can still be undone, newest first.
pub fn list_fixes(journal_root: &Path) -> Vec<FixRecord> {
    let Ok(entries) = std::fs::read_dir(journal_root) else {
        return Vec::new();
    };
    let mut records: Vec<FixRecord> = entries
        .flatten()
        .filter_map(|e| read_journal(&e.path()).ok())
        .map(|j| j.record)
        .collect();
    records.sort_by(|a, b| b.id.cmp(&a.id));
    records
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let journal = tmp.path().join("journal");
        (tmp, journal)
    }

    fn edit(file: &Path, from: &str, to: &str) -> Fix {
        Fix::EditKeyValue {
            file: file.to_path_buf(),
            key: "port".into(),
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn edit_key_value_apply_and_undo_preserves_bytes() {
        let (tmp, journal) = setup();
        let file = tmp.path().join("server.properties");
        let original = b"\xEF\xBB\xBF# Server settings\r\nmax-players=10\r\nport = 27000\r\n; trailing comment\r\n";
        std::fs::write(&file, original).unwrap();

        let rec = apply_fix(&edit(&file, "27000", "27001"), &journal).unwrap();
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"\xEF\xBB\xBF# Server settings\r\nmax-players=10\r\nport = 27001\r\n; trailing comment\r\n"
        );
        assert!(rec.journal_dir.join("record.json").is_file());
        assert_eq!(std::fs::read(rec.journal_dir.join("files/0")).unwrap(), original);
        assert_eq!(list_fixes(&journal), vec![rec.clone()]);

        undo_fix(&journal, &rec.id).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), original);
        assert!(!rec.journal_dir.exists());
        assert!(list_fixes(&journal).is_empty());
        assert_eq!(undo_fix(&journal, &rec.id).unwrap_err().code(), "fix_undo_missing");
    }

    #[test]
    fn edit_key_value_appends_missing_key() {
        let (tmp, journal) = setup();
        let file = tmp.path().join("server.properties");
        std::fs::write(&file, "max-players=10\n").unwrap();
        apply_fix(&edit(&file, "", "27001"), &journal).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "max-players=10\nport=27001\n");
    }

    #[test]
    fn stale_value_is_refused_without_changes() {
        let (tmp, journal) = setup();
        let file = tmp.path().join("server.properties");
        std::fs::write(&file, "port=27005\n").unwrap();
        let err = apply_fix(&edit(&file, "27000", "27001"), &journal).unwrap_err();
        assert_eq!(err.code(), "fix_stale");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "port=27005\n");
        assert!(list_fixes(&journal).is_empty());
        assert_eq!(std::fs::read_dir(&journal).unwrap().count(), 0, "journal dir left behind");

        let missing = tmp.path().join("nope.properties");
        assert_eq!(
            apply_fix(&edit(&missing, "1", "2"), &journal).unwrap_err().code(),
            "fix_stale"
        );
    }

    #[test]
    fn failure_after_edit_rolls_back() {
        let (tmp, journal) = setup();
        let file = tmp.path().join("server.properties");
        std::fs::write(&file, "port=27000\n").unwrap();
        let err = apply_fix_with(&edit(&file, "27000", "27001"), &journal, &|_| {
            Err(std::io::Error::other("injected"))
        })
        .unwrap_err();
        assert_eq!(err.code(), "fix_failed_rolled_back");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "port=27000\n");
        assert!(list_fixes(&journal).is_empty());
    }

    fn set_readonly(p: &Path, ro: bool) {
        let mut perm = std::fs::metadata(p).unwrap().permissions();
        perm.set_readonly(ro);
        std::fs::set_permissions(p, perm).unwrap();
    }

    fn is_readonly(p: &Path) -> bool {
        std::fs::metadata(p).unwrap().permissions().readonly()
    }

    #[test]
    fn clear_readonly_apply_and_undo() {
        let (tmp, journal) = setup();
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        set_readonly(&a, true);
        set_readonly(&b, true);
        let fix = Fix::ClearReadOnly {
            paths: vec![a.clone(), b.clone()],
        };
        let rec = apply_fix(&fix, &journal).unwrap();
        assert!(!is_readonly(&a) && !is_readonly(&b));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Only the owner gains write access.
            assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o022, 0);
        }
        undo_fix(&journal, &rec.id).unwrap();
        assert!(is_readonly(&a) && is_readonly(&b));
        set_readonly(&a, false);
        set_readonly(&b, false);
    }

    #[test]
    fn clear_readonly_partial_failure_rolls_back() {
        let (tmp, journal) = setup();
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        set_readonly(&a, true);
        set_readonly(&b, true);
        let fix = Fix::ClearReadOnly {
            paths: vec![a.clone(), b.clone()],
        };
        let hook = |i: usize| {
            if i == 1 {
                Err(std::io::Error::other("injected"))
            } else {
                Ok(())
            }
        };
        let err = apply_fix_with(&fix, &journal, &hook).unwrap_err();
        assert_eq!(err.code(), "fix_failed_rolled_back");
        assert!(is_readonly(&a) && is_readonly(&b));
        set_readonly(&a, false);
        set_readonly(&b, false);
    }

    #[test]
    fn create_directory_apply_and_undo() {
        let (tmp, journal) = setup();
        let target = tmp.path().join("srv").join("world").join("region");
        std::fs::create_dir(tmp.path().join("srv")).unwrap();
        let rec = apply_fix(&Fix::CreateDirectory { path: target.clone() }, &journal).unwrap();
        assert!(target.is_dir());
        undo_fix(&journal, &rec.id).unwrap();
        assert!(!tmp.path().join("srv").join("world").exists());
        assert!(tmp.path().join("srv").is_dir(), "pre-existing dir must stay");
    }

    #[test]
    fn create_directory_undo_keeps_non_empty_dirs() {
        let (tmp, journal) = setup();
        let target = tmp.path().join("world");
        let rec = apply_fix(&Fix::CreateDirectory { path: target.clone() }, &journal).unwrap();
        std::fs::write(target.join("level.dat"), "data").unwrap();
        undo_fix(&journal, &rec.id).unwrap();
        assert!(target.join("level.dat").is_file());
    }

    #[test]
    fn create_directory_failure_rolls_back() {
        let (tmp, journal) = setup();
        let blocker = tmp.path().join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        // Parent is a regular file: create_dir_all fails.
        let err = apply_fix(
            &Fix::CreateDirectory {
                path: blocker.join("sub"),
            },
            &journal,
        )
        .unwrap_err();
        assert_eq!(err.code(), "fix_failed_rolled_back");
        // Something in the way of the target itself: stale.
        let err = apply_fix(&Fix::CreateDirectory { path: blocker.clone() }, &journal).unwrap_err();
        assert_eq!(err.code(), "fix_stale");
        // Partially created dirs are removed on rollback.
        let deep = tmp.path().join("x").join("y");
        let hook = |_| Err(std::io::Error::other("injected"));
        let err = apply_fix_with(&Fix::CreateDirectory { path: deep }, &journal, &hook).unwrap_err();
        assert_eq!(err.code(), "fix_failed_rolled_back");
        assert!(!tmp.path().join("x").exists());
    }

    #[test]
    fn relative_paths_are_refused() {
        let (_tmp, journal) = setup();
        let err = apply_fix(
            &Fix::CreateDirectory {
                path: "relative/dir".into(),
            },
            &journal,
        )
        .unwrap_err();
        assert_eq!(err.code(), "fix_failed_rolled_back");
        assert!(!Path::new("relative").exists());
    }

    #[test]
    fn list_is_newest_first_and_undo_rejects_bad_ids() {
        let (tmp, journal) = setup();
        let r1 = apply_fix(
            &Fix::CreateDirectory {
                path: tmp.path().join("a"),
            },
            &journal,
        )
        .unwrap();
        let r2 = apply_fix(
            &Fix::CreateDirectory {
                path: tmp.path().join("b"),
            },
            &journal,
        )
        .unwrap();
        let ids: Vec<_> = list_fixes(&journal).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, [r2.id.clone(), r1.id.clone()]);
        for bad in ["", "..", "../journal", "a/b"] {
            assert_eq!(undo_fix(&journal, bad).unwrap_err().code(), "fix_undo_missing");
        }
        assert!(list_fixes(&tmp.path().join("missing")).is_empty());
    }

    #[test]
    fn fix_serializes_with_kind_tag() {
        let json = serde_json::to_value(Fix::ClearReadOnly { paths: vec![] }).unwrap();
        assert_eq!(json, serde_json::json!({"kind": "clear_read_only", "paths": []}));
        let json = serde_json::to_value(edit(Path::new("/f"), "1", "2")).unwrap();
        assert_eq!(json["kind"], "edit_key_value");
    }
}
