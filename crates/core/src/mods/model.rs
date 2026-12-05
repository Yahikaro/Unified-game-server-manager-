//! Game-independent model of server mods. See `docs/architecture/09-modding.md`.
//!
//! This is the shared contract between the core (history, collections,
//! transactions, UI) and game adapters (Minecraft/Modrinth, Zomboid/Workshop…).
//! Adapters convert their own metadata into these types.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Where a mod comes from: `modrinth`, `hangar`, `steam-workshop`,
/// `thunderstore`, `local`. Kebab-case, stable (stored in collections/history).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModSourceId(pub String);

impl ModSourceId {
    pub const LOCAL: &'static str = "local";
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Identifies a mod in its source, optionally pinned to a version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ModRef {
    pub source: ModSourceId,
    /// Project id in the source (Modrinth project id, Workshop item id, file name for `local`).
    pub project: String,
    /// Source-specific version id. `None` = "latest compatible".
    #[serde(default)]
    pub version: Option<String>,
}

impl ModRef {
    /// Key that ignores the version: one project can be installed only once per server.
    pub fn key(&self) -> ModKey {
        ModKey {
            source: self.source.clone(),
            project: self.project.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ModKey {
    pub source: ModSourceId,
    pub project: String,
}

/// Who needs the mod.
///
/// `Unknown` is the honest default: a mod is never assumed to be server-side
/// just because it is listed in a public repository (ТЗ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Only the server needs it; players join with a vanilla client.
    Server,
    /// Only players need it; useless (or harmful) on a dedicated server.
    Client,
    /// Server and every player need it.
    Both,
    #[default]
    Unknown,
}

/// How a mod reaches players when they need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ClientDelivery {
    /// The game hands it out on join (PZ Workshop mods).
    Automatic,
    /// Players must install it themselves (most Minecraft/Valheim mods).
    Manual,
    /// Not needed by clients.
    NotNeeded,
    #[default]
    Unknown,
}

/// What the source says about one environment (Modrinth `client_side`/`server_side`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvSupport {
    Required,
    Optional,
    Unsupported,
    Unknown,
}

/// Evidence an adapter has about the side of a mod. Classification uses only
/// explicit evidence; missing evidence yields [`Side::Unknown`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SideEvidence {
    /// Declared by the source for the client environment.
    pub client: Option<EnvSupport>,
    /// Declared by the source for the server environment.
    pub server: Option<EnvSupport>,
    /// The kind of project itself implies server-only (e.g. a Paper/Hangar plugin).
    pub server_only_platform: bool,
    /// The game requires every enabled mod on clients too (Project Zomboid MP).
    pub game_requires_client_copy: bool,
    /// The user set the side by hand; wins over everything else.
    pub user_override: Option<Side>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DependencyKind {
    Required,
    Optional,
    Incompatible,
    /// Shipped inside the dependent mod; nothing to install.
    Embedded,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Dependency {
    /// The project depended on. `version` = exact version required, if the source says so.
    pub target: ModRef,
    pub kind: DependencyKind,
}

/// A file a mod put into the server directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InstalledFile {
    /// Relative to the server root, `/`-separated.
    pub path: String,
    /// Lower-case hex SHA-256 at install time; detects manual edits.
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// Installed through UGSM (we know its files and hashes).
    Ugsm,
    /// Found on disk; installed by hand or by the game itself.
    #[default]
    FoundOnDisk,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledMod {
    pub r#ref: ModRef,
    pub display_name: String,
    /// Human version label (`0.5.8`, `1.2.0+mc1.21`), not the source version id.
    #[serde(default)]
    pub version_label: Option<String>,
    #[serde(default)]
    pub files: Vec<InstalledFile>,
    pub side: Side,
    pub client_delivery: ClientDelivery,
    pub enabled: bool,
    #[serde(default)]
    pub deps: Vec<Dependency>,
    pub origin: Origin,
    /// Load-order hints by project id of the same source (PZ `loadModAfter`/`loadModBefore`).
    #[serde(default)]
    pub load_after: Vec<String>,
    #[serde(default)]
    pub load_before: Vec<String>,
}

/// A downloadable version of a mod, as returned by a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModVersion {
    pub r#ref: ModRef,
    pub version_label: String,
    /// RFC 3339; used to order versions when labels do not parse.
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub deps: Vec<Dependency>,
    #[serde(default)]
    pub files: Vec<RemoteFile>,
    pub stability: Stability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Stability {
    #[default]
    Release,
    Beta,
    Alpha,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFile {
    pub url: String,
    pub file_name: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    /// Relative destination directory in the server (`mods`, `plugins`, `BepInEx/plugins`).
    pub dest_dir: String,
}

/// Target the mods must fit: game version and loader of the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ModTarget {
    pub game_id: String,
    pub game_version: Option<String>,
    pub loader: Option<String>,
}

/// One requested change to a server's mods.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ModChange {
    Install {
        r#ref: ModRef,
    },
    /// `to = None` = latest compatible.
    Update {
        key: ModKey,
        to: Option<String>,
    },
    Remove {
        key: ModKey,
    },
    SetEnabled {
        key: ModKey,
        enabled: bool,
    },
}

/// One file-system operation of an apply plan. Paths are relative to the server root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FileOp {
    /// Copy a file already downloaded (to the cache) into the server, verifying its hash.
    Put { from: PathBuf, to: String, sha256: String },
    /// Delete a file of the server.
    Remove { path: String },
    /// Rename inside the server (enable/disable by renaming `x.jar` <-> `x.jar.disabled`).
    Rename { from: String, to: String },
    /// Replace a text file the adapter owns (e.g. PZ `servertest.ini` `Mods=` line).
    WriteText { path: String, contents: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WarningLevel {
    Info,
    Warning,
    Error,
}

/// A message for the user about a plan. `code` is a localization key suffix
/// (`mods.issue.<code>`), `params` fill its placeholders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModIssue {
    pub level: WarningLevel,
    pub code: String,
    #[serde(default)]
    pub params: std::collections::BTreeMap<String, String>,
}

impl ModIssue {
    pub fn new(level: WarningLevel, code: &str) -> Self {
        Self {
            level,
            code: code.into(),
            params: Default::default(),
        }
    }
    pub fn with(mut self, k: &str, v: impl Into<String>) -> Self {
        self.params.insert(k.into(), v.into());
        self
    }
}

/// What applying a set of changes will do. Built by the adapter, shown to the
/// user, then executed by the generic transaction (`mods::transaction`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ApplyPlan {
    pub ops: Vec<FileOp>,
    /// Mods after the plan is applied (to record history and installed state).
    pub result: Vec<InstalledMod>,
    pub issues: Vec<ModIssue>,
}

impl ApplyPlan {
    /// A plan with an `Error` issue must not be applied.
    pub fn is_blocked(&self) -> bool {
        self.issues.iter().any(|i| i.level == WarningLevel::Error)
    }
}

/// A search request against a mod source (`ModPlatform::search`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ModSearch {
    pub query: String,
    #[serde(default)]
    pub offset: u32,
    /// Page size; adapters clamp it to what the source allows.
    #[serde(default)]
    pub limit: u32,
}

/// One project found by a search. Search results are already filtered to the
/// server's game version and loader by the adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModSearchHit {
    /// Source and project id; `version` is always `None` (latest compatible).
    pub r#ref: ModRef,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub downloads: Option<u64>,
    #[serde(default)]
    pub icon_url: Option<String>,
    /// Classified from the source's own data, never assumed.
    pub side: Side,
    /// Set by the core: the project is already on the server.
    #[serde(default)]
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ModSearchPage {
    pub hits: Vec<ModSearchHit>,
    /// Total matches the source reports (may exceed `hits`).
    pub total: u64,
    pub offset: u32,
}
