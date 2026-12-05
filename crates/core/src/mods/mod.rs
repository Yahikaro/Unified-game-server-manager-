//! Generic mod infrastructure (Phase 4). See `docs/architecture/09-modding.md`.
//!
//! * [`model`] — shared types (the adapter contract uses them too).
//! * [`side`] — honest server/client/both classification from explicit evidence.
//! * [`version`] — version comparison and update detection.
//! * [`resolve`] — dependency/conflict checks and load-order solving.
//! * [`collection`] — collections: create, export/import, clone, apply (diff).
//! * [`history`] — install history and stored collections (SQLite).
//! * [`transaction`] — backup before change, journaled apply, rollback on failure.
//! * [`modrinth`] — Modrinth API client: search, versions, verified downloads.
//! * [`service`] — operations on a configured server, used by the UI commands.

pub mod collection;
#[cfg(feature = "storage")]
pub mod history;
pub mod model;
#[cfg(feature = "net")]
pub mod modrinth;
pub mod resolve;
#[cfg(feature = "storage")]
pub mod service;
pub mod side;
pub mod transaction;
pub mod version;

pub use model::*;
