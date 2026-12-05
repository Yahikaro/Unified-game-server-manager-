//! Core library of Unified Game Server Manager (UGSM).
//!
//! This crate has no dependency on the UI shell, so everything here can be
//! tested with `cargo test` on any OS. See `docs/architecture/02-overview.md`.

pub mod adapter;
pub mod backup;
pub mod diagnostics;
pub mod error;
pub mod fsutil;
pub mod instance;
pub mod logging;
pub mod mods;
pub mod paths;
pub mod settings;
pub mod storage;

pub use error::{Error, Result};
