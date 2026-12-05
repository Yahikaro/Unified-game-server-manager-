//! Application settings (`settings.json`). See `docs/architecture/04-data-model.md`.
//!
//! Rules:
//! - Missing fields fall back to defaults, so old files keep loading.
//! - Unknown fields are preserved on save (forward compatibility with newer versions).
//! - Writes are atomic.

use crate::fsutil::write_atomic;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub const SETTINGS_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Ru,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExitWithRunningServers {
    #[default]
    Ask,
    Stop,
    Keep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateCheck {
    Off,
    #[default]
    Notify,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub theme: Theme,
    pub reduce_motion: bool,
    pub transparency: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            reduce_motion: false,
            transparency: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorSettings {
    pub start_with_windows: bool,
    pub start_minimized: bool,
    pub close_to_tray: bool,
    pub notifications: bool,
    pub on_exit_with_running_servers: ExitWithRunningServers,
    pub confirm_destructive: bool,
}

impl Default for BehaviorSettings {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            start_minimized: false,
            close_to_tray: true,
            notifications: true,
            on_exit_with_running_servers: ExitWithRunningServers::Ask,
            confirm_destructive: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StorageSettings {
    pub servers_dir: Option<PathBuf>,
    pub backups_dir: Option<PathBuf>,
    pub logs_dir: Option<PathBuf>,
    pub temp_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaintenanceSettings {
    /// How many log files to keep per topic. The spec caps this at 2.
    pub log_retention_per_topic: u8,
    /// Size at which an active log file is rotated.
    pub log_max_size_mb: u32,
    pub check_updates: UpdateCheck,
    pub cache_max_gb: u32,
}

impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self {
            log_retention_per_topic: 2,
            log_max_size_mb: 10,
            check_updates: UpdateCheck::Notify,
            cache_max_gb: 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema_version: u32,
    pub language: Language,
    pub appearance: AppearanceSettings,
    pub behavior: BehaviorSettings,
    pub storage: StorageSettings,
    pub maintenance: MaintenanceSettings,
    /// Fields written by a newer version of the app. Kept untouched on save.
    #[serde(flatten)]
    pub unknown: Map<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SETTINGS_SCHEMA_VERSION,
            language: Language::default(),
            appearance: AppearanceSettings::default(),
            behavior: BehaviorSettings::default(),
            storage: StorageSettings::default(),
            maintenance: MaintenanceSettings::default(),
            unknown: Map::new(),
        }
    }
}

impl Settings {
    /// Check value ranges. Called before every save and after load.
    pub fn validate(&self) -> Result<()> {
        let r = self.maintenance.log_retention_per_topic;
        if !(1..=2).contains(&r) {
            return Err(Error::InvalidSetting {
                field: "maintenance.log_retention_per_topic",
                reason: format!("must be 1 or 2, got {r}"),
            });
        }
        let s = self.maintenance.log_max_size_mb;
        if !(1..=500).contains(&s) {
            return Err(Error::InvalidSetting {
                field: "maintenance.log_max_size_mb",
                reason: format!("must be between 1 and 500, got {s}"),
            });
        }
        for (field, dir) in [
            ("storage.servers_dir", &self.storage.servers_dir),
            ("storage.backups_dir", &self.storage.backups_dir),
            ("storage.logs_dir", &self.storage.logs_dir),
            ("storage.temp_dir", &self.storage.temp_dir),
        ] {
            if let Some(d) = dir
                && !d.is_absolute()
            {
                return Err(Error::InvalidSetting {
                    field,
                    reason: format!("path must be absolute: {}", d.display()),
                });
            }
        }
        Ok(())
    }

    /// Load settings. A missing file yields defaults. A corrupt file is renamed
    /// to `settings.json.corrupt` and defaults are returned, so the app still
    /// starts; the caller gets `recovered = true` to tell the user.
    pub fn load(path: &Path) -> Result<LoadedSettings> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LoadedSettings {
                    settings: Settings::default(),
                    recovered_from_corruption: false,
                });
            }
            Err(e) => return Err(Error::io(path, e)),
        };
        match serde_json::from_slice::<Settings>(&bytes)
            .map_err(|e| e.to_string())
            .and_then(|s| {
                s.validate().map_err(|e| e.to_string())?;
                Ok(s)
            }) {
            Ok(settings) => Ok(LoadedSettings {
                settings,
                recovered_from_corruption: false,
            }),
            Err(reason) => {
                let backup = path.with_extension("json.corrupt");
                std::fs::rename(path, &backup).map_err(|e| Error::io(path, e))?;
                tracing::warn!(
                    topic = "app",
                    msg_key = "settings.recovered",
                    reason = %reason,
                    "settings file was invalid and has been reset; old copy kept as {}",
                    backup.display()
                );
                Ok(LoadedSettings {
                    settings: Settings::default(),
                    recovered_from_corruption: true,
                })
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let json = serde_json::to_vec_pretty(self).map_err(|e| Error::Json {
            path: path.into(),
            source: e,
        })?;
        write_atomic(path, &json)
    }
}

#[derive(Debug)]
pub struct LoadedSettings {
    pub settings: Settings,
    pub recovered_from_corruption: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let l = Settings::load(&dir.path().join("settings.json")).unwrap();
        assert_eq!(l.settings, Settings::default());
        assert!(!l.recovered_from_corruption);
    }

    #[test]
    fn roundtrip_preserves_unknown_fields_and_fills_missing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"language":"en","future_feature":{"x":1},"behavior":{"close_to_tray":false}}"#,
        )
        .unwrap();
        let s = Settings::load(&p).unwrap().settings;
        assert_eq!(s.language, Language::En);
        assert!(!s.behavior.close_to_tray);
        assert!(s.behavior.notifications, "missing nested field takes default");
        s.save(&p).unwrap();
        let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["future_feature"]["x"], 1);
    }

    #[test]
    fn corrupt_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, b"{ not json").unwrap();
        let l = Settings::load(&p).unwrap();
        assert!(l.recovered_from_corruption);
        assert!(dir.path().join("settings.json.corrupt").exists());
        assert!(!p.exists());
    }

    #[test]
    fn retention_above_two_is_rejected() {
        let mut s = Settings::default();
        s.maintenance.log_retention_per_topic = 3;
        assert_eq!(s.validate().unwrap_err().code(), "invalid_setting");
    }

    #[test]
    fn relative_storage_path_is_rejected() {
        let mut s = Settings::default();
        s.storage.backups_dir = Some("relative/dir".into());
        assert!(s.validate().is_err());
    }
}
