//! Journaled, rollback-able execution of an [`ApplyPlan`](super::ApplyPlan)'s
//! file operations on a server directory. See `docs/architecture/09-modding.md`
//! ("Процесс изменения модов (транзакция)").
//!
//! One call to [`apply`] is one transaction:
//!
//! 1. **Preflight** — every path is validated and every `Put` source is hashed
//!    before anything is written anywhere.
//! 2. **Backup** — the original state of every path the plan touches is saved to
//!    `<backup_root>/<yyyyMMdd-HHmmss>-<hex6>/` (`files/`, `manifest.json`), then
//!    `journal.json` is written with state `applying`.
//! 3. **Apply** — ops run in order; `Put` stages into `<dest>.ugsm-new` and is
//!    renamed over the destination after its hash is verified. The journal
//!    tracks progress and the directories the transaction created.
//! 4. **Rollback** on any failure: the manifest state is restored and verified.
//!
//! A crash during step 3 leaves the journal in `applying`;
//! [`recover_interrupted`] rolls such transactions back at the next start.
//! [`restore_backup`] undoes a committed transaction on request, and
//! [`prune_backups`] keeps the number of stored backups bounded.
//!
//! Callers must run at most one of these functions at a time for a given
//! server (the server must also be stopped).

use super::FileOp;
use crate::{Error, Result, fsutil};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

const MANIFEST: &str = "manifest.json";
const JOURNAL: &str = "journal.json";
const FILES_DIR: &str = "files";
/// Suffix of the staging file a `Put`/`WriteText` writes before renaming it into place.
const STAGING_SUFFIX: &str = ".ugsm-new";
/// Suffix of the temporary file a restore writes before renaming it into place.
const RESTORE_SUFFIX: &str = ".ugsm-restore";
const FORMAT_VERSION: u32 = 1;

/// Options of [`apply`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxOptions {
    /// Where backups of this server's mod changes live: `<backups>/<server-id>/mods`.
    pub backup_root: PathBuf,
    /// Test hook: fail (and roll back) once this many ops have been applied.
    #[doc(hidden)]
    pub fail_after_ops: Option<usize>,
}

impl TxOptions {
    pub fn new(backup_root: impl Into<PathBuf>) -> Self {
        Self {
            backup_root: backup_root.into(),
            fail_after_ops: None,
        }
    }
}

/// Result of a committed transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApplyReport {
    /// The backup of the original state; pass it to [`restore_backup`] to undo.
    pub backup_dir: PathBuf,
    pub ops_applied: usize,
    /// Touched paths that existed before and were copied into the backup.
    pub files_backed_up: usize,
}

/// Why [`apply`] did not commit.
#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    /// Rejected before any change; the server directory was not touched.
    #[error("{0}")]
    Preflight(Error),
    /// Applying failed; the server was restored to its original state.
    #[error("{error} (changes rolled back)")]
    RolledBack { backup_dir: PathBuf, error: Error },
    /// Applying failed and so did the rollback; the backup in `backup_dir`
    /// holds the original files for a manual restore.
    #[error("{error}; rollback failed: {rollback_error}")]
    RollbackFailed {
        backup_dir: PathBuf,
        error: Error,
        rollback_error: Error,
    },
}

impl ApplyError {
    /// Stable machine-readable code (localization key suffix).
    pub fn code(&self) -> &'static str {
        match self {
            ApplyError::Preflight(e) | ApplyError::RolledBack { error: e, .. } => e.code(),
            ApplyError::RollbackFailed { .. } => "mods_rollback_failed",
        }
    }
}

/// State of a transaction as recorded in its journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TxState {
    /// Ops are being applied (or the app crashed while applying them).
    Applying,
    Committed,
    RolledBack,
    /// Rollback/undo could not restore everything; needs manual attention.
    RollbackFailed,
    /// A committed transaction undone by [`restore_backup`].
    Undone,
    /// Never written to a journal: the backup directory has no readable
    /// journal (crash while the backup was being made). The server was not
    /// touched; [`prune_backups`] deletes such directories.
    Incomplete,
}

