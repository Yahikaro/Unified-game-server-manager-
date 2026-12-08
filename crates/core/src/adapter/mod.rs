//! Game adapter framework. See `docs/architecture/03-game-adapters.md`.
//!
//! An adapter describes one game and implements only the capabilities the game
//! really has. Optional capabilities are exposed as `Option<&dyn Trait>`; the
//! capability mask shown to the UI is derived from them, so the UI can never
//! advertise a feature the adapter does not implement.
//!
//! Capabilities that need more machinery (`RCON`, `PLAYERS`) get their
//! traits in later phases; until then adapters cannot claim them.

pub mod advisor;
pub mod config;
pub mod console;
pub mod install;
pub mod lifecycle;
pub mod maintenance;
pub mod mods;
pub mod registry;
#[cfg(any(test, feature = "test-game"))]
pub mod test_game;
#[cfg(any(test, feature = "test-game"))]
pub mod test_game_mods;
pub mod versions;

use serde::{Deserialize, Serialize};

pub use advisor::Advisor;
pub use config::ConfigSchema;
pub use console::{ConsoleInput, OutputParser, SaveControl};
pub use install::Installer;
pub use lifecycle::{Lifecycle, ServerStatus};
pub use maintenance::{BackupProvider, DiagnosticsProvider};
pub use mods::{ModContext, ModPlatform};
pub use registry::Registry;

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct Capabilities: u32 {
        const LIFECYCLE     = 1 << 0;
        const INSTALL       = 1 << 1;
        const CONFIG        = 1 << 2;
        const CONSOLE_INPUT = 1 << 3;
        const LOG_PARSING   = 1 << 4;
        const SAFE_SAVE     = 1 << 5;
        // Reserved for later phases (see module docs).
        const UPDATE        = 1 << 6;
        const VERSIONS      = 1 << 7;
        const RCON          = 1 << 8;
        const PLAYERS       = 1 << 9;
        const MODS          = 1 << 10;
        const MOD_LOADERS   = 1 << 11;
        const DIAGNOSTICS   = 1 << 12;
    }
}

impl Capabilities {
    /// Names as used by the UI and localization keys (`capability.<name>`).
    pub fn names(self) -> Vec<&'static str> {
        self.iter_names().map(|(n, _)| n).collect()
    }
}

/// sRGB color used to tint the UI around a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

/// A limitation of the game, explained to the user (localized by key).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limitation {
    pub key: String,
}

/// Resource requirements used by the auto-configuration advisor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceProfile {
    pub min_ram_mb: u32,
    pub recommended_ram_mb: u32,
    pub ram_per_player_mb: u32,
    pub min_disk_mb: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameDescriptor {
    /// Stable id, kebab-case: `minecraft-java`, `valheim`, `project-zomboid`.
    pub id: String,
    /// Localization key of the title (`games.<id>.title`).
    pub title_key: String,
    /// Asset name of the icon/artwork bundled with the UI.
    pub artwork: String,
    pub accent: Rgb,
    pub limitations: Vec<Limitation>,
    pub requirements: ResourceProfile,
    pub adapter_version: String,
}

pub trait GameAdapter: Send + Sync {
    fn descriptor(&self) -> &GameDescriptor;

    /// Every adapter must be able to run a server.
    fn lifecycle(&self) -> &dyn Lifecycle;

    fn installer(&self) -> Option<&dyn Installer> {
        None
    }
    fn config(&self) -> Option<&dyn ConfigSchema> {
        None
    }
    fn console(&self) -> Option<&dyn ConsoleInput> {
        None
    }
    fn output_parser(&self) -> Option<&dyn OutputParser> {
        None
    }
    fn save_control(&self) -> Option<&dyn SaveControl> {
        None
    }
    fn versions(&self) -> Option<&dyn versions::VersionCatalog> {
        None
    }
    fn advisor(&self) -> Option<&dyn Advisor> {
        None
    }
    /// What to back up. Without it the whole instance root is one target.
    fn backups(&self) -> Option<&dyn BackupProvider> {
        None
    }
    fn diagnostics(&self) -> Option<&dyn DiagnosticsProvider> {
        None
    }
    fn mods(&self) -> Option<&dyn ModPlatform> {
        None
    }
}

/// Derive the capability mask from what the adapter actually implements.
pub fn capabilities_of(adapter: &dyn GameAdapter) -> Capabilities {
    let mut c = Capabilities::LIFECYCLE;
    c.set(Capabilities::INSTALL, adapter.installer().is_some());
    c.set(Capabilities::CONFIG, adapter.config().is_some());
    c.set(Capabilities::CONSOLE_INPUT, adapter.console().is_some());
    c.set(Capabilities::LOG_PARSING, adapter.output_parser().is_some());
    c.set(Capabilities::SAFE_SAVE, adapter.save_control().is_some());
    c.set(Capabilities::DIAGNOSTICS, adapter.diagnostics().is_some());
    c.set(Capabilities::MODS, adapter.mods().is_some());
    c.set(Capabilities::VERSIONS, adapter.versions().is_some());
    c
}
