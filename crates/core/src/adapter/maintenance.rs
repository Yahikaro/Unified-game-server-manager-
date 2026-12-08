//! What an adapter tells the generic backup and diagnostics subsystems about a
//! server. The heavy lifting (archives, rotation, port probing, fixes with
//! rollback) lives in `crate::backup` and `crate::diagnostics`; adapters only
//! describe their game. See `docs/architecture/07-backups.md` and
//! `docs/architecture/10-diagnostics.md`.

use crate::instance::InstanceManifest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

/// One thing that can be backed up, e.g. "world" or "whole server".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupTargetSpec {
    /// Stable id, kebab-case: `world`, `server`. Used in folder names.
    pub id: String,
    /// Localization key of the title shown in the UI.
    pub title_key: String,
    /// Paths relative to the instance root (files or directories).
    /// `.` means the whole instance root.
    pub include: Vec<PathBuf>,
    /// Relative path prefixes to skip. `.ugsm` is always skipped.
    pub exclude: Vec<PathBuf>,
    /// Suggested schedule; `None` = manual and pre-change backups only.
    pub default_interval_minutes: Option<u32>,
    /// Target used for automatic backups before risky changes.
    pub before_changes: bool,
}

pub trait BackupProvider: Send + Sync {
    /// Backup targets of this server. At least one.
    fn targets(&self, instance: &InstanceManifest) -> Vec<BackupTargetSpec>;
    /// Same, for adapters whose targets depend on files of the instance (for
    /// example the world folder name). Defaults to [`Self::targets`].
    fn targets_in(&self, instance: &InstanceManifest, _root: &Path) -> Vec<BackupTargetSpec> {
        self.targets(instance)
    }
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

/// A network port the server listens on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortSpec {
    pub port: u16,
    pub udp: bool,
    /// Localization key describing the port ("game", "query", "rcon").
    pub purpose_key: String,
    /// Where the port is configured, so a conflict can be fixed by editing it.
    pub setting: Option<KeyValueRef>,
}

/// A `key=value` entry in a `.properties` / `.ini` style file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValueRef {
    /// Relative to the instance root.
    pub file: PathBuf,
    pub key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequiredKind {
    File,
    Directory,
}

/// A file or directory without which the server cannot start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequiredPath {
    /// Relative to the instance root.
    pub path: PathBuf,
    pub kind: RequiredKind,
    /// Safe to create empty if missing (data folders). Never true for game
    /// binaries: those are fixed by reinstalling.
    pub creatable: bool,
}

/// Java version range the server needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JavaRequirement {
    pub min_major: u32,
    pub max_major: Option<u32>,
}

/// A game-specific finding produced by an adapter. Same shape as the generic
/// ones so the UI renders all of them alike (`diag.<code>.*` keys).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterFinding {
    pub code: String,
    pub severity: FindingSeverity,
    pub params: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingSeverity {
    Info,
    Warning,
    Error,
}

pub trait DiagnosticsProvider: Send + Sync {
    fn ports(&self, instance: &InstanceManifest, root: &Path) -> Vec<PortSpec>;
    fn required_paths(&self, instance: &InstanceManifest) -> Vec<RequiredPath>;
    fn java(&self, _instance: &InstanceManifest) -> Option<JavaRequirement> {
        None
    }
    /// Game-specific read-only checks. Must not modify anything.
    fn extra_checks(&self, _instance: &InstanceManifest, _root: &Path) -> Vec<AdapterFinding> {
        Vec::new()
    }
}
