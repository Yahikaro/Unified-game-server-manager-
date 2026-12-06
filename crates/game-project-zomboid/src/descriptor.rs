//! Static description of the adapter: identity, capabilities and honest limitations.
//! The core maps this onto its `GameDescriptor`.

use serde::{Deserialize, Serialize};

pub const GAME_ID: &str = "project-zomboid";
pub const ADAPTER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Capability {
    Install,
    Update,
    Versions,
    Lifecycle,
    GracefulStop,
    ConsoleInput,
    Rcon,
    Config,
    Players,
    Mods,
    LoadOrder,
    SafeSave,
    Diagnostics,
    LogParsing,
}

pub const CAPABILITIES: &[Capability] = &[
    Capability::Install,
    Capability::Update,
    Capability::Versions,
    Capability::Lifecycle,
    Capability::GracefulStop,
    Capability::ConsoleInput,
    Capability::Rcon,
    Capability::Config,
    Capability::Players,
    Capability::Mods,
    Capability::LoadOrder,
    Capability::SafeSave,
    Capability::Diagnostics,
    Capability::LogParsing,
];

/// Limitations shown to the user (localization keys `pz.limit.<code>`).
pub const LIMITATIONS: &[&str] = &[
    // Workshop items are downloaded by the server itself on start; UGSM cannot pre-download them
    // without a Steam account, so mod changes take effect after a restart.
    "workshop_downloaded_on_start",
    // Every enabled mod is also required on clients; Java mods need a manual loader install on each client.
    "mods_required_on_clients",
    // No save-off command: live backups are verified for consistency, offline backups are always consistent.
    "no_save_freeze",
    // Mod version pinning is impossible: Steam Workshop always serves the latest version of an item.
    "no_mod_version_pinning",
    // Adding a map mod to an existing world is not supported by the game.
    "map_mods_new_world_only",
    // Mod search/browse requires the Steam Web API key; v1 adds items by id or URL.
    "no_workshop_search_without_key",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceProfile {
    pub min_ram_mb: u32,
    pub recommended_ram_mb: u32,
    pub install_size_mb: u32,
}

pub const RESOURCES: ResourceProfile = ResourceProfile {
    min_ram_mb: 3072,
    recommended_ram_mb: 8192,
    install_size_mb: 6000,
};
