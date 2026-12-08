//! Declarative game package, schema 1. A package is data: what to download,
//! which executable to start with which arguments, how to stop it, how to
//! tell it is ready and which config keys the UI may edit. UGSM never runs
//! code from a package except the game server it describes, and only from
//! inside the server's own folder.
//!
//! Full field reference: `docs/architecture/11-game-catalog.md`.

use super::{is_hex_color, is_https, is_sha256, is_valid_id, parse_version};
use crate::adapter::ResourceProfile;
use crate::adapter::config::{ConfigLevel, FieldKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

pub const PACKAGE_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Os {
    Windows,
    Linux,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(windows) { Os::Windows } else { Os::Linux }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GamePackage {
    pub schema: u32,
    pub id: String,
    /// Version of the package itself (not of the game).
    pub version: String,
    /// Game server version the package installs, shown to the user.
    #[serde(default)]
    pub game_version: Option<String>,
    pub accent: String,
    pub requirements: ResourceProfile,
    /// Ids of honest limitations; text in `strings` under `limitations.<id>`.
    #[serde(default)]
    pub limitations: Vec<String>,
    /// UI text per language (`ru`, `en`), flat keys relative to
    /// `games.<id>.`: `title`, `limitations.<id>`, `fields.<id>`,
    /// `fields.<id>_hint`, `commands.<n>`, `agreements.<n>`.
    pub strings: BTreeMap<String, BTreeMap<String, String>>,
    pub platforms: BTreeMap<Os, Platform>,
    pub stop: StopSpec,
    pub readiness: ReadySpec,
    #[serde(default)]
    pub config: ConfigSpec,
    #[serde(default)]
    pub console: ConsoleSpec,
    /// Licences the user must accept in the wizard before install.
    #[serde(default)]
    pub agreements: Vec<AgreementSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Platform {
    pub install: Vec<InstallSpec>,
    /// Server executable, relative to the server folder.
    pub executable: String,
    /// Arguments. `{instance}` is the server folder; `{field:<id>}` is the
    /// current value of a config field. No shell is involved.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Windows components the server needs and that UGSM does not install
    /// (`xna40`). Checked before start, with a clear message if missing.
    #[serde(default)]
    pub requires: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub enum InstallSpec {
    /// Download into the server folder, verified by SHA-256 (required).
    Download {
        url: String,
        sha256: String,
        size: u64,
        /// File name inside the server folder.
        file: String,
    },
    /// Unpack a downloaded archive into the server folder. With `subdir`,
    /// only that folder of the archive is taken and its contents land at
    /// the server root. The archive is deleted afterwards.
    Extract {
        archive: String,
        #[serde(default)]
        subdir: Option<String>,
    },
    /// Official SteamCMD, anonymous login only.
    #[serde(rename = "steamcmd")]
    SteamCmd {
        app_id: u32,
        #[serde(default)]
        branch: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StopSpec {
    StdinCommand { command: String, timeout_secs: u64 },
    CtrlC { timeout_secs: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReadySpec {
    OutputContains { text: String },
    ProcessStarted,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigSpec {
    #[serde(default)]
    pub files: Vec<ConfigFileSpec>,
    #[serde(default)]
    pub fields: Vec<FieldSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFileSpec {
    /// Relative to the server folder.
    pub path: String,
    pub format: KvFormat,
    /// Initial contents written at install (only if the file does not exist).
    #[serde(default)]
    pub template: Option<String>,
}

/// Formats the generic editor understands. Lines that are not touched stay
/// byte-for-byte the same, comments included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KvFormat {
    /// `key=value`, no escaping (Terraria `serverconfig.txt`, many games).
    KeyValue,
    /// `[Section]` + `key=value`.
    Ini,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldSpec {
    pub id: String,
    pub kind: FieldKind,
    pub level: ConfigLevel,
    /// Path of one of `config.files`.
    pub file: String,
    pub key: String,
    /// Required for `ini` files.
    #[serde(default)]
    pub section: Option<String>,
    pub default: Value,
    #[serde(default = "yes")]
    pub needs_restart: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsoleSpec {
    /// The server reads commands from stdin.
    #[serde(default)]
    pub stdin: bool,
    /// Quick commands; label in `strings` under `commands.<index>`.
    #[serde(default)]
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgreementSpec {
    pub url: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("game package is invalid: {0}")]
pub struct PackageError(pub String);

/// Relative path that stays inside the server folder.
pub fn is_safe_relative(p: &str) -> bool {
    let path = Path::new(p);
    !p.is_empty()
        && !p.contains('\\')
        && !p.contains(':')
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

impl GamePackage {
    pub fn parse(bytes: &[u8]) -> Result<Self, PackageError> {
        let p: GamePackage = serde_json::from_slice(bytes).map_err(|e| PackageError(e.to_string()))?;
        p.validate()?;
        Ok(p)
    }

    pub fn validate(&self) -> Result<(), PackageError> {
        let err = |m: String| Err(PackageError(m));
        if self.schema != PACKAGE_SCHEMA {
            return err(format!("schema {} is not supported", self.schema));
        }
        if !is_valid_id(&self.id) {
            return err("id must be kebab-case".into());
        }
        if parse_version(&self.version).is_none() {
            return err("version must look like 1.2.3".into());
        }
        if !is_hex_color(&self.accent) {
            return err("accent must be #rrggbb".into());
        }
        if !self.strings.get("en").is_some_and(|s| s.contains_key("title")) {
            return err("strings.en.title is required".into());
        }
        if self.platforms.is_empty() {
            return err("no platforms".into());
        }
        let field_ids: BTreeSet<&str> = self.config.fields.iter().map(|f| f.id.as_str()).collect();
        if field_ids.len() != self.config.fields.len() {
            return err("duplicate config field id".into());
        }
        for (os, p) in &self.platforms {
            if !is_safe_relative(&p.executable) {
                return err(format!("{os:?}: executable must be a relative path inside the server folder"));
            }
            if p.install.is_empty() {
                return err(format!("{os:?}: no install steps"));
            }
            let mut downloaded = BTreeSet::new();
            for step in &p.install {
                match step {
                    InstallSpec::Download { url, sha256, file, .. } => {
                        if !is_https(url) {
                            return err(format!("download {url}: must be https"));
                        }
                        if !is_sha256(sha256) {
                            return err(format!("download {url}: sha256 is required"));
                        }
                        if !is_safe_relative(file) {
                            return err(format!("download {url}: unsafe file name"));
                        }
                        downloaded.insert(file.as_str());
                    }
                    InstallSpec::Extract { archive, subdir } => {
                        if !downloaded.contains(archive.as_str()) {
                            return err(format!("extract {archive}: not downloaded by an earlier step"));
                        }
                        if subdir.as_deref().is_some_and(|s| !is_safe_relative(s)) {
                            return err(format!("extract {archive}: unsafe subdir"));
                        }
                    }
                    InstallSpec::SteamCmd { app_id, .. } => {
                        if *app_id == 0 {
                            return err("steamcmd: app_id is required".into());
                        }
                    }
                }
            }
            for a in &p.args {
                for name in placeholders(a) {
                    if name != "instance" && !name.strip_prefix("field:").is_some_and(|f| field_ids.contains(f)) {
                        return err(format!("argument {a}: unknown placeholder {{{name}}}"));
                    }
                }
            }
        }
        let files: BTreeSet<&str> = self.config.files.iter().map(|f| f.path.as_str()).collect();
        for f in &self.config.files {
            if !is_safe_relative(&f.path) {
                return err(format!("config file {}: unsafe path", f.path));
            }
        }
        for f in &self.config.fields {
            if !files.contains(f.file.as_str()) {
                return err(format!("field {}: file {} is not in config.files", f.id, f.file));
            }
            let format = self.config.files.iter().find(|x| x.path == f.file).map(|x| x.format);
            if format == Some(KvFormat::Ini) && f.section.is_none() {
                return err(format!("field {}: ini fields need a section", f.id));
            }
        }
        match &self.stop {
            StopSpec::StdinCommand { command, .. } if command.trim().is_empty() || !self.console.stdin => {
                return err("stop: stdin command needs console.stdin and a command".into());
            }
            _ => {}
        }
        for a in &self.agreements {
            if !is_https(&a.url) {
                return err("agreement url must be https".into());
            }
        }
        Ok(())
    }

    pub fn platform(&self, os: Os) -> Option<&Platform> {
        self.platforms.get(&os)
    }
}

/// Names inside `{...}` in an argument template.
pub fn placeholders(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find('{') {
        let Some(len) = rest[start..].find('}') else { break };
        out.push(&rest[start + 1..start + len]);
        rest = &rest[start + len + 1..];
    }
    out
}