/// One stored backup, as listed by [`list_backups`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupInfo {
    pub dir: PathBuf,
    pub state: TxState,
    /// UTC, `yyyy-MM-ddTHH:mm:ss.nnnnnnnnnZ`; empty if the manifest is unreadable.
    pub created_at: String,
    /// Number of paths the transaction touched.
    pub touched: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Manifest {
    version: u32,
    created_at: String,
    server_root: PathBuf,
    entries: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ManifestEntry {
    /// Relative to the server root, `/`-separated.
    path: String,
    existed: bool,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    readonly: bool,
    /// Unix permission bits of the original file, restored with it.
    #[serde(default)]
    unix_mode: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Journal {
    state: TxState,
    ops_total: usize,
    ops_done: usize,
    /// Directories (relative, `/`-separated) the transaction created, in creation order.
    created_dirs: Vec<String>,
    #[serde(default)]
    error: Option<String>,
}

fn mods_err(code: &'static str, message: impl Into<String>) -> Error {
    Error::Mods {
        code,
        message: message.into(),
    }
}

/// Lower-case hex SHA-256 of a file, read in chunks.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = File::open(path).map_err(|e| Error::io(path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| Error::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Copy `src` to a new file `dst` (no permissions copied), flush it to disk and
/// return the SHA-256 and size of the bytes copied.
fn copy_hashed(src: &Path, dst: &Path) -> Result<(String, u64)> {
    let mut r = File::open(src).map_err(|e| Error::io(src, e))?;
    let mut w = File::create(dst).map_err(|e| Error::io(dst, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = r.read(&mut buf).map_err(|e| Error::io(src, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        w.write_all(&buf[..n]).map_err(|e| Error::io(dst, e))?;
        size += n as u64;
    }
    w.sync_all().map_err(|e| Error::io(dst, e))?;
    Ok((hex::encode(hasher.finalize()), size))
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// Validate a plan path: relative, `/`-separated, no traversal, nothing that
/// Windows would reinterpret, not inside UGSM's own `.ugsm/` directory.
fn validate_rel(rel: &str) -> Result<()> {
    let bad = |why: &str| mods_err("mods_unsafe_path", format!("{rel:?}: {why}"));
    if rel.is_empty() {
        return Err(bad("empty path"));
    }
    if rel.starts_with('/') {
        return Err(bad("absolute path"));
    }
    if rel.contains('\\') {
        return Err(bad("backslash in path"));
    }
    if rel.contains(':') {
        return Err(bad("drive letter or ':' in path"));
    }
    if let Some(c) = rel
        .chars()
        .find(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(bad(&format!("character {c:?} is not allowed")));
    }
    if rel.ends_with(STAGING_SUFFIX) || rel.ends_with(RESTORE_SUFFIX) {
        return Err(bad("reserved temporary-file suffix"));
    }
    for (i, seg) in rel.split('/').enumerate() {
        if seg.is_empty() {
            return Err(bad("empty path segment"));
        }
        if seg == "." || seg == ".." {
            return Err(bad("'.' or '..' segment"));
        }
        // Windows silently strips trailing dots and spaces (`.ugsm.` == `.ugsm`).
        if seg.ends_with('.') || seg.ends_with(' ') {
            return Err(bad("segment ends with '.' or space"));
        }
        let stem = seg.split('.').next().unwrap_or(seg).to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
        if reserved {
            return Err(bad("reserved Windows device name"));
        }
        if i == 0 && seg.eq_ignore_ascii_case(".ugsm") {
            return Err(bad("inside the .ugsm directory"));
        }
    }
    Ok(())
}

fn abs(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    p.extend(rel.split('/'));
    p
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn exists_no_follow(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::io(path, e)),
    }
}

/// Check what is on disk along `rel`: no symlinks (they could lead outside the
/// server), every ancestor that exists is a directory, the path itself is not
/// a directory. Returns whether the path exists as a file.
fn inspect_on_disk(root: &Path, rel: &str) -> Result<bool> {
    let segs: Vec<&str> = rel.split('/').collect();
    let mut cur = root.to_path_buf();
    for (i, seg) in segs.iter().enumerate() {
        cur.push(seg);
        let Some(meta) = exists_no_follow(&cur)? else {
            return Ok(false);
        };
        let bad = |why: &str| mods_err("mods_unsafe_path", format!("{rel:?}: {why}"));
        if meta.file_type().is_symlink() {
            return Err(bad("path goes through a symbolic link"));
        }
        let last = i + 1 == segs.len();
        if !last && !meta.is_dir() {
            return Err(bad("a parent of the path is not a directory"));
        }
        if last && meta.is_dir() {
            return Err(bad("path is a directory"));
        }
    }
    Ok(true)
}

/// Clear the read-only attribute so the file can be replaced or deleted.
/// Only Windows refuses to rename over / delete read-only files.
#[cfg(windows)]
fn make_writable(path: &Path) -> Result<()> {
    if let Some(meta) = exists_no_follow(path)?
        && meta.is_file()
        && meta.permissions().readonly()
    {
        let mut perms = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(path, perms).map_err(|e| Error::io(path, e))?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn make_writable(_path: &Path) -> Result<()> {
    Ok(())
}

fn rename_over(from: &Path, to: &Path) -> Result<()> {
    make_writable(to)?;
    // On Windows std::fs::rename uses MoveFileExW(MOVEFILE_REPLACE_EXISTING).
    fs::rename(from, to).map_err(|e| Error::io(to, e))
}

fn remove_file_if_exists(path: &Path) -> Result<()> {
    if exists_no_follow(path)?.is_some() {
        make_writable(path)?;
        fs::remove_file(path).map_err(|e| Error::io(path, e))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Preflight
// ---------------------------------------------------------------------------

/// Validate the plan without touching anything. Returns the touched paths in
/// first-touch order, without duplicates.
fn preflight(server_root: &Path, ops: &[FileOp]) -> Result<Vec<String>> {
    let meta = fs::metadata(server_root).map_err(|e| Error::io(server_root, e))?;
    if !meta.is_dir() {
        return Err(Error::io(
            server_root,
            io::Error::new(io::ErrorKind::NotADirectory, "server root is not a directory"),
        ));
    }
    let mut touched: Vec<String> = Vec::new();
    // Simulated existence of each touched path as the plan progresses.
    let mut exists: std::collections::HashMap<String, bool> = Default::default();
    let touch = |rel: &str, touched: &mut Vec<String>, exists: &mut std::collections::HashMap<String, bool>| -> Result<()> {
        validate_rel(rel)?;
        if !exists.contains_key(rel) {
            let on_disk = inspect_on_disk(server_root, rel)?;
            exists.insert(rel.to_string(), on_disk);
            touched.push(rel.to_string());
        }
        Ok(())
    };
    for op in ops {
        match op {
            FileOp::Put { from, to, sha256 } => {
                touch(to, &mut touched, &mut exists)?;
                match fs::metadata(from) {
                    Ok(m) if m.is_file() => {}
                    _ => {
                        return Err(mods_err(
                            "mods_source_missing",
                            format!("{}: source file not found", from.display()),
                        ));
                    }
                }
                let actual = sha256_file(from)?;
                if !actual.eq_ignore_ascii_case(sha256.trim()) {
                    return Err(mods_err(
                        "mods_hash_mismatch",
                        format!("{}: expected SHA-256 {sha256}, got {actual}", from.display()),
                    ));
                }
                exists.insert(to.clone(), true);
            }
            FileOp::Remove { path } => {
                touch(path, &mut touched, &mut exists)?;
                exists.insert(path.clone(), false);
            }
            FileOp::Rename { from, to } => {
                touch(from, &mut touched, &mut exists)?;
                touch(to, &mut touched, &mut exists)?;
                if !exists[from.as_str()] {
                    return Err(mods_err(
                        "mods_source_missing",
                        format!("{from:?}: file to rename does not exist"),
                    ));
                }
                if from != to {
                    exists.insert(from.clone(), false);
                    exists.insert(to.clone(), true);
                }
            }
            FileOp::WriteText { path, .. } => {
                touch(path, &mut touched, &mut exists)?;
                exists.insert(path.clone(), true);
            }
        }
    }
    Ok(touched)
}

// ---------------------------------------------------------------------------
// Backup, manifest, journal
// ---------------------------------------------------------------------------

fn now_strings() -> (String, String) {
    let now = time::OffsetDateTime::now_utc();
    let dir = now
        .format(time::macros::format_description!("[year][month][day]-[hour][minute][second]"))
        .unwrap_or_else(|_| "00000000-000000".into());
    let created = now
        .format(time::macros::format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]Z"
        ))
        .unwrap_or_default();
    (dir, created)
}

/// Six hex digits that differ between calls and processes (no RNG crate needed:
/// std's `RandomState` is randomly seeded per process).
fn random_hex6() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u32(std::process::id());
    if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        h.write_u128(d.as_nanos());
    }
    format!("{:06x}", h.finish() & 0xff_ffff)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).map_err(|e| Error::io(path, e))?;
    serde_json::from_slice(&bytes).map_err(|source| Error::Json {
        path: path.to_path_buf(),
        source,
    })
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|source| Error::Json {
        path: path.to_path_buf(),
        source,
    })?;
    fsutil::write_atomic(path, &bytes)
}

fn write_journal(backup_dir: &Path, journal: &Journal) -> Result<()> {
    write_json(&backup_dir.join(JOURNAL), journal)
}

fn read_journal(backup_dir: &Path) -> Result<Journal> {
    read_json(&backup_dir.join(JOURNAL))
}

fn read_manifest(backup_dir: &Path) -> Result<Manifest> {
    read_json(&backup_dir.join(MANIFEST))
}

#[cfg(unix)]
fn unix_mode(meta: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn unix_mode(_meta: &fs::Metadata) -> Option<u32> {
    None
}

/// Copy the original state of `touched` into a new backup directory and
/// write its manifest and an `applying` journal.
fn create_backup(
    server_root: &Path,
    touched: &[String],
    ops_total: usize,
    backup_root: &Path,
) -> Result<(PathBuf, Journal, usize)> {
    fs::create_dir_all(backup_root).map_err(|e| Error::io(backup_root, e))?;
    let (stamp, created_at) = now_strings();
    let mut dir = None;
    for _ in 0..32 {
        let candidate = backup_root.join(format!("{stamp}-{}", random_hex6()));
        match fs::create_dir(&candidate) {
            Ok(()) => {
                dir = Some(candidate);
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Error::io(&candidate, e)),
        }
    }
    let dir = dir.ok_or_else(|| mods_err("mods_backup_failed", "could not create a unique backup directory"))?;

    let fill = || -> Result<(Journal, usize)> {
        let mut entries = Vec::with_capacity(touched.len());
        let mut copied = 0;
        for rel in touched {
            let src = abs(server_root, rel);
            match exists_no_follow(&src)? {
                Some(meta) if meta.is_file() => {
                    let dst = abs(&dir.join(FILES_DIR), rel);
                    if let Some(parent) = dst.parent() {
                        fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
                    }
                    let (sha, size) = copy_hashed(&src, &dst)?;
                    let check = sha256_file(&dst)?;
                    if check != sha {
                        return Err(mods_err(
                            "mods_backup_failed",
                            format!("{}: backup copy does not match the original", dst.display()),
                        ));
                    }
                    entries.push(ManifestEntry {
                        path: rel.clone(),
                        existed: true,
                        sha256: Some(sha),
                        size: Some(size),
                        readonly: meta.permissions().readonly(),
                        unix_mode: unix_mode(&meta),
                    });
                    copied += 1;
                }
                Some(_) => {
                    return Err(mods_err("mods_backup_failed", format!("{rel:?}: not a regular file")));
                }
                None => entries.push(ManifestEntry {
                    path: rel.clone(),
                    existed: false,
                    sha256: None,
                    size: None,
                    readonly: false,
                    unix_mode: None,
                }),
            }
        }
        let manifest = Manifest {
            version: FORMAT_VERSION,
            created_at: created_at.clone(),
            server_root: server_root.to_path_buf(),
            entries,
        };
        write_json(&dir.join(MANIFEST), &manifest)?;
        let journal = Journal {
            state: TxState::Applying,
            ops_total,
            ops_done: 0,
            created_dirs: Vec::new(),
            error: None,
        };
        write_journal(&dir, &journal)?;
        Ok((journal, copied))
    };
    match fill() {
        Ok((journal, copied)) => Ok((dir, journal, copied)),
        Err(e) => {
            let _ = fs::remove_dir_all(&dir);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------
// Apply
// ---------------------------------------------------------------------------

/// Create the missing parent directories of `rel`, recording each in the
/// journal *before* creating it so a crash cannot leave an unrecorded one.
fn ensure_parent(server_root: &Path, rel: &str, backup_dir: &Path, journal: &mut Journal) -> Result<()> {
    let segs: Vec<&str> = rel.split('/').collect();
    let mut cur = server_root.to_path_buf();
    for i in 0..segs.len() - 1 {
        cur.push(segs[i]);
        match exists_no_follow(&cur)? {
            Some(m) if m.is_dir() => {}
            Some(_) => {
                return Err(mods_err("mods_apply_failed", format!("{}: not a directory", cur.display())));
            }
            None => {
                journal.created_dirs.push(segs[..=i].join("/"));
                write_journal(backup_dir, journal)?;
                fs::create_dir(&cur).map_err(|e| Error::io(&cur, e))?;
            }
        }
    }
    Ok(())
}

fn apply_op(server_root: &Path, op: &FileOp, backup_dir: &Path, journal: &mut Journal) -> Result<()> {
    match op {
        FileOp::Put { from, to, sha256 } => {
            ensure_parent(server_root, to, backup_dir, journal)?;
            let dest = abs(server_root, to);
            let staging = with_suffix(&dest, STAGING_SUFFIX);
            let (actual, _) = copy_hashed(from, &staging)?;
            if !actual.eq_ignore_ascii_case(sha256.trim()) {
                let _ = fs::remove_file(&staging);
                return Err(mods_err(
                    "mods_hash_mismatch",
                    format!("{}: expected SHA-256 {sha256}, got {actual}", from.display()),
                ));
            }
            rename_over(&staging, &dest)
        }
        FileOp::Remove { path } => remove_file_if_exists(&abs(server_root, path)),
        FileOp::Rename { from, to } => {
            if from == to {
                return Ok(());
            }
            ensure_parent(server_root, to, backup_dir, journal)?;
            rename_over(&abs(server_root, from), &abs(server_root, to))
        }
        FileOp::WriteText { path, contents } => {
            ensure_parent(server_root, path, backup_dir, journal)?;
            // Staged under the same suffix as `Put` (instead of the temp name
            // `fsutil::write_atomic` uses) so rollback knows what to clean up.
            let dest = abs(server_root, path);
            let staging = with_suffix(&dest, STAGING_SUFFIX);
            {
                let mut f = File::create(&staging).map_err(|e| Error::io(&staging, e))?;
                f.write_all(contents.as_bytes()).map_err(|e| Error::io(&staging, e))?;
                f.sync_all().map_err(|e| Error::io(&staging, e))?;
            }
            rename_over(&staging, &dest)
        }
    }
}

fn describe(op: &FileOp) -> String {
    match op {
        FileOp::Put { to, .. } => format!("put {to:?}"),
        FileOp::Remove { path } => format!("remove {path:?}"),
        FileOp::Rename { from, to } => format!("rename {from:?} -> {to:?}"),
        FileOp::WriteText { path, .. } => format!("write {path:?}"),
    }
}

fn run_ops(server_root: &Path, ops: &[FileOp], opts: &TxOptions, backup_dir: &Path, journal: &mut Journal) -> Result<()> {
    let injected = || mods_err("mods_apply_failed", "injected failure (test hook)");
    for (i, op) in ops.iter().enumerate() {
        if opts.fail_after_ops == Some(i) {
            return Err(injected());
        }
        apply_op(server_root, op, backup_dir, journal).map_err(|e| match e {
            Error::Mods { .. } => e,
            other => mods_err("mods_apply_failed", format!("{}: {other}", describe(op))),
        })?;
        journal.ops_done = i + 1;
        write_journal(backup_dir, journal)?;
    }
    if opts.fail_after_ops == Some(ops.len()) {
        return Err(injected());
    }
    Ok(())
}

/// Apply `ops` to `server_root` as one transaction (see the module docs).
// `ApplyError` carries both errors by value; it is created once per failed
// transaction, so its size does not matter.
#[allow(clippy::result_large_err)]
pub fn apply(server_root: &Path, ops: &[FileOp], opts: &TxOptions) -> Result<ApplyReport, ApplyError> {
    let touched = preflight(server_root, ops).map_err(ApplyError::Preflight)?;
    let (backup_dir, mut journal, files_backed_up) =
        create_backup(server_root, &touched, ops.len(), &opts.backup_root).map_err(|e| {
            ApplyError::Preflight(match e {
                Error::Mods {
                    code: "mods_backup_failed",
                    ..
                } => e,
                other => mods_err("mods_backup_failed", other.to_string()),
            })
        })?;

    let outcome = run_ops(server_root, ops, opts, &backup_dir, &mut journal).and_then(|()| {
        journal.state = TxState::Committed;
        write_journal(&backup_dir, &journal)
    });
    let error = match outcome {
        Ok(()) => {
            return Ok(ApplyReport {
                backup_dir,
                ops_applied: ops.len(),
                files_backed_up,
            });
        }
        Err(e) => e,
    };

    tracing::warn!(backup = %backup_dir.display(), %error, "mod transaction failed, rolling back");
    match rollback(server_root, &backup_dir) {
        Ok(()) => {
            set_state(&backup_dir, TxState::RolledBack, Some(error.to_string()));
            Err(ApplyError::RolledBack { backup_dir, error })
        }
        Err(rollback_error) => {
            tracing::error!(backup = %backup_dir.display(), %rollback_error, "mod transaction rollback failed");
            set_state(
                &backup_dir,
                TxState::RollbackFailed,
                Some(format!("{error}; rollback: {rollback_error}")),
            );
            Err(ApplyError::RollbackFailed {
                backup_dir,
                error,
                rollback_error,
            })
        }
    }
}

/// Best-effort journal state update after a rollback/undo. If it cannot be
/// written the journal keeps its previous state; for `applying` that means
/// [`recover_interrupted`] repeats the (idempotent) rollback later.
fn set_state(backup_dir: &Path, state: TxState, error: Option<String>) {
    let result = read_journal(backup_dir).and_then(|mut j| {
        j.state = state;
        if error.is_some() {
            j.error = error;
        }
        write_journal(backup_dir, &j)
    });
    if let Err(e) = result {
        tracing::error!(backup = %backup_dir.display(), %e, "could not update mod transaction journal");
    }
}

// ---------------------------------------------------------------------------
// Rollback / restore
// ---------------------------------------------------------------------------

/// Restore the manifest state of `backup_dir` into `server_root` and verify
/// it. Idempotent. Keeps going after individual failures and reports them all.
fn rollback(server_root: &Path, backup_dir: &Path) -> Result<()> {
    let fail = |msg: String| mods_err("mods_rollback_failed", msg);
    let manifest = read_manifest(backup_dir).map_err(|e| fail(e.to_string()))?;
    let journal = read_journal(backup_dir).map_err(|e| fail(e.to_string()))?;
    let mut errors: Vec<String> = Vec::new();

    for entry in &manifest.entries {
        if let Err(e) = restore_entry(server_root, backup_dir, entry) {
            errors.push(format!("{}: {e}", entry.path));
        }
    }

    let mut dirs: Vec<&String> = journal.created_dirs.iter().collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.matches('/').count()));
    for rel in dirs {
        let dir = abs(server_root, rel);
        match fs::read_dir(&dir) {
            Ok(mut it) => {
                if it.next().is_none()
                    && let Err(e) = fs::remove_dir(&dir)
                {
                    errors.push(format!("{rel}: {e}"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => errors.push(format!("{rel}: {e}")),
        }
    }

    for entry in &manifest.entries {
        let target = abs(server_root, &entry.path);
        let ok = match (&entry.sha256, entry.existed) {
            (Some(expected), true) => sha256_file(&target).is_ok_and(|h| &h == expected),
            (None, true) => false,
            (_, false) => matches!(exists_no_follow(&target), Ok(None)),
        };
        if !ok {
            errors.push(format!("{}: not in its original state", entry.path));
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(fail(errors.join("; ")))
    }
}

fn restore_entry(server_root: &Path, backup_dir: &Path, entry: &ManifestEntry) -> Result<()> {
    let target = abs(server_root, &entry.path);
    let restore_tmp = with_suffix(&target, RESTORE_SUFFIX);
    remove_file_if_exists(&with_suffix(&target, STAGING_SUFFIX))?;
    remove_file_if_exists(&restore_tmp)?;
    if !entry.existed {
        if let Some(meta) = exists_no_follow(&target)? {
            if meta.is_dir() {
                return Err(mods_err("mods_rollback_failed", "a directory now exists where no file was"));
            }
            remove_file_if_exists(&target)?;
        }
        return Ok(());
    }
    let expected = entry
        .sha256
        .as_deref()
        .ok_or_else(|| mods_err("mods_rollback_failed", "manifest entry has no hash"))?;
    // Unchanged files are left alone (keeps rollback cheap and idempotent).
    if let Some(meta) = exists_no_follow(&target)?
        && meta.is_file()
        && sha256_file(&target).is_ok_and(|h| h == expected)
    {
        return Ok(());
    }
    let copy = abs(&backup_dir.join(FILES_DIR), &entry.path);
    let (actual, _) = copy_hashed(&copy, &restore_tmp)?;
    if actual != expected {
        let _ = fs::remove_file(&restore_tmp);
        return Err(mods_err(
            "mods_rollback_failed",
            format!("backup copy {} is damaged", copy.display()),
        ));
    }
    set_original_permissions(&restore_tmp, entry)?;
    rename_over(&restore_tmp, &target)
}

fn set_original_permissions(path: &Path, entry: &ManifestEntry) -> Result<()> {
    #[cfg(unix)]
    if let Some(mode) = entry.unix_mode {
        use std::os::unix::fs::PermissionsExt;
        return fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|e| Error::io(path, e));
    }
    if entry.readonly {
        let mut perms = fs::metadata(path).map_err(|e| Error::io(path, e))?.permissions();
        perms.set_readonly(true);
        fs::set_permissions(path, perms).map_err(|e| Error::io(path, e))?;
    }
    Ok(())
}

/// At app start: roll back every transaction whose journal is still
/// `applying` (the app died mid-apply). Returns the backup dirs rolled back.
/// If any rollback fails, the others are still attempted, the failed ones are
/// marked `rollback_failed` and the first failure is returned.
pub fn recover_interrupted(server_root: &Path, backup_root: &Path) -> Result<Vec<PathBuf>> {
    let mut recovered = Vec::new();
    let mut first_error = None;
    for info in list_backups(backup_root)? {
        if info.state != TxState::Applying {
            continue;
        }
        match rollback(server_root, &info.dir) {
            Ok(()) => {
                set_state(
                    &info.dir,
                    TxState::RolledBack,
                    Some("interrupted; rolled back at startup".into()),
                );
                recovered.push(info.dir);
            }
            Err(e) => {
                set_state(&info.dir, TxState::RollbackFailed, Some(e.to_string()));
                first_error.get_or_insert(e);
            }
        }
    }
    match first_error {
        Some(e) => Err(e),
        None => Ok(recovered),
    }
}

/// Undo a transaction: put every path it touched back into its state from
/// before the transaction (files it added are deleted, empty directories it
/// created are removed). Refused (`mods_undo_refused`) while the transaction
/// is `applying` (use [`recover_interrupted`]) or when there is nothing to
/// undo (`undone`, `rolled_back`).
pub fn restore_backup(server_root: &Path, backup_dir: &Path) -> Result<()> {
    let journal = read_journal(backup_dir)?;
    match journal.state {
        TxState::Committed | TxState::RollbackFailed => {}
        state => {
            return Err(mods_err(
                "mods_undo_refused",
                format!("{}: transaction is {state:?}, cannot undo", backup_dir.display()),
            ));
        }
    }
    match rollback(server_root, backup_dir) {
        Ok(()) => {
            set_state(backup_dir, TxState::Undone, None);
            Ok(())
        }
        Err(e) => {
            set_state(backup_dir, TxState::RollbackFailed, Some(e.to_string()));
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------
// Listing and pruning
// ---------------------------------------------------------------------------

/// All backups under `backup_root`, newest first. A missing root is empty.
pub fn list_backups(backup_root: &Path) -> Result<Vec<BackupInfo>> {
    let rd = match fs::read_dir(backup_root) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(backup_root, e)),
    };
    let mut out = Vec::new();
    for entry in rd {
        let entry = entry.map_err(|e| Error::io(backup_root, e))?;
        let file_type = entry.file_type().map_err(|e| Error::io(entry.path(), e))?;
        if !file_type.is_dir() {
            continue;
        }
        let dir = entry.path();
        let state = read_journal(&dir).map(|j| j.state).unwrap_or(TxState::Incomplete);
        let (created_at, touched) = read_manifest(&dir)
            .map(|m| (m.created_at, m.entries.len()))
            .unwrap_or_default();
        out.push(BackupInfo {
            dir,
            state,
            created_at,
            touched,
        });
    }
    out.sort_by(|a, b| (&b.created_at, &b.dir).cmp(&(&a.created_at, &a.dir)));
    Ok(out)
}

/// Delete the oldest `committed`/`rolled_back`/`undone` backups beyond the
/// `keep` newest of them, plus incomplete ones (never applied, so the server
/// was not touched). `applying` and `rollback_failed` backups are never
/// deleted: they are needed to recover. Returns how many were deleted.
pub fn prune_backups(backup_root: &Path, keep: usize) -> Result<usize> {
    let mut kept = 0;
    let mut deleted = 0;
    for info in list_backups(backup_root)? {
        let delete = match info.state {
            TxState::Committed | TxState::RolledBack | TxState::Undone => {
                kept += 1;
                kept > keep
            }
            TxState::Incomplete => true,
            TxState::Applying | TxState::RollbackFailed => false,
        };
        if delete {
            fs::remove_dir_all(&info.dir).map_err(|e| Error::io(&info.dir, e))?;
            deleted += 1;
        }
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// rel path -> Some(sha256) for files, None for directories.
    type Snapshot = BTreeMap<String, Option<String>>;

    fn snapshot(root: &Path) -> Snapshot {
        fn walk(root: &Path, dir: &Path, out: &mut Snapshot) {
            for e in fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let p = e.path();
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                let ft = e.file_type().unwrap();
                if ft.is_symlink() {
                    out.insert(rel, Some("symlink".into()));
                } else if ft.is_dir() {
                    out.insert(rel, None);
                    walk(root, &p, out);
                } else {
                    out.insert(rel, Some(sha256_file(&p).unwrap()));
                }
            }
        }
        let mut out = Snapshot::new();
        walk(root, root, &mut out);
        out
    }

    fn sha(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn write(root: &Path, rel: &str, bytes: &[u8]) {
        let p = abs(root, rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    fn read(root: &Path, rel: &str) -> Vec<u8> {
        fs::read(abs(root, rel)).unwrap()
    }

    struct Env {
        _tmp: tempfile::TempDir,
        server: PathBuf,
        cache: PathBuf,
        backups: PathBuf,
    }

    impl Env {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let server = tmp.path().join("server");
            let cache = tmp.path().join("cache");
            let backups = tmp.path().join("backups").join("srv-1").join("mods");
            fs::create_dir_all(&server).unwrap();
            fs::create_dir_all(&cache).unwrap();
            write(&server, ".ugsm/instance.json", b"{\"id\":\"srv-1\"}");
            write(&server, "mods/a.jar", b"a-v1");
            write(&server, "mods/b.jar", b"b");
            write(&server, "mods/c.jar", b"c");
            write(&server, "config/server.ini", b"Mods=a;b;c\n");
            write(&server, "world/level.dat", b"world");
            Self {
                _tmp: tmp,
                server,
                cache,
                backups,
            }
        }

        fn opts(&self) -> TxOptions {
            TxOptions::new(&self.backups)
        }

        fn cached(&self, name: &str, bytes: &[u8]) -> (PathBuf, String) {
            let p = self.cache.join(name);
            fs::write(&p, bytes).unwrap();
            (p, sha(bytes))
        }

        fn put(&self, name: &str, to: &str, bytes: &[u8]) -> FileOp {
            let (from, sha256) = self.cached(name, bytes);
            FileOp::Put {
                from,
                to: to.into(),
                sha256,
            }
        }

        fn backup_dirs(&self) -> usize {
            list_backups(&self.backups).unwrap().len()
        }
    }

    /// A plan exercising every op kind, new nested dirs and ops that depend on
    /// earlier ops of the same plan.
    fn rich_plan(env: &Env) -> Vec<FileOp> {
        vec![
            env.put("new.jar", "mods/sub/deep/new.jar", b"new mod"),
            env.put("a2.jar", "mods/a.jar", b"a-v2"),
            FileOp::Remove {
                path: "mods/b.jar".into(),
            },
            FileOp::Rename {
                from: "mods/c.jar".into(),
                to: "mods/c.jar.disabled".into(),
            },
            FileOp::WriteText {
                path: "config/server.ini".into(),
                contents: "Mods=a;new\n".into(),
            },
            FileOp::WriteText {
                path: "newcfg/x/y.txt".into(),
                contents: "hello".into(),
            },
            FileOp::Rename {
                from: "mods/sub/deep/new.jar".into(),
                to: "mods/sub/deep/new2.jar".into(),
            },
            FileOp::Remove {
                path: "mods/missing.jar".into(),
            },
        ]
    }

    #[test]
    fn sha256_file_is_lower_hex() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("f");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let big = vec![7u8; 200_000];
        fs::write(&p, &big).unwrap();
        assert_eq!(sha256_file(&p).unwrap(), sha(&big));
    }

    #[test]
    fn applies_all_op_kinds_and_commits() {
        let env = Env::new();
        let plan = rich_plan(&env);
        let report = apply(&env.server, &plan, &env.opts()).unwrap();
        assert_eq!(report.ops_applied, plan.len());
        // a.jar, b.jar, c.jar, server.ini existed; the others did not.
        assert_eq!(report.files_backed_up, 4);

        assert_eq!(read(&env.server, "mods/a.jar"), b"a-v2");
        assert!(!abs(&env.server, "mods/b.jar").exists());
        assert!(!abs(&env.server, "mods/c.jar").exists());
        assert_eq!(read(&env.server, "mods/c.jar.disabled"), b"c");
        assert_eq!(read(&env.server, "config/server.ini"), b"Mods=a;new\n");
        assert_eq!(read(&env.server, "newcfg/x/y.txt"), b"hello");
        assert!(!abs(&env.server, "mods/sub/deep/new.jar").exists());
        assert_eq!(read(&env.server, "mods/sub/deep/new2.jar"), b"new mod");
        assert!(
            !snapshot(&env.server).keys().any(|k| k.ends_with(STAGING_SUFFIX)),
            "staging file left behind"
        );

        let journal = read_journal(&report.backup_dir).unwrap();
        assert_eq!(journal.state, TxState::Committed);
        assert_eq!(journal.ops_done, plan.len());
        assert_eq!(journal.ops_total, plan.len());
        assert_eq!(journal.created_dirs, vec!["mods/sub", "mods/sub/deep", "newcfg", "newcfg/x"]);

        let manifest = read_manifest(&report.backup_dir).unwrap();
        let a = manifest.entries.iter().find(|e| e.path == "mods/a.jar").unwrap();
        assert!(a.existed);
        assert_eq!(a.sha256.as_deref(), Some(sha(b"a-v1").as_str()));
        assert_eq!(a.size, Some(4));
        assert_eq!(read(&report.backup_dir.join(FILES_DIR), "mods/a.jar"), b"a-v1");
        let new = manifest.entries.iter().find(|e| e.path == "mods/sub/deep/new.jar").unwrap();
        assert!(!new.existed && new.sha256.is_none());
        // Every touched path is listed exactly once.
        assert_eq!(manifest.entries.len(), 9);

        let name = report.backup_dir.file_name().unwrap().to_string_lossy();
        assert_eq!(name.len(), "yyyyMMdd-HHmmss-xxxxxx".len(), "{name}");
        assert!(name.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    }

    #[test]
    fn put_accepts_upper_case_hash() {
        let env = Env::new();
        let (from, sha256) = env.cached("x.jar", b"x");
        let op = FileOp::Put {
            from,
            to: "mods/x.jar".into(),
            sha256: sha256.to_uppercase(),
        };
        apply(&env.server, &[op], &env.opts()).unwrap();
        assert_eq!(read(&env.server, "mods/x.jar"), b"x");
    }

    #[test]
    fn validate_rel_rules() {
        for ok in ["mods/a.jar", "a", ".minecraft/x", "BepInEx/plugins/x.dll", "a/.ugsm/b"] {
            assert!(validate_rel(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "../x",
            "a/../b",
            "./a",
            "/abs",
            "C:/x",
            "c:x",
            "a\\b",
            "a//b",
            "a/",
            ".ugsm/instance.json",
            ".UGSM/x",
            ".ugsm",
            ".ugsm./x",
            "a/b.",
            "a/b ",
            "a/con.txt",
            "NUL",
            "com1",
            "a/LPT9.log",
            "a*b",
            "a?b",
            "a\u{0}b",
            "mods/x.jar.ugsm-new",
        ] {
            let err = validate_rel(bad).unwrap_err();
            assert_eq!(err.code(), "mods_unsafe_path", "{bad:?}");
        }
    }

    fn assert_preflight_rejects(env: &Env, ops: &[FileOp], code: &str) {
        let before = snapshot(&env.server);
        let err = apply(&env.server, ops, &env.opts()).unwrap_err();
        assert!(matches!(err, ApplyError::Preflight(_)), "{err:?}");
        assert_eq!(err.code(), code, "{err}");
        assert_eq!(snapshot(&env.server), before);
        assert_eq!(env.backup_dirs(), 0, "preflight must not create a backup");
    }

    #[test]
    fn preflight_rejects_unsafe_paths_untouched() {
        let env = Env::new();
        let good = env.put("g.jar", "mods/g.jar", b"g");
        for bad in ["../x", "/abs", "C:/x", "a\\b", ".ugsm/instance.json"] {
            let ops = vec![
                good.clone(),
                FileOp::WriteText {
                    path: bad.into(),
                    contents: "x".into(),
                },
            ];
            assert_preflight_rejects(&env, &ops, "mods_unsafe_path");
            let ops = vec![good.clone(), env.put("p.jar", bad, b"p")];
            assert_preflight_rejects(&env, &ops, "mods_unsafe_path");
            let ops = vec![good.clone(), FileOp::Remove { path: bad.into() }];
            assert_preflight_rejects(&env, &ops, "mods_unsafe_path");
            let ops = vec![
                good.clone(),
                FileOp::Rename {
                    from: "mods/a.jar".into(),
                    to: bad.into(),
                },
            ];
            assert_preflight_rejects(&env, &ops, "mods_unsafe_path");
        }
        // A directory can't be replaced by a file.
        assert_preflight_rejects(
            &env,
            &[FileOp::WriteText {
                path: "mods".into(),
                contents: "x".into(),
            }],
            "mods_unsafe_path",
        );
        // A file can't be used as a directory.
        assert_preflight_rejects(&env, &[env.put("q.jar", "mods/a.jar/q.jar", b"q")], "mods_unsafe_path");
    }

    #[cfg(unix)]
    #[test]
    fn preflight_rejects_symlinks() {
        let env = Env::new();
        let outside = env.cache.join("outside");
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, env.server.join("link")).unwrap();
        assert_preflight_rejects(&env, &[env.put("e.jar", "link/evil.jar", b"e")], "mods_unsafe_path");
        assert!(!outside.join("evil.jar").exists());
    }

    #[test]
    fn preflight_rejects_hash_mismatch_and_missing_sources() {
        let env = Env::new();
        let good = env.put("g.jar", "mods/g.jar", b"g");
        let (from, _) = env.cached("h.jar", b"real");
        let mismatch = FileOp::Put {
            from,
            to: "mods/h.jar".into(),
            sha256: sha(b"other"),
        };
        assert_preflight_rejects(&env, &[good.clone(), mismatch], "mods_hash_mismatch");

        let missing = FileOp::Put {
            from: env.cache.join("nope.jar"),
            to: "mods/n.jar".into(),
            sha256: sha(b""),
        };
        assert_preflight_rejects(&env, &[good.clone(), missing], "mods_source_missing");

        let dir_source = FileOp::Put {
            from: env.cache.clone(),
            to: "mods/n.jar".into(),
            sha256: sha(b""),
        };
        assert_preflight_rejects(&env, &[dir_source], "mods_source_missing");

        let rename_missing = FileOp::Rename {
            from: "mods/zzz.jar".into(),
            to: "mods/zzz.jar.disabled".into(),
        };
        assert_preflight_rejects(&env, &[good.clone(), rename_missing], "mods_source_missing");

        // Renaming a file removed earlier in the same plan.
        let ops = vec![
            FileOp::Remove {
                path: "mods/a.jar".into(),
            },
            FileOp::Rename {
                from: "mods/a.jar".into(),
                to: "mods/a.jar.disabled".into(),
            },
        ];
        assert_preflight_rejects(&env, &ops, "mods_source_missing");
    }

    #[test]
    fn rename_of_file_created_earlier_in_plan_is_allowed() {
        let env = Env::new();
        let ops = vec![
            env.put("n.jar", "mods/n.jar", b"n"),
            FileOp::Rename {
                from: "mods/n.jar".into(),
                to: "mods/n.jar.disabled".into(),
            },
        ];
        apply(&env.server, &ops, &env.opts()).unwrap();
        assert_eq!(read(&env.server, "mods/n.jar.disabled"), b"n");
    }

    #[test]
    fn remove_of_missing_file_is_noop() {
        let env = Env::new();
        let before = snapshot(&env.server);
        let report = apply(
            &env.server,
            &[FileOp::Remove {
                path: "mods/ghost.jar".into(),
            }],
            &env.opts(),
        )
        .unwrap();
        assert_eq!(report.files_backed_up, 0);
        assert_eq!(snapshot(&env.server), before);
    }

    #[test]
    fn backup_failure_is_preflight_and_leaves_server_untouched() {
        let env = Env::new();
        // backup_root's parent is a file: the backup directory can't be created.
        fs::create_dir_all(env.backups.parent().unwrap().parent().unwrap()).unwrap();
        fs::write(env.backups.parent().unwrap(), b"not a dir").unwrap();
        let before = snapshot(&env.server);
        let err = apply(&env.server, &rich_plan(&env), &env.opts()).unwrap_err();
        assert!(matches!(err, ApplyError::Preflight(_)), "{err:?}");
        assert_eq!(err.code(), "mods_backup_failed");
        assert_eq!(snapshot(&env.server), before);
    }

    #[test]
    fn injected_failure_after_every_op_rolls_back_byte_identical() {
        let probe = Env::new();
        let n_ops = rich_plan(&probe).len();
        for n in 0..=n_ops {
            let env = Env::new();
            let plan = rich_plan(&env);
            let before = snapshot(&env.server);
            let opts = TxOptions {
                fail_after_ops: Some(n),
                ..env.opts()
            };
            let err = apply(&env.server, &plan, &opts).unwrap_err();
            let ApplyError::RolledBack { backup_dir, error } = &err else {
                panic!("n={n}: expected RolledBack, got {err:?}");
            };
            assert_eq!(err.code(), "mods_apply_failed", "n={n}");
            assert_eq!(error.code(), "mods_apply_failed");
            assert_eq!(snapshot(&env.server), before, "n={n}: not restored");
            let journal = read_journal(backup_dir).unwrap();
            assert_eq!(journal.state, TxState::RolledBack, "n={n}");
            assert_eq!(journal.ops_done, n, "n={n}");
            assert!(journal.error.is_some());
        }
    }

    #[test]
    fn hash_changed_between_preflight_and_apply_rolls_back() {
        let env = Env::new();
        let before = snapshot(&env.server);
        let (from, sha256) = env.cached("x.jar", b"x");
        // The source no longer matches the hash the plan was built with.
        fs::write(&from, b"tampered").unwrap();
        let ops = [FileOp::Put {
            from,
            to: "mods/x.jar".into(),
            sha256,
        }];
        let err = apply(&env.server, &ops, &env.opts()).unwrap_err();
        assert!(matches!(err, ApplyError::Preflight(_)));
        assert_eq!(err.code(), "mods_hash_mismatch");
        assert_eq!(snapshot(&env.server), before);

        // Same, but the swap happens during the transaction (after the backup).
        let mut journal = Journal {
            state: TxState::Applying,
            ops_total: 1,
            ops_done: 0,
            created_dirs: vec![],
            error: None,
        };
        let (from, sha256) = env.cached("y.jar", b"y");
        let tx = create_backup(&env.server, &["mods/sub/y.jar".into()], 1, &env.backups)
            .unwrap()
            .0;
        fs::write(&from, b"tampered").unwrap();
        let op = FileOp::Put {
            from,
            to: "mods/sub/y.jar".into(),
            sha256,
        };
        let err = apply_op(&env.server, &op, &tx, &mut journal).unwrap_err();
        assert_eq!(err.code(), "mods_hash_mismatch");
        assert!(!abs(&env.server, "mods/sub/y.jar").exists());
        assert!(!abs(&env.server, "mods/sub/y.jar.ugsm-new").exists());
        rollback(&env.server, &tx).unwrap();
        assert_eq!(snapshot(&env.server), before);
    }

    #[test]
    fn recover_interrupted_rolls_back_simulated_crash() {
        let env = Env::new();
        let before = snapshot(&env.server);
        let plan = rich_plan(&env);
        let report = apply(&env.server, &plan, &env.opts()).unwrap();
        // Simulate a crash right before commit, with a half-written staging
        // file of a later op still on disk.
        let mut journal = read_journal(&report.backup_dir).unwrap();
        journal.state = TxState::Applying;
        journal.ops_done = plan.len() - 1;
        write_journal(&report.backup_dir, &journal).unwrap();
        write(&env.server, "mods/a.jar.ugsm-new", b"partial");
        // A committed transaction of another day must not be touched.
        let other = apply(
            &env.server,
            &[FileOp::WriteText {
                path: "notes.txt".into(),
                contents: "kept".into(),
            }],
            &env.opts(),
        )
        .unwrap();

        let recovered = recover_interrupted(&env.server, &env.backups).unwrap();
        assert_eq!(recovered, vec![report.backup_dir.clone()]);
        let mut expected = before.clone();
        expected.insert("notes.txt".into(), Some(sha(b"kept")));
        assert_eq!(snapshot(&env.server), expected);
        assert_eq!(read_journal(&report.backup_dir).unwrap().state, TxState::RolledBack);
        assert_eq!(read_journal(&other.backup_dir).unwrap().state, TxState::Committed);
        // Nothing left to recover.
        assert!(recover_interrupted(&env.server, &env.backups).unwrap().is_empty());
    }

    #[test]
    fn recover_with_no_backups_is_empty() {
        let env = Env::new();
        assert!(recover_interrupted(&env.server, &env.backups).unwrap().is_empty());
    }

    #[test]
    fn restore_backup_undoes_committed_change_and_refuses_twice() {
        let env = Env::new();
        let before = snapshot(&env.server);
        let report = apply(&env.server, &rich_plan(&env), &env.opts()).unwrap();
        assert_ne!(snapshot(&env.server), before);

        restore_backup(&env.server, &report.backup_dir).unwrap();
        assert_eq!(snapshot(&env.server), before);
        assert_eq!(read_journal(&report.backup_dir).unwrap().state, TxState::Undone);

        let err = restore_backup(&env.server, &report.backup_dir).unwrap_err();
        assert_eq!(err.code(), "mods_undo_refused");
        assert_eq!(snapshot(&env.server), before);
    }

    #[test]
    fn restore_backup_refuses_applying_and_rolled_back() {
        let env = Env::new();
        let opts = TxOptions {
            fail_after_ops: Some(1),
            ..env.opts()
        };
        let ApplyError::RolledBack { backup_dir, .. } = apply(&env.server, &rich_plan(&env), &opts).unwrap_err() else {
            panic!("expected rollback");
        };
        let err = restore_backup(&env.server, &backup_dir).unwrap_err();
        assert_eq!(err.code(), "mods_undo_refused");

        set_state(&backup_dir, TxState::Applying, None);
        let err = restore_backup(&env.server, &backup_dir).unwrap_err();
        assert_eq!(err.code(), "mods_undo_refused");
    }

    #[test]
    fn undo_keeps_directories_that_are_no_longer_empty() {
        let env = Env::new();
        let report = apply(&env.server, &[env.put("n.jar", "plugins/n.jar", b"n")], &env.opts()).unwrap();
        write(&env.server, "plugins/user-added.jar", b"u");
        restore_backup(&env.server, &report.backup_dir).unwrap();
        assert!(!abs(&env.server, "plugins/n.jar").exists());
        assert_eq!(read(&env.server, "plugins/user-added.jar"), b"u");
    }

    #[test]
    fn damaged_backup_copy_fails_undo_with_rollback_failed() {
        let env = Env::new();
        let report = apply(&env.server, &rich_plan(&env), &env.opts()).unwrap();
        fs::write(abs(&report.backup_dir.join(FILES_DIR), "mods/a.jar"), b"corrupted").unwrap();
        let err = restore_backup(&env.server, &report.backup_dir).unwrap_err();
        assert_eq!(err.code(), "mods_rollback_failed");
        assert!(err.to_string().contains("mods/a.jar"), "{err}");
        // The undamaged entries were still restored.
        assert_eq!(read(&env.server, "mods/b.jar"), b"b");
        assert!(!abs(&env.server, "mods/a.jar.ugsm-restore").exists());
        assert_eq!(read_journal(&report.backup_dir).unwrap().state, TxState::RollbackFailed);
    }

    #[cfg(unix)]
    #[test]
    fn rollback_restores_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let env = Env::new();
        let script = abs(&env.server, "start.sh");
        fs::write(&script, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let report = apply(&env.server, &[FileOp::Remove { path: "start.sh".into() }], &env.opts()).unwrap();
        restore_backup(&env.server, &report.backup_dir).unwrap();
        let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn read_only_target_is_replaced_and_restored() {
        let env = Env::new();
        let target = abs(&env.server, "mods/a.jar");
        let mut perms = fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&target, perms).unwrap();
        let report = apply(&env.server, &[env.put("a2.jar", "mods/a.jar", b"a-v2")], &env.opts()).unwrap();
        assert_eq!(read(&env.server, "mods/a.jar"), b"a-v2");
        restore_backup(&env.server, &report.backup_dir).unwrap();
        assert_eq!(read(&env.server, "mods/a.jar"), b"a-v1");
        assert!(fs::metadata(&target).unwrap().permissions().readonly());
        // Backup copies are writable, so the backup can always be pruned.
        assert_eq!(prune_backups(&env.backups, 0).unwrap(), 1);
    }

    fn fake_backup(root: &Path, name: &str, created_at: &str, state: TxState) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        write_json(
            &dir.join(MANIFEST),
            &Manifest {
                version: FORMAT_VERSION,
                created_at: created_at.into(),
                server_root: PathBuf::from("srv"),
                entries: vec![],
            },
        )
        .unwrap();
        write_journal(
            &dir,
            &Journal {
                state,
                ops_total: 0,
                ops_done: 0,
                created_dirs: vec![],
                error: None,
            },
        )
        .unwrap();
        dir
    }

    #[test]
    fn list_backups_newest_first() {
        let env = Env::new();
        assert!(list_backups(&env.backups).unwrap().is_empty());
        let r1 = apply(&env.server, &[env.put("x.jar", "mods/x.jar", b"x")], &env.opts()).unwrap();
        let r2 = apply(
            &env.server,
            &[
                FileOp::Remove {
                    path: "mods/x.jar".into(),
                },
                FileOp::Remove {
                    path: "mods/b.jar".into(),
                },
            ],
            &env.opts(),
        )
        .unwrap();
        fs::write(env.backups.join("stray-file.txt"), b"ignored").unwrap();
        let list = list_backups(&env.backups).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].dir, r2.backup_dir);
        assert_eq!(list[0].touched, 2);
        assert_eq!(list[0].state, TxState::Committed);
        assert_eq!(list[1].dir, r1.backup_dir);
        assert_eq!(list[1].touched, 1);
        assert!(list[0].created_at > list[1].created_at);
        assert!(list[0].created_at.ends_with('Z'));
    }

    #[test]
    fn prune_keeps_newest_and_never_deletes_applying() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let t = |i: u32| format!("2026-01-0{i}T00:00:00.000000000Z");
        let oldest_applying = fake_backup(root, "a1", &t(1), TxState::Applying);
        let c2 = fake_backup(root, "c2", &t(2), TxState::Committed);
        let failed = fake_backup(root, "f3", &t(3), TxState::RollbackFailed);
        let r4 = fake_backup(root, "r4", &t(4), TxState::RolledBack);
        let u5 = fake_backup(root, "u5", &t(5), TxState::Undone);
        let c6 = fake_backup(root, "c6", &t(6), TxState::Committed);
        let incomplete = root.join("i7");
        fs::create_dir_all(incomplete.join(FILES_DIR)).unwrap();

        assert_eq!(prune_backups(root, 2).unwrap(), 3);
        let left: Vec<PathBuf> = list_backups(root).unwrap().into_iter().map(|b| b.dir).collect();
        assert_eq!(left, vec![c6.clone(), u5.clone(), failed.clone(), oldest_applying.clone()]);
        assert!(!c2.exists() && !r4.exists() && !incomplete.exists());

        assert_eq!(prune_backups(root, 2).unwrap(), 0);
        assert_eq!(prune_backups(root, 0).unwrap(), 2);
        assert!(oldest_applying.exists() && failed.exists());
        assert_eq!(prune_backups(&root.join("missing"), 2).unwrap(), 0);
    }

    #[test]
    fn apply_error_codes_and_display() {
        let e = ApplyError::RollbackFailed {
            backup_dir: PathBuf::from("b"),
            error: mods_err("mods_apply_failed", "x"),
            rollback_error: mods_err("mods_rollback_failed", "y"),
        };
        assert_eq!(e.code(), "mods_rollback_failed");
        assert!(e.to_string().contains("rollback failed"));
        let e = ApplyError::Preflight(mods_err("mods_unsafe_path", "p"));
        assert_eq!(e.code(), "mods_unsafe_path");
    }

    #[test]
    fn report_serializes() {
        let r = ApplyReport {
            backup_dir: PathBuf::from("b"),
            ops_applied: 2,
            files_backed_up: 1,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["ops_applied"], 2);
        assert_eq!(v["files_backed_up"], 1);
    }
}
