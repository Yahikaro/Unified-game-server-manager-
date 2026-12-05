//! File layout of a Project Zomboid dedicated server.
//!
//! Two independent roots:
//! * **install dir** — SteamCMD target (`jre64`, `projectzomboid.jar`, `ProjectZomboidServer.bat`,
//!   and Workshop downloads under `steamapps/workshop/content/108600`).
//! * **cache dir** — the "Zomboid" data folder (`Server/`, `Saves/`, `db/`, `Logs/`, `backups/`).
//!   By default it is `%USERPROFILE%\Zomboid`, shared with the player's own game. UGSM always
//!   launches its servers with `-cachedir=<server data dir>` so that managed servers never
//!   share configs or worlds with the user's game or with each other.

use std::path::{Path, PathBuf};

/// Server name as passed in `-servername`. Determines all config/save file names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerName(String);

impl ServerName {
    /// PZ uses the name directly in file names, so only conservative characters are allowed.
    pub fn new(name: &str) -> crate::Result<Self> {
        let ok = !name.is_empty()
            && name.len() <= 64
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if ok {
            Ok(Self(name.to_string()))
        } else {
            Err(crate::Error::InvalidValue {
                key: "servername".into(),
                msg: "use 1-64 latin letters, digits, '_' or '-'".into(),
            })
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for ServerName {
    fn default() -> Self {
        Self("servertest".into())
    }
}

#[derive(Debug, Clone)]
pub struct InstallLayout {
    pub root: PathBuf,
}

impl InstallLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn java_exe(&self) -> PathBuf {
        if cfg!(windows) {
            self.root.join("jre64").join("bin").join("java.exe")
        } else {
            self.root.join("jre64").join("bin").join("java")
        }
    }
    pub fn game_jar(&self) -> PathBuf {
        self.root.join("projectzomboid.jar")
    }
    pub fn start_bat(&self) -> PathBuf {
        self.root.join("ProjectZomboidServer.bat")
    }
    /// Linux build of the dedicated server ships `start-server.sh` and `ProjectZomboid64.json`.
    pub fn start_sh(&self) -> PathBuf {
        self.root.join("start-server.sh")
    }
    pub fn workshop_content(&self) -> PathBuf {
        self.root
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(crate::GAME_APP_ID.to_string())
    }
    pub fn workshop_acf(&self) -> PathBuf {
        self.root
            .join("steamapps")
            .join("workshop")
            .join(format!("appworkshop_{}.acf", crate::GAME_APP_ID))
    }
    pub fn app_manifest(&self) -> PathBuf {
        self.root
            .join("steamapps")
            .join(format!("appmanifest_{}.acf", crate::SERVER_APP_ID))
    }
    /// Local (non-Workshop) mods placed next to the server.
    pub fn local_mods(&self) -> PathBuf {
        self.root.join("mods")
    }
}

#[derive(Debug, Clone)]
pub struct DataLayout {
    pub root: PathBuf,
    pub name: ServerName,
}

impl DataLayout {
    pub fn new(root: impl Into<PathBuf>, name: ServerName) -> Self {
        Self {
            root: root.into(),
            name,
        }
    }
    fn server_dir(&self) -> PathBuf {
        self.root.join("Server")
    }
    pub fn ini(&self) -> PathBuf {
        self.server_dir()
            .join(format!("{}.ini", self.name.as_str()))
    }
    pub fn sandbox_vars(&self) -> PathBuf {
        self.server_dir()
            .join(format!("{}_SandboxVars.lua", self.name.as_str()))
    }
    pub fn spawn_regions(&self) -> PathBuf {
        self.server_dir()
            .join(format!("{}_spawnregions.lua", self.name.as_str()))
    }
    pub fn spawn_points(&self) -> PathBuf {
        self.server_dir()
            .join(format!("{}_spawnpoints.lua", self.name.as_str()))
    }
    /// World save.
    pub fn save_dir(&self) -> PathBuf {
        self.root
            .join("Saves")
            .join("Multiplayer")
            .join(self.name.as_str())
    }
    /// Accounts, whitelist, bans (SQLite).
    pub fn user_db(&self) -> PathBuf {
        self.root
            .join("db")
            .join(format!("{}.db", self.name.as_str()))
    }
    pub fn version_file(&self) -> PathBuf {
        self.root.join("version.txt")
    }
    /// Main server log, rewritten on every start.
    pub fn console_log(&self) -> PathBuf {
        self.root.join("server-console.txt")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("Logs")
    }
    /// The game's own rotating backups (`BackupsOnStart`, `BackupsPeriod`). Read-only for UGSM.
    pub fn builtin_backups(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn local_mods(&self) -> PathBuf {
        self.root.join("mods")
    }
    pub fn is_initialized(&self) -> bool {
        self.ini().is_file()
    }
}

/// Does a path contain non-ASCII characters? Used by diagnostics: the PZ Java runtime has a
/// long history of failures with non-ASCII (e.g. Cyrillic) user profile paths.
pub fn has_non_ascii(p: &Path) -> bool {
    !p.to_string_lossy().is_ascii()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(ServerName::new("servertest1").is_ok());
        assert!(ServerName::new("my-server_2").is_ok());
        assert!(ServerName::new("").is_err());
        assert!(ServerName::new("с пробелом").is_err());
        assert!(ServerName::new("../x").is_err());
    }

    #[test]
    fn layout() {
        let d = DataLayout::new("/data", ServerName::new("s1").unwrap());
        assert!(d.ini().ends_with("Server/s1.ini"));
        assert!(d.sandbox_vars().ends_with("Server/s1_SandboxVars.lua"));
        assert!(d.save_dir().ends_with("Saves/Multiplayer/s1"));
        assert!(d.user_db().ends_with("db/s1.db"));
        let i = InstallLayout::new("/pz");
        assert!(i
            .workshop_content()
            .ends_with("steamapps/workshop/content/108600"));
        assert!(has_non_ascii(Path::new("C:/Users/Марк/Zomboid")));
        assert!(!has_non_ascii(Path::new("C:/Users/Player/Zomboid")));
    }
}
