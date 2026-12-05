//! Store directory of a target: slots, rotation, crash recovery, creating and
//! verifying backups.

use super::archive::{self, verify_archive};
use super::util::{now_rfc3339, read_json, remove_file_force, sync_dir, write_json};
use super::walk::{self, Snapshot};
use super::*;
use crate::{Error, Result};
use std::collections::BTreeMap;
use std::fs::File;
use std::io;

pub(crate) const PRIMARY: &str = "primary.zip";
pub(crate) const INTERMEDIATE: &str = "intermediate.zip";
pub(crate) const INCOMING: &str = ".incoming.tmp";
pub(crate) const VERIFIED: &str = ".verified.zip";
pub(crate) const LOCK: &str = ".lock";
/// `created_at` of an archive → its last successful verification. Keyed by
/// the archive's own creation time, so it is unaffected by rotation.
pub(crate) const VERIFIED_INDEX: &str = "verified.json";

/// Exclusive per-store lock; released when dropped (the file handle closes).
pub(crate) struct StoreLock {
    _file: File,
}

/// Lock the store, creating it if needed. Busy → `backup_in_progress`.
pub(crate) fn lock_store(store_dir: &Path) -> Result<StoreLock> {
    std::fs::create_dir_all(store_dir).map_err(|e| Error::io(store_dir, e))?;
    let path = store_dir.join(LOCK);
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| Error::io(&path, e))?;
    match file.try_lock() {
        Ok(()) => Ok(StoreLock { _file: file }),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::op(
            "backup_in_progress",
            format!("another backup or restore of {} is running", store_dir.display()),
        )),
        Err(std::fs::TryLockError::Error(e)) => Err(Error::io(&path, e)),
    }
}

// ---------------------------------------------------------------------------
// Verification index
// ---------------------------------------------------------------------------

type VerifiedIndex = BTreeMap<String, String>;

fn load_index(store_dir: &Path) -> VerifiedIndex {
    match read_json::<VerifiedIndex>(&store_dir.join(VERIFIED_INDEX)) {
        Ok(v) => v.unwrap_or_default(),
        Err(e) => {
            tracing::warn!(error = %e, "ignoring unreadable backup verification index");
            VerifiedIndex::new()
        }
    }
}

fn verified_at(store_dir: &Path, created_at: &str) -> Option<String> {
    load_index(store_dir).get(created_at).cloned()
}

/// `created_at` of every archive in the store.
fn live_archives(store_dir: &Path) -> Vec<String> {
    [PRIMARY, INTERMEDIATE, VERIFIED]
        .iter()
        .filter_map(|n| archive::read_manifest(&store_dir.join(n)).ok())
        .map(|m| m.created_at)
        .collect()
}

/// Record a verification and drop entries of archives that no longer exist.
fn record_verified(store_dir: &Path, created_at: &str, at: &str) -> Result<()> {
    let mut index = load_index(store_dir);
    index.insert(created_at.to_string(), at.to_string());
    let live = live_archives(store_dir);
    index.retain(|k, _| k == created_at || live.contains(k));
    write_json(&store_dir.join(VERIFIED_INDEX), &index)
}

/// Drop index entries of rotated-out archives. Best effort.
fn prune_index(store_dir: &Path) {
    let mut index = load_index(store_dir);
    let live = live_archives(store_dir);
    let before = index.len();
    index.retain(|k, _| live.contains(k));
    if index.len() != before
        && let Err(e) = write_json(&store_dir.join(VERIFIED_INDEX), &index)
    {
        tracing::warn!(error = %e, "cannot prune backup verification index");
    }
}

// ---------------------------------------------------------------------------
// Rotation and recovery
// ---------------------------------------------------------------------------

fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// `.verified.zip` → primary, old primary → intermediate, old intermediate
/// deleted. Every step is a single rename/delete, and re-running after a crash
/// at any point completes it without losing the verified copies:
/// - primary still there → it has not been moved yet: drop intermediate, move it;
/// - primary gone → it is already intermediate: just promote `.verified.zip`.
fn finish_rotation(store_dir: &Path) -> Result<()> {
    let verified = store_dir.join(VERIFIED);
    if !exists(&verified) {
        return Ok(());
    }
    let primary = store_dir.join(PRIMARY);
    let intermediate = store_dir.join(INTERMEDIATE);
    if exists(&primary) {
        remove_file_force(&intermediate).map_err(|e| Error::io(&intermediate, e))?;
        std::fs::rename(&primary, &intermediate).map_err(|e| Error::io(&primary, e))?;
        sync_dir(store_dir);
    }
    std::fs::rename(&verified, &primary).map_err(|e| Error::io(&verified, e))?;
    sync_dir(store_dir);
    Ok(())
}

pub(crate) fn recover_locked(store_dir: &Path) -> Result<()> {
    let incoming = store_dir.join(INCOMING);
    remove_file_force(&incoming).map_err(|e| Error::io(&incoming, e))?;
    finish_rotation(store_dir)
}

/// Clean up after a crash: delete an unverified `.incoming.tmp` and finish a
/// rotation whose verified archive is still waiting. Called on app start and
/// before every backup. Does nothing while a backup of the store is running.
pub fn recover_interrupted(store_dir: &Path) -> Result<()> {
    if !store_dir.is_dir() {
        return Ok(());
    }
    let _lock = match lock_store(store_dir) {
        Ok(l) => l,
        Err(Error::Op {
            code: "backup_in_progress",
            ..
        }) => return Ok(()),
        Err(e) => return Err(e),
    };
    recover_locked(store_dir)
}

// ---------------------------------------------------------------------------
// Creating
// ---------------------------------------------------------------------------

fn slot_info(slot: Slot, archive_bytes: u64, m: &BackupManifest, verified_at: Option<String>) -> SlotInfo {
    SlotInfo {
        slot,
        archive_bytes,
        created_at: m.created_at.clone(),
        verified_at,
        strategy: m.strategy,
        consistent: m.consistent,
        reason: m.reason.clone(),
        game_version: m.game_version.clone(),
        file_count: u32::try_from(m.files.len()).unwrap_or(u32::MAX),
        total_bytes: m.total_bytes,
    }
}

/// Read a slot's manifest (only that entry) and describe it. `Ok(None)` = empty slot.
pub(crate) fn read_slot(store_dir: &Path, slot: Slot) -> Result<Option<(SlotInfo, BackupManifest)>> {
    let path = store_dir.join(slot.file_name());
    let bytes = match std::fs::metadata(&path) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::io(&path, e)),
    };
    let m = archive::read_manifest(&path)?;
    let info = slot_info(slot, bytes, &m, verified_at(store_dir, &m.created_at));
    Ok(Some((info, m)))
}

fn source(ctx: &BackupContext) -> Result<Snapshot> {
    walk::collect(ctx.root, ctx.target)?.ok_or_else(|| {
        Error::op(
            "backup_source_missing",
            format!("nothing to back up for target '{}' in {}", ctx.target.id, ctx.root.display()),
        )
    })
}

fn check_space(ctx: &BackupContext, env: &BackupEnv, files: &Snapshot) -> Result<()> {
    let source_bytes: u128 = files.values().map(|f| f.size as u128).sum();
    let needed = source_bytes * 11 / 10;
    match (env.available_space)(&ctx.store_dir) {
        Ok(available) if (available as u128) < needed => Err(Error::op(
            "backup_no_space",
            format!(
                "need about {needed} bytes in {}, {available} available",
                ctx.store_dir.display()
            ),
        )),
        Ok(_) => Ok(()),
        Err(e) => {
            tracing::warn!(error = %e, dir = %ctx.store_dir.display(), "cannot query free space, trying anyway");
            Ok(())
        }
    }
}

