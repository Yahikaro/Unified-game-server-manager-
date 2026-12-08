//! Which files belong to a backup target.

use super::MANIFEST_ENTRY;
use super::util::system_time_nanos;
use crate::adapter::maintenance::BackupTargetSpec;
use crate::instance::MANIFEST_DIR;
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};

/// A file of the target as found on disk.
#[derive(Debug, Clone)]
pub(crate) struct SourceFile {
    /// Relative to the root, `/`-separated.
    pub rel: String,
    pub abs: PathBuf,
    pub size: u64,
    /// Modification time, nanoseconds since the Unix epoch.
    pub mtime_ns: i128,
}

/// Files of a target, sorted by relative path. Keys are relative paths.
pub(crate) type Snapshot = BTreeMap<String, SourceFile>;

/// Size and mtime of every file, for "did anything change?" comparisons.
pub(crate) fn stamps(s: &Snapshot) -> BTreeMap<&str, (u64, i128)> {
    s.iter().map(|(k, f)| (k.as_str(), (f.size, f.mtime_ns))).collect()
}

/// Drop `.` components; an empty result means the root itself.
fn normalize(p: &Path) -> PathBuf {
    p.components().filter(|c| !matches!(c, Component::CurDir)).collect()
}

struct Filter {
    exclude: Vec<PathBuf>,
}

impl Filter {
    fn new(target: &BackupTargetSpec) -> Self {
        Self {
            exclude: target
                .exclude
                .iter()
                .map(|p| normalize(p))
                .filter(|p| !p.as_os_str().is_empty())
                .collect(),
        }
    }

    fn excluded(&self, rel: &Path) -> bool {
        let first_is_ugsm = rel
            .components()
            .next()
            .is_some_and(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case(MANIFEST_DIR));
        first_is_ugsm || self.exclude.iter().any(|e| rel.starts_with(e))
    }
}

fn rel_string(rel: &Path) -> Result<String> {
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_str().ok_or_else(|| {
                Error::io(
                    rel,
                    io::Error::new(io::ErrorKind::InvalidData, "file name is not valid Unicode"),
                )
            })?),
            _ => {
                return Err(Error::io(
                    rel,
                    io::Error::new(io::ErrorKind::InvalidInput, "unexpected path component"),
                ));
            }
        }
    }
    Ok(parts.join("/"))
}

/// Walk the target. `Ok(None)` means the source is missing entirely (no root,
/// or none of the included paths exists). Symbolic links are skipped.
pub(crate) fn collect(root: &Path, target: &BackupTargetSpec) -> Result<Option<Snapshot>> {
    if !root.is_dir() {
        return Ok(None);
    }
    let filter = Filter::new(target);
    let mut out = Snapshot::new();
    let mut any = false;
    for inc in &target.include {
        let rel = normalize(inc);
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            tracing::warn!(path = %inc.display(), "backup include path ignored: must be relative without '..'");
            continue;
        }
        let abs = root.join(&rel);
        let meta = match std::fs::symlink_metadata(&abs) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(&abs, e)),
        };
        any = true;
        if !rel.as_os_str().is_empty() && filter.excluded(&rel) {
            continue;
        }
        if meta.is_dir() {
            visit(&abs, &rel, &filter, &mut out)?;
        } else if meta.is_file() {
            add_file(&abs, &rel, &mut out)?;
        }
    }
    Ok(any.then_some(out))
}

fn visit(dir: &Path, rel_dir: &Path, filter: &Filter, out: &mut Snapshot) -> Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::io(dir, e)),
    };
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(dir, e))?;
        let rel = rel_dir.join(entry.file_name());
        if filter.excluded(&rel) {
            continue;
        }
        let abs = entry.path();
        let ft = match entry.file_type() {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(&abs, e)),
        };
        if ft.is_symlink() {
            tracing::debug!(path = %abs.display(), "backup skips symbolic link");
        } else if ft.is_dir() {
            visit(&abs, &rel, filter, out)?;
        } else if ft.is_file() {
            add_file(&abs, &rel, out)?;
        }
    }
    Ok(())
}

fn add_file(abs: &Path, rel: &Path, out: &mut Snapshot) -> Result<()> {
    let meta = match std::fs::metadata(abs) {
        Ok(m) => m,
        // Deleted by a running server after it was listed.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::io(abs, e)),
    };
    let rel = rel_string(rel)?;
    if rel == MANIFEST_ENTRY {
        tracing::warn!(path = %abs.display(), "file named like the backup manifest is not backed up");
        return Ok(());
    }
    let mtime_ns = meta.modified().map(system_time_nanos).unwrap_or(0);
    out.insert(
        rel.clone(),
        SourceFile {
            rel,
            abs: abs.to_path_buf(),
            size: meta.len(),
            mtime_ns,
        },
    );
    Ok(())
}

/// Every regular file under `dir`, as (relative `/` path, absolute path).
/// Used for the restore-undo area, which has no include/exclude rules.
pub(crate) fn all_files(dir: &Path) -> Result<Vec<(PathBuf, PathBuf)>> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> Result<()> {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(Error::io(dir, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(dir, e))?;
            let p = entry.path();
            let ft = entry.file_type().map_err(|e| Error::io(&p, e))?;
            if ft.is_dir() {
                go(base, &p, out)?;
            } else {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_path_buf();
                out.push((rel, p));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(dir, dir, &mut out)?;
    Ok(out)
}
