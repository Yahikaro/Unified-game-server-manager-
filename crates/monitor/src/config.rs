//! Module settings persisted in `<data-dir>/config.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use ugsm_monitor_proto::ModuleConfig;

pub const DEFAULT_HISTORY_MAX_MB: u32 = 50;
pub const HISTORY_MAX_MB_RANGE: std::ops::RangeInclusive<u32> = 5..=1024;

/// Effective settings (every field set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub background_history: bool,
    pub history_max_mb: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            background_history: false,
            history_max_mb: DEFAULT_HISTORY_MAX_MB,
        }
    }
}

impl Config {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("config.json")
    }

    /// Load from disk; a missing or invalid file yields defaults.
    pub fn load(data_dir: &Path) -> Self {
        let path = Self::path(data_dir);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        match serde_json::from_str::<ModuleConfig>(&text) {
            Ok(partial) => {
                let mut c = Self::default();
                // Ignore out-of-range values from a hand-edited file.
                let partial = ModuleConfig {
                    history_max_mb: partial.history_max_mb.filter(|v| HISTORY_MAX_MB_RANGE.contains(v)),
                    ..partial
                };
                let _ = c.apply(&partial);
                c
            }
            Err(e) => {
                crate::log_warn!("config.json is invalid, using defaults: {e}");
                Self::default()
            }
        }
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        let path = Self::path(data_dir);
        let tmp = path.with_extension("json.tmp");
        let text = serde_json::to_string_pretty(&self.to_proto()).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)
    }

    /// Partial update: only given fields change. Validates before changing anything.
    pub fn apply(&mut self, update: &ModuleConfig) -> Result<(), String> {
        if let Some(mb) = update.history_max_mb
            && !HISTORY_MAX_MB_RANGE.contains(&mb)
        {
            return Err(format!(
                "history_max_mb must be in {}..={}",
                HISTORY_MAX_MB_RANGE.start(),
                HISTORY_MAX_MB_RANGE.end()
            ));
        }
        if let Some(b) = update.background_history {
            self.background_history = b;
        }
        if let Some(mb) = update.history_max_mb {
            self.history_max_mb = mb;
        }
        Ok(())
    }

    pub fn to_proto(self) -> ModuleConfig {
        ModuleConfig {
            background_history: Some(self.background_history),
            history_max_mb: Some(self.history_max_mb),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_update_and_validation() {
        let mut c = Config::default();
        c.apply(&ModuleConfig {
            background_history: Some(true),
            history_max_mb: None,
        })
        .unwrap();
        assert_eq!(
            c,
            Config {
                background_history: true,
                history_max_mb: 50
            }
        );
        assert!(
            c.apply(&ModuleConfig {
                background_history: Some(false),
                history_max_mb: Some(4)
            })
            .is_err()
        );
        // Nothing changed on error.
        assert!(c.background_history);
        c.apply(&ModuleConfig {
            background_history: None,
            history_max_mb: Some(1024),
        })
        .unwrap();
        assert_eq!(c.history_max_mb, 1024);
    }

    #[test]
    fn persistence_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Config::load(dir.path()), Config::default());
        let c = Config {
            background_history: true,
            history_max_mb: 100,
        };
        c.save(dir.path()).unwrap();
        assert_eq!(Config::load(dir.path()), c);
        std::fs::write(Config::path(dir.path()), "{not json").unwrap();
        assert_eq!(Config::load(dir.path()), Config::default());
    }
}
