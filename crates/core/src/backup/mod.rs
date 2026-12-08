//! Backups: see docs/architecture/07-backups.md.
//!
//! Every backup target of a server has a store directory
//! (`<backups_dir>/<server_id>/<target_id>/`, see [`store_dir`]) holding exactly
//! two slots: `primary.zip` (newest verified backup) and `intermediate.zip`
//! (the one before). A new archive is written to `.incoming.tmp`, verified,
//! renamed to `.verified.zip` and only then rotated into `primary`, so a crash
//! at any point leaves at least one complete, verified copy.
//! [`recover_interrupted`] finishes a rotation that was cut short.
//!
//! Archives are plain ZIP files (Deflate) so Windows Explorer can open them.
//! Each one carries a [`BackupManifest`] as the `ugsm-backup.json` entry with
//! the SHA-256 of every file.
//!
//! Test seams: the `*_with` variants take a [`BackupEnv`] that injects the
//! free-space query, the save-confirmation timeout and hooks that run between
//! the steps of a backup or restore.

mod archive;
mod restore;
mod schedule;
mod store;
mod util;
mod walk;

#[cfg(test)]
mod tests;

use crate::adapter::GameAdapter;
use crate::adapter::SaveControl;
use crate::adapter::maintenance::BackupTargetSpec;
use crate::instance::InstanceManifest;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use restore::{cleanup_stale_restore_undo, finalize_restore, restore, restore_with, undo_restore};
pub use schedule::{is_due, next_due, schedule, set_schedule};
pub use store::{create, create_with, ensure_before_change, ensure_before_change_with, recover_interrupted, status, verify};

/// Name of the manifest entry inside every archive.
pub const MANIFEST_ENTRY: &str = "ugsm-backup.json";
/// Current [`BackupManifest::format_version`].
pub const FORMAT_VERSION: u32 = 1;
/// How long a save-freeze backup waits for the game to confirm the save.
pub const DEFAULT_SAVE_TIMEOUT: Duration = Duration::from_secs(120);
/// How many times a stable-snapshot backup is attempted before it is marked
/// as possibly inconsistent.
pub const STABLE_SNAPSHOT_ATTEMPTS: u32 = 3;

/// One of the two backup slots of a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Primary,
    Intermediate,
}

impl Slot {
    /// Archive file name of the slot inside the store directory.
    pub fn file_name(self) -> &'static str {
        match self {
            Slot::Primary => store::PRIMARY,
            Slot::Intermediate => store::INTERMEDIATE,
        }
    }
}

/// How the files were copied, which tells how trustworthy the copy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    /// The server was stopped.
    Offline,
    /// The game was told to stop writing (`save-off`) for the copy.
    SaveFreeze,
    /// The server was running; files were compared before/after the copy.
    StableSnapshot,
}

/// Why a backup was made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reason {
    Manual,
    Scheduled,
    /// Automatic backup before a risky change: `mods`, `update`, `config`,
    /// `fix`, `restore`, ...
    BeforeChange {
        change: String,
    },
}

/// One archived file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative to the instance root, `/`-separated.
    pub path: String,
    pub size: u64,
    /// Lowercase hex.
    pub sha256: String,
    /// Modification time of the source file, Unix seconds.
    pub mtime_unix: i64,
}

/// Contents of the `ugsm-backup.json` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupManifest {
    pub format_version: u32,
    pub server_id: String,
    pub server_name: String,
    pub game_id: String,
    pub game_version: Option<String>,
    pub target_id: String,
    /// RFC 3339, UTC.
    pub created_at: String,
    pub strategy: Strategy,
    /// `false` when files kept changing while they were copied.
    pub consistent: bool,
    pub reason: Reason,
    pub total_bytes: u64,
    pub files: Vec<FileEntry>,
}

/// What the UI shows about a filled slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotInfo {
    pub slot: Slot,
    /// Size of the ZIP file itself.
    pub archive_bytes: u64,
    pub created_at: String,
    /// Last successful verification (RFC 3339, UTC).
    pub verified_at: Option<String>,
    pub strategy: Strategy,
    pub consistent: bool,
    pub reason: Reason,
    pub game_version: Option<String>,
    pub file_count: u32,
    /// Sum of the uncompressed file sizes.
    pub total_bytes: u64,
}

