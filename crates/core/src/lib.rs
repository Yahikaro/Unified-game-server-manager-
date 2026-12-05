//! Core library of Unified Game Server Manager (UGSM).
//!
//! This crate has no dependency on the UI shell, so everything here can be
//! tested with `cargo test` on any OS. See `docs/architecture/02-overview.md`.

pub mod adapter;
pub mod error;
pub mod fsutil;
#[cfg(feature = "host-client")]
pub mod host_client;
pub mod host_protocol;
pub mod instance;
pub mod logging;
pub mod paths;
pub mod settings;
#[cfg(feature = "storage")]
pub mod storage;

pub use error::{Error, Result};