/// Run `body` between the game's freeze and thaw commands. Thaw commands are
/// sent whatever happens.
fn with_save_freeze<T>(
    live: &dyn LiveServer,
    sc: &dyn SaveControl,
    env: &BackupEnv,
    body: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let frozen = (|| {
        for c in sc.freeze_commands() {
            live.send_command(&c)?;
        }
        let marker = sc.saved_marker();
        if !live.wait_for_output(&marker, env.save_timeout)? {
            return Err(Error::op(
                "backup_save_timeout",
                format!(
                    "the server did not confirm the save ('{marker}') within {}s",
                    env.save_timeout.as_secs()
                ),
            ));
        }
        body()
    })();
    for c in sc.thaw_commands() {
        if let Err(e) = live.send_command(&c) {
            tracing::error!(command = %c, error = %e, "failed to resume saving after a backup");
        }
    }
    frozen
}

/// Write the archive to `.incoming.tmp` with the strategy for the context.
fn write_incoming(ctx: &BackupContext, env: &BackupEnv, header: BackupManifest, first: Snapshot) -> Result<BackupManifest> {
    let incoming = ctx.store_dir.join(INCOMING);
    match (ctx.running, ctx.live, ctx.save_control) {
        (false, ..) => archive::write_archive(&incoming, &first, header),
        (true, Some(live), Some(sc)) => with_save_freeze(live, sc, env, || {
            let files = source(ctx)?;
            archive::write_archive(&incoming, &files, header)
        }),
        (true, ..) => {
            let mut attempt = 0;
            loop {
                attempt += 1;
                let before = source(ctx)?;
                if let Some(hook) = env.between_snapshots {
                    hook(attempt);
                }
                let mut m = archive::write_archive(&incoming, &before, header.clone())?;
                let after = source(ctx)?;
                if walk::stamps(&before) == walk::stamps(&after) {
                    return Ok(m);
                }
                if attempt >= STABLE_SNAPSHOT_ATTEMPTS {
                    tracing::warn!(target = %ctx.target.id, "files kept changing during the backup; marked inconsistent");
                    m.consistent = false;
                    // The manifest entry inside the archive must say so too.
                    return archive::write_archive(&incoming, &before, m);
                }
            }
        }
    }
}

/// Make a backup of the target and rotate it into the primary slot.
pub fn create(ctx: &BackupContext, reason: Reason) -> Result<SlotInfo> {
    create_with(ctx, reason, &BackupEnv::default())
}

/// [`create`] with an injected environment (tests).
pub fn create_with(ctx: &BackupContext, reason: Reason, env: &BackupEnv) -> Result<SlotInfo> {
    let _lock = lock_store(&ctx.store_dir)?;
    recover_locked(&ctx.store_dir)?;
    let first = source(ctx)?;
    check_space(ctx, env, &first)?;

    let strategy = match (ctx.running, ctx.live.is_some() && ctx.save_control.is_some()) {
        (false, _) => Strategy::Offline,
        (true, true) => Strategy::SaveFreeze,
        (true, false) => Strategy::StableSnapshot,
    };
    let header = BackupManifest {
        format_version: FORMAT_VERSION,
        server_id: ctx.server_id.to_string(),
        server_name: ctx.instance.name.clone(),
        game_id: ctx.instance.game_id.clone(),
        game_version: ctx.instance.version.game.clone(),
        target_id: ctx.target.id.clone(),
        created_at: now_rfc3339(),
        strategy,
        consistent: true,
        reason,
        total_bytes: 0,
        files: Vec::new(),
    };

    let incoming = ctx.store_dir.join(INCOMING);
    let result = (|| {
        let manifest = write_incoming(ctx, env, header, first)?;
        if let Some(hook) = env.before_verify {
            hook(&incoming);
        }
        let (report, _) = verify_archive(&incoming);
        if !report.ok {
            return Err(Error::op("backup_verify_failed", report.problems.join("; ")));
        }
        Ok(manifest)
    })();
    let manifest = match result {
        Ok(m) => m,
        Err(e) => {
            let _ = remove_file_force(&incoming);
            return Err(e);
        }
    };

    let verified_now = now_rfc3339();
    let verified = ctx.store_dir.join(VERIFIED);
    let promote = (|| {
        record_verified(&ctx.store_dir, &manifest.created_at, &verified_now)?;
        remove_file_force(&verified).map_err(|e| Error::io(&verified, e))?;
        std::fs::rename(&incoming, &verified).map_err(|e| Error::io(&incoming, e))
    })();
    if let Err(e) = promote {
        let _ = remove_file_force(&incoming);
        return Err(e);
    }
    sync_dir(&ctx.store_dir);
    finish_rotation(&ctx.store_dir)?;
    prune_index(&ctx.store_dir);

    let primary = ctx.store_dir.join(PRIMARY);
    let bytes = std::fs::metadata(&primary).map_err(|e| Error::io(&primary, e))?.len();
    Ok(slot_info(Slot::Primary, bytes, &manifest, Some(verified_now)))
}