/// A restore that can still be undone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreUndoInfo {
    pub created_at: String,
    pub slot: Slot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetStatus {
    pub target: BackupTargetSpec,
    pub primary: Option<SlotInfo>,
    pub intermediate: Option<SlotInfo>,
    /// Effective schedule (`None` = manual only).
    pub interval_minutes: Option<u32>,
    /// When the next scheduled backup is due (RFC 3339, UTC).
    pub next_due: Option<String>,
    pub restore_undo: Option<RestoreUndoInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub ok: bool,
    pub checked_files: u32,
    /// Technical descriptions of what is wrong (English, for logs/details).
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub restored_files: u32,
    pub undo_available: bool,
}

/// Result of [`ensure_before_change`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "slot", rename_all = "snake_case")]
pub enum BeforeChange {
    /// A new backup was made; it is now the primary slot.
    Created(SlotInfo),
    /// The primary slot already matches the files on disk.
    AlreadyCurrent,
}

/// Implemented later by the process host (Phase 3). Lets a backup talk to a running server.
pub trait LiveServer: Send + Sync {
    fn send_command(&self, command: &str) -> crate::Result<()>;
    /// Blocks until a console line containing `marker` appears after this call, or timeout. Ok(false) = timeout.
    ///
    /// Note for implementers: the backup sends the freeze commands first and
    /// calls this right after, so a fast game may print the marker before the
    /// call. Implementations should also accept a marker printed since the
    /// last `send_command` call.
    fn wait_for_output(&self, marker: &str, timeout: Duration) -> crate::Result<bool>;
}

/// Everything a backup or restore of one target needs.
pub struct BackupContext<'a> {
    pub server_id: &'a str,
    /// Instance root directory.
    pub root: &'a Path,
    pub instance: &'a InstanceManifest,
    pub target: &'a BackupTargetSpec,
    /// `<backups_dir>/<server_id>/<target_id>/`, see [`store_dir`].
    pub store_dir: PathBuf,
    pub running: bool,
    pub live: Option<&'a dyn LiveServer>,
    pub save_control: Option<&'a dyn SaveControl>,
}

/// Free space (bytes available to the user) of the volume containing a path.
pub type SpaceFn<'a> = dyn Fn(&Path) -> std::io::Result<u64> + Sync + 'a;

/// Restore hook, see [`BackupEnv::after_extract`].
pub type ExtractHook<'a> = dyn Fn(&str) -> crate::Result<()> + Sync + 'a;

/// Injectable environment for backups and restores. Production code uses
/// [`BackupEnv::default`]; tests swap pieces to simulate a full disk, a game
/// that never confirms its save, files changing during the copy and so on.
pub struct BackupEnv<'a> {
    /// Free space query, `fs4::available_space` by default.
    pub available_space: &'a SpaceFn<'a>,
    /// How long to wait for the save marker in a save-freeze backup.
    pub save_timeout: Duration,
    /// Stable-snapshot backups: called with the attempt number (1-based) after
    /// the "before" snapshot and before the archive is written.
    pub between_snapshots: Option<&'a (dyn Fn(u32) + Sync)>,
    /// Called with the path of `.incoming.tmp` after it is written and before
    /// it is verified.
    pub before_verify: Option<&'a (dyn Fn(&Path) + Sync)>,
    /// Restore: called after every file is extracted and checked, with its
    /// archive path. An error aborts the restore (and rolls it back).
    pub after_extract: Option<&'a ExtractHook<'a>>,
}

fn system_available_space(path: &Path) -> std::io::Result<u64> {
    fs4::available_space(path)
}

impl Default for BackupEnv<'static> {
    fn default() -> Self {
        Self {
            available_space: &system_available_space,
            save_timeout: DEFAULT_SAVE_TIMEOUT,
            between_snapshots: None,
            before_verify: None,
            after_extract: None,
        }
    }
}

/// Store directory of one target: `<backups_dir>/<server_id>/<target_id>`.
pub fn store_dir(backups_dir: &Path, server_id: &str, target_id: &str) -> PathBuf {
    backups_dir.join(server_id).join(target_id)
}

/// The target used when an adapter does not describe its own: the whole
/// instance root.
pub fn default_target() -> BackupTargetSpec {
    BackupTargetSpec {
        id: "server".into(),
        title_key: "backups.target.server".into(),
        include: vec![PathBuf::from(".")],
        exclude: Vec::new(),
        default_interval_minutes: None,
        before_changes: true,
    }
}

/// Backup targets of a server: the adapter's, or [`default_target`].
pub fn targets_for(adapter: &dyn GameAdapter, instance: &InstanceManifest, root: &Path) -> Vec<BackupTargetSpec> {
    let targets = adapter.backups().map(|b| b.targets_in(instance, root)).unwrap_or_default();
    if targets.is_empty() { vec![default_target()] } else { targets }
}
