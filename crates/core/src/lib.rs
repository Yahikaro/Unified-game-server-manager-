//! Core library of Unified Game Server Manager (UGSM).
//!
//! This crate has no dependency on the UI shell, so everything here can be
//! tested with `cargo test` on any OS. See `docs/architecture/02-overview.md`.

pub mod adapter;
#[cfg(feature = "net")]
pub mod adapters;
#[cfg(feature = "maintenance")]
pub mod backup;
#[cfg(feature = "maintenance")]
pub mod diagnostics;
pub mod error;
pub mod fsutil;
#[cfg(feature = "host-client")]
pub mod host_client;
pub mod host_protocol;
#[cfg(feature = "net")]
pub mod install;
pub mod instance;
pub mod logging;
#[cfg(feature = "net")]
pub mod net;
pub mod paths;
#[cfg(all(feature = "storage", feature = "net", feature = "host-client"))]
pub mod servers;
pub mod settings;
#[cfg(feature = "storage")]
pub mod storage;

pub use error::{Error, Result};
