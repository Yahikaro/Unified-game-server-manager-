//! Declarative description of a game's settings, so the UI can render Basic
//! and Advanced forms without game-specific code.

use crate::instance::InstanceManifest;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigLevel {
    Basic,
    Advanced,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldKind {
    Bool,
    Integer { min: i64, max: i64, unit: Option<String> },
    Text { max_len: u32, secret: bool },
    Choice { options: Vec<String> },
    Port,
    Path { directory: bool },
}

/// Where a value lives. Used to produce an exact diff before anything is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldLocation {
    /// Key inside a config file relative to the instance root.
    File { path: PathBuf, format: FileFormat, key: String },
    /// Part of the launch command (e.g. `-Xmx` for Java).
    LaunchArgument,
    /// Stored only in `instance.json`.
    Instance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    Properties,
    Ini,
    Json,
    Toml,
    Yaml,
    Cfg,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigField {
    /// Stable id, e.g. `max_players`.
    pub id: String,
    /// Localization key for the label; `<label_key>.hint` holds the help text.
    pub label_key: String,
    pub kind: FieldKind,
    pub level: ConfigLevel,
    pub location: FieldLocation,
    pub default: Value,
    /// Change requires a server restart to take effect.
    pub needs_restart: bool,
}

pub type ConfigValues = BTreeMap<String, Value>;

/// A proposed set of file changes shown to the user before writing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ChangePlan {
    pub files: Vec<FileChange>,
    /// Whether a backup must be taken first (destructive changes).
    pub requires_backup: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: String,
}

pub trait ConfigSchema: Send + Sync {
    fn fields(&self, instance: &InstanceManifest) -> crate::Result<Vec<ConfigField>>;
    fn read(&self, instance: &InstanceManifest, root: &std::path::Path) -> crate::Result<ConfigValues>;
    /// Compute changes. Must not write to disk.
    fn plan_write(&self, instance: &InstanceManifest, root: &std::path::Path, values: &ConfigValues)
    -> crate::Result<ChangePlan>;
}
