//! Server instance manifest (`<server dir>/.ugsm/instance.json`).
//! See `docs/architecture/04-data-model.md`.

use crate::fsutil::write_atomic;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const INSTANCE_SCHEMA_VERSION: u32 = 1;
pub const MANIFEST_DIR: &str = ".ugsm";
pub const MANIFEST_FILE: &str = "instance.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstanceManifest {
    pub schema_version: u32,
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub created_at: String,
    #[serde(default)]
    pub version: VersionInfo,
    #[serde(default)]
    pub config: InstanceConfig,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub notes: String,
    /// Adapter-specific data and fields from newer app versions.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct VersionInfo {
    pub game: Option<String>,
    pub loader: Option<LoaderInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoaderInfo {
    pub kind: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct InstanceConfig {
    pub basic: BTreeMap<String, Value>,
    pub advanced: AdvancedConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AdvancedConfig {
    pub extra_args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub priority: ProcessPriority,
    /// Logical CPU indices the server may run on. `None` = all.
    pub affinity: Option<Vec<u16>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProcessPriority {
    Idle,
    BelowNormal,
    #[default]
    Normal,
    AboveNormal,
    High,
}

impl InstanceManifest {
    pub fn path_in(root: &Path) -> PathBuf {
        root.join(MANIFEST_DIR).join(MANIFEST_FILE)
    }

    pub fn load(root: &Path) -> Result<Self> {
        let path = Self::path_in(root);
        let bytes = std::fs::read(&path).map_err(|e| Error::io(&path, e))?;
        serde_json::from_slice(&bytes).map_err(|e| Error::Json { path, source: e })
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let path = Self::path_in(root);
        let json = serde_json::to_vec_pretty(self).map_err(|e| Error::Json {
            path: path.clone(),
            source: e,
        })?;
        write_atomic(&path, &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip_keeps_adapter_extras() {
        let dir = tempfile::tempdir().unwrap();
        let json = r#"{"schema_version":1,"id":"01J","game_id":"test-game","name":"Мой сервер","created_at":"2026-12-05T10:00:00Z","pz":{"ini":"servertest.ini"}}"#;
        std::fs::create_dir_all(dir.path().join(MANIFEST_DIR)).unwrap();
        std::fs::write(InstanceManifest::path_in(dir.path()), json).unwrap();
        let m = InstanceManifest::load(dir.path()).unwrap();
        assert_eq!(m.name, "Мой сервер");
        assert_eq!(m.config.advanced.priority, ProcessPriority::Normal);
        m.save(dir.path()).unwrap();
        let again = InstanceManifest::load(dir.path()).unwrap();
        assert_eq!(again.extra["pz"]["ini"], "servertest.ini");
    }
}