/// Before a risky change: make sure the primary slot holds the current state.
/// If the primary's file list (path, size, mtime) equals the files on disk,
/// nothing is done, so repeated changes do not push the only good copy out.
pub fn ensure_before_change(ctx: &BackupContext, change: &str) -> Result<BeforeChange> {
    ensure_before_change_with(ctx, change, &BackupEnv::default())
}

/// [`ensure_before_change`] with an injected environment (tests).
pub fn ensure_before_change_with(ctx: &BackupContext, change: &str, env: &BackupEnv) -> Result<BeforeChange> {
    recover_interrupted(&ctx.store_dir)?;
    let primary = match read_slot(&ctx.store_dir, Slot::Primary) {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(error = %e, "primary backup unreadable; making a new one");
            None
        }
    };
    if let (Some((_, manifest)), Some(current)) = (primary, walk::collect(ctx.root, ctx.target)?) {
        let in_backup: BTreeMap<&str, (u64, i64)> = manifest
            .files
            .iter()
            .map(|f| (f.path.as_str(), (f.size, f.mtime_unix)))
            .collect();
        let on_disk: BTreeMap<&str, (u64, i64)> = current
            .values()
            .map(|f| (f.rel.as_str(), (f.size, util::nanos_to_unix_secs(f.mtime_ns))))
            .collect();
        if in_backup == on_disk {
            return Ok(BeforeChange::AlreadyCurrent);
        }
    }
    let reason = Reason::BeforeChange {
        change: change.to_string(),
    };
    create_with(ctx, reason, env).map(BeforeChange::Created)
}

/// Fully check an archive. Records `verified_at` when it is fine.
pub fn verify(store_dir: &Path, slot: Slot) -> Result<VerifyReport> {
    let _lock = lock_store(store_dir)?;
    let path = store_dir.join(slot.file_name());
    if !exists(&path) {
        return Err(Error::op("backup_slot_empty", format!("{} does not exist", path.display())));
    }
    let (report, manifest) = verify_archive(&path);
    if let (true, Some(m)) = (report.ok, manifest) {
        record_verified(store_dir, &m.created_at, &now_rfc3339())?;
    }
    Ok(report)
}

/// What the UI shows for a target. Reads only the manifest entries.
/// An unreadable slot is reported as empty (and logged).
pub fn status(store_dir: &Path, target: &BackupTargetSpec, root: &Path) -> Result<TargetStatus> {
    let read = |slot| match read_slot(store_dir, slot) {
        Ok(s) => s.map(|(info, _)| info),
        Err(e) => {
            tracing::warn!(error = %e, ?slot, "cannot read backup slot");
            None
        }
    };
    let primary = read(Slot::Primary);
    let intermediate = read(Slot::Intermediate);
    let interval_minutes = schedule::schedule(store_dir, target);
    let next_due = schedule::next_due_from(primary.as_ref().map(|p| p.created_at.as_str()), interval_minutes);
    Ok(TargetStatus {
        target: target.clone(),
        primary,
        intermediate,
        interval_minutes,
        next_due,
        restore_undo: restore::undo_info(root, &target.id),
    })
}
