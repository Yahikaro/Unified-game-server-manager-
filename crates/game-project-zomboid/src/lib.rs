//! Project Zomboid dedicated server adapter for Unified Game Server Manager.
//!
//! This crate holds only game knowledge as pure, testable logic: file layout,
//! config parsing/editing, Workshop mod resolution, launch command construction,
//! console output parsing, Source RCON, SteamCMD command building, backup planning
//! and diagnostics. It performs no UI work and never spawns the server itself:
//! process hosting belongs to the core (`ugsm-host`), which consumes the specs
//! produced here.
//!
//! [`core_adapter::ProjectZomboid`] implements `ugsm_core::adapter::GameAdapter` on top of
//! these modules. Capabilities the core has no traits for yet (RCON, players, mods,
//! diagnostics, versions) are exposed as plain modules until those traits land.
//! See `docs/adapters/project-zomboid.md` for the full specification and the list
//! of capabilities that are intentionally NOT implemented.

pub mod backup;
pub mod core_adapter;
mod core_maintenance;
mod core_mods;
pub mod descriptor;
pub mod diagnostics;
pub mod error;
pub mod ini;
pub mod launch;
pub mod mods;
pub mod output;
pub mod paths;
pub mod rcon;
pub mod recommend;
pub mod sandbox;
pub mod schema;
pub mod steamcmd;
pub mod vdf;
pub mod version;
pub mod workshop;

pub use core_adapter::ProjectZomboid;
pub use error::{Error, Result};

/// Steam app id of the Project Zomboid **dedicated server** (installed via SteamCMD, anonymous login).
pub const SERVER_APP_ID: u32 = 380_870;
/// Steam app id of the Project Zomboid **game** (Workshop items are published under this id).
pub const GAME_APP_ID: u32 = 108_600;
