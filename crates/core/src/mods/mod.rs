//! Generic mod infrastructure (Phase 4). See `docs/architecture/09-modding.md`.
//!
//! * [`model`] — shared types (the adapter contract uses them too).
//! * [`side`] — honest server/client/both classification from explicit evidence.
//! * [`version`] — version comparison and update detection.
//! * [`resolve`] — dependency/conflict checks and load-order solving.
//! * [`collection`] — collections: create, export/import, clone, apply (diff).
//! * [`history`] — install history and stored collections (SQLite).
//! * [`transaction`] — backup before change, journaled apply, rollback on failure.

pub mod collection;
pub mod history;
pub mod model;
pub mod resolve;
pub mod side;
pub mod transaction;
pub mod version;

pub use model::*;
