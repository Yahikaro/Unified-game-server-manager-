//! Restoring a slot, with an undo area (`<root>/.ugsm/restore-undo/<target_id>/`)
//! that holds the files the restore replaced:
//! - `files/...` — the previous files, moved (not copied) out of the way;
//! - `undo.json` — when, from which slot, and which files were extracted.

use super::archive::{self, hash_copy, verify_archive};
use super::util::{
    move_file, now_rfc3339, parse_rfc3339, prune_empty_dirs, read_json, remove_file_force, remove_tree, safe_rel_path,
    unix_secs_to_system_time, write_json,
};
use super::{BackupContext, BackupEnv, FileEntry, RestoreReport, RestoreUndoInfo, Slot, store, walk};
use crate::instance::MANIFEST_DIR;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};
use std::time::Duration;
use time::OffsetDateTime;

const UNDO_ROOT: &str = "restore-undo";
const UNDO_FILE: &str = "undo.json";
const UNDO_FILES_DIR: &str = "files";

#[derive(Debug, Serialize, Deserialize)]
struct UndoFile {
    created_at: String,
    slot: Slot,
    /// Archive paths written by the restore; removed again on undo.
    extracted: Vec<String>,
}

fn undo_root(root: &Path) -> PathBuf {
    root.join(MANIFEST_DIR).join(UNDO_ROOT)
}

fn undo_dir(root: &Path, target_id: &str) -> Result<PathBuf> {
    match safe_rel_path(target_id) {
        Some(p) if p.components().count() == 1 => Ok(undo_root(root).join(p)),
        _ => Err(Error::io(
            target_id,
            io::Error::new(io::ErrorKind::InvalidInput, "invalid backup target id"),
        )),
    }
}

/// The pending restore undo of a target, if any.
pub(crate) fn undo_info(root: &Path, target_id: &str) -> Option<RestoreUndoInfo> {
    let dir = undo_dir(root, target_id).ok()?;
    let undo: UndoFile = read_json(&dir.join(UNDO_FILE)).ok()??;
    Some(RestoreUndoInfo {
        created_at: undo.created_at,
        slot: undo.slot,
    })
}

fn failed(detail: impl Into<String>) -> Error {
    Error::op("restore_failed_rolled_back", detail)
}

/// Extract one entry to `dest`, set its mtime, then re-read it from disk and
/// check size and SHA-256 against the manifest.
fn extract_one(zip: &mut archive::Reader, entry: &FileEntry, dest: &Path) -> Result<()> {
    let mut zf = zip.by_name(&entry.path).map_err(|e| Error::io(dest, io::Error::other(e)))?;
    #[cfg(unix)]
    let mode = zf.unix_mode();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    let out = File::create(dest).map_err(|e| Error::io(dest, e))?;
    let mut w = BufWriter::new(out);
    hash_copy(&mut zf, &mut w).map_err(|e| Error::io(dest, e))?;
    let out = w.into_inner().map_err(|e| Error::io(dest, e.into_error()))?;
    out.set_modified(unix_secs_to_system_time(entry.mtime_unix))
        .map_err(|e| Error::io(dest, e))?;
    out.sync_all().map_err(|e| Error::io(dest, e))?;
    drop(out);

    let written = File::open(dest).map_err(|e| Error::io(dest, e))?;
    let (size, sha) = hash_copy(io::BufReader::new(written), io::sink()).map_err(|e| Error::io(dest, e))?;
    if size != entry.size || sha != entry.sha256 {
        return Err(Error::io(
            dest,
            io::Error::new(
                io::ErrorKind::InvalidData,
                "restored file does not match the backup's SHA-256",
            ),
        ));
    }
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(mode & 0o7777));
    }
    Ok(())
}

