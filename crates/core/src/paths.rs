//! Default on-disk locations. See the table in `docs/architecture/02-overview.md`.

use crate::settings::StorageSettings;
use crate::{Error, Result};
use std::path::PathBuf;

const APP_DIR: &str = "UGSM";

/// Resolved directories the application works with.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AppPaths {
    /// Settings and database (`%APPDATA%\UGSM`). Not user-configurable.
    pub config_dir: PathBuf,
    /// Shared runtimes such as Java and SteamCMD (`%LOCALAPPDATA%\UGSM\runtimes`).
    pub runtimes_dir: PathBuf,
    /// Optional modules such as monitoring (`%LOCALAPPDATA%\UGSM\modules`).
    pub modules_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub temp_dir: PathBuf,
    pub servers_dir: PathBuf,
    pub backups_dir: PathBuf,
}

/// Base directories coming from the OS. Kept separate so tests can inject them.
#[derive(Debug, Clone)]
pub struct BaseDirs {
    pub roaming: PathBuf,
    pub local: PathBuf,
    pub documents: PathBuf,
}

impl BaseDirs {
    pub fn from_os() -> Result<Self> {
        let roaming = dirs::config_dir().ok_or(Error::NoUserDir("config"))?;
        let local = dirs::data_local_dir().ok_or(Error::NoUserDir("local data"))?;
        let documents = dirs::document_dir()
            .or_else(dirs::home_dir)
            .ok_or(Error::NoUserDir("documents"))?;
        Ok(Self {
            roaming,
            local,
            documents,
        })
    }
}

impl AppPaths {
    /// Combine OS base directories with user overrides from settings.
    pub fn resolve(base: &BaseDirs, storage: &StorageSettings) -> Self {
        let local = base.local.join(APP_DIR);
        Self {
            config_dir: base.roaming.join(APP_DIR),
            runtimes_dir: local.join("runtimes"),
            modules_dir: local.join("modules"),
            logs_dir: storage.logs_dir.clone().unwrap_or_else(|| local.join("logs")),
            temp_dir: storage.temp_dir.clone().unwrap_or_else(|| local.join("cache")),
            servers_dir: storage
                .servers_dir
                .clone()
                .unwrap_or_else(|| base.documents.join("UGSM Servers")),
            backups_dir: storage
                .backups_dir
                .clone()
                .unwrap_or_else(|| base.documents.join("UGSM Backups")),
        }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    pub fn database_file(&self) -> PathBuf {
        self.config_dir.join("ugsm.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_win_over_defaults() {
        let base = BaseDirs {
            roaming: "/r".into(),
            local: "/l".into(),
            documents: "/d".into(),
        };
        let mut s = StorageSettings::default();
        let p = AppPaths::resolve(&base, &s);
        assert_eq!(p.servers_dir, PathBuf::from("/d/UGSM Servers"));
        assert_eq!(p.logs_dir, PathBuf::from("/l/UGSM/logs"));
        s.servers_dir = Some("/games".into());
        assert_eq!(AppPaths::resolve(&base, &s).servers_dir, PathBuf::from("/games"));
        assert_eq!(p.settings_file(), PathBuf::from("/r/UGSM/settings.json"));
    }
}