/// Put moved files back and drop written ones. Returns the first error.
fn roll_back(root: &Path, files_dir: &Path, written: &[PathBuf], moved: &[PathBuf]) -> Result<()> {
    let mut first_err = None;
    for dest in written {
        if let Err(e) = remove_file_force(dest) {
            first_err.get_or_insert(Error::io(dest, e));
        } else if let Some(parent) = dest.parent() {
            prune_empty_dirs(parent, root);
        }
    }
    for rel in moved {
        let from = files_dir.join(rel);
        if let Err(e) = move_file(&from, &root.join(rel)) {
            first_err.get_or_insert(Error::io(&from, e));
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Restore a slot over the target's current files. The server must be
/// stopped. The current files are kept in the undo area until
/// [`finalize_restore`] (or [`cleanup_stale_restore_undo`]); any failure puts
/// them back automatically.
pub fn restore(ctx: &BackupContext, slot: Slot) -> Result<RestoreReport> {
    restore_with(ctx, slot, &BackupEnv::default())
}

/// [`restore`] with an injected environment (tests).
pub fn restore_with(ctx: &BackupContext, slot: Slot, env: &BackupEnv) -> Result<RestoreReport> {
    if ctx.running {
        return Err(Error::op(
            "restore_server_running",
            "stop the server before restoring a backup",
        ));
    }
    let _lock = store::lock_store(&ctx.store_dir)?;
    store::recover_locked(&ctx.store_dir)?;
    let archive_path = ctx.store_dir.join(slot.file_name());
    if std::fs::symlink_metadata(&archive_path).is_err() {
        return Err(Error::op(
            "backup_slot_empty",
            format!("{} does not exist", archive_path.display()),
        ));
    }
    let (report, manifest) = verify_archive(&archive_path);
    let manifest = match (report.ok, manifest) {
        (true, Some(m)) => m,
        _ => {
            return Err(failed(format!(
                "the backup failed verification: {}",
                report.problems.join("; ")
            )));
        }
    };
    // Validated by verify_archive, so `safe_rel_path` cannot fail here.
    let planned: Vec<(&FileEntry, PathBuf)> = manifest
        .files
        .iter()
        .filter_map(|f| safe_rel_path(&f.path).map(|rel| (f, rel)))
        .collect();

    let undo = undo_dir(ctx.root, &ctx.target.id)?;
    remove_tree(&undo).map_err(|e| Error::io(&undo, e))?;
    let files_dir = undo.join(UNDO_FILES_DIR);

    // Everything the target covers now, plus any other file in the way.
    let mut to_move: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (rel, f) in walk::collect(ctx.root, ctx.target)?.unwrap_or_default() {
        if let Some(p) = safe_rel_path(&rel) {
            to_move.insert(rel, p);
        } else {
            tracing::warn!(path = %f.abs.display(), "restore leaves a file with an unusual name in place");
        }
    }
    for (entry, rel) in &planned {
        match std::fs::symlink_metadata(ctx.root.join(rel)) {
            Ok(m) if m.is_dir() => return Err(failed(format!("{}: a directory is in the way", entry.path))),
            Ok(_) => {
                to_move.insert(entry.path.clone(), rel.clone());
            }
            Err(_) => {}
        }
    }

    let mut moved: Vec<PathBuf> = Vec::with_capacity(to_move.len());
    let mut written: Vec<PathBuf> = Vec::with_capacity(planned.len());
    let outcome = (|| -> Result<u32> {
        for rel in to_move.values() {
            let from = ctx.root.join(rel);
            move_file(&from, &files_dir.join(rel)).map_err(|e| Error::io(&from, e))?;
            moved.push(rel.clone());
        }
        write_json(
            &undo.join(UNDO_FILE),
            &UndoFile {
                created_at: now_rfc3339(),
                slot,
                extracted: planned.iter().map(|(f, _)| f.path.clone()).collect(),
            },
        )?;
        let mut zip = archive::open(&archive_path)?;
        for (entry, rel) in &planned {
            let dest = ctx.root.join(rel);
            written.push(dest.clone());
            extract_one(&mut zip, entry, &dest)?;
            if let Some(hook) = env.after_extract {
                hook(&entry.path)?;
            }
        }
        Ok(u32::try_from(planned.len()).unwrap_or(u32::MAX))
    })();

    match outcome {
        Ok(restored_files) => Ok(RestoreReport {
            restored_files,
            undo_available: true,
        }),
        Err(e) => match roll_back(ctx.root, &files_dir, &written, &moved) {
            Ok(()) => {
                if let Err(clean) = remove_tree(&undo) {
                    tracing::warn!(error = %clean, "cannot remove restore undo area after rollback");
                }
                Err(failed(e.to_string()))
            }
            Err(rb) => {
                tracing::error!(error = %e, rollback_error = %rb, undo = %undo.display(), "restore rollback failed");
                Err(Error::op(
                    "restore_rollback_failed",
                    format!(
                        "{e}; rolling back also failed ({rb}); previous files are kept in {}",
                        undo.display()
                    ),
                ))
            }
        },
    }
}

/// Undo the last restore of a target: remove the restored files and put the
/// previous ones back.
pub fn undo_restore(root: &Path, target_id: &str) -> Result<()> {
    let undo = undo_dir(root, target_id)?;
    let Some(info) = read_json::<UndoFile>(&undo.join(UNDO_FILE))? else {
        return Err(Error::op("restore_no_undo", format!("no restore to undo for '{target_id}'")));
    };
    for rel in &info.extracted {
        let Some(rel) = safe_rel_path(rel) else { continue };
        let p = root.join(rel);
        remove_file_force(&p).map_err(|e| Error::io(&p, e))?;
        if let Some(parent) = p.parent() {
            prune_empty_dirs(parent, root);
        }
    }
    let files_dir = undo.join(UNDO_FILES_DIR);
    for (rel, abs) in walk::all_files(&files_dir)? {
        let dest = root.join(&rel);
        move_file(&abs, &dest).map_err(|e| Error::io(&abs, e))?;
    }
    remove_tree(&undo).map_err(|e| Error::io(&undo, e))
}

/// Keep the restored files for good: delete the undo area of a target.
pub fn finalize_restore(root: &Path, target_id: &str) -> Result<()> {
    let undo = undo_dir(root, target_id)?;
    remove_tree(&undo).map_err(|e| Error::io(&undo, e))
}

/// Delete restore undo areas older than `max_age`. Returns how many were removed.
pub fn cleanup_stale_restore_undo(root: &Path, max_age: Duration) -> Result<u32> {
    let dir = undo_root(root);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(Error::io(&dir, e)),
    };
    let now = OffsetDateTime::now_utc();
    let max_age = time::Duration::try_from(max_age).unwrap_or(time::Duration::MAX);
    let mut removed = 0;
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(&dir, e))?;
        let path = entry.path();
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let created = read_json::<UndoFile>(&path.join(UNDO_FILE))
            .ok()
            .flatten()
            .and_then(|u| parse_rfc3339(&u.created_at))
            .or_else(|| entry.metadata().and_then(|m| m.modified()).ok().map(OffsetDateTime::from));
        let stale = created.is_none_or(|c| now - c >= max_age);
        if stale {
            remove_tree(&path).map_err(|e| Error::io(&path, e))?;
            removed += 1;
        }
    }
    Ok(removed)
}
