//! UGSM side of the optional monitoring module.
//!
//! - [`conn`]: blocking JSON-RPC client for protocol v1.
//! - [`store`]: the installed-module layout under `<modules_dir>/monitor`.
//! - [`launcher`]: start the installed module on demand and connect.
//! - [`releases`]: find the newest module release on GitHub.
//! - [`install`]: download, verify (SHA-256 + minisign), extract, activate.

pub mod conn;
mod error;
pub mod http;
pub mod install;
pub mod launcher;
pub mod releases;
pub mod store;
mod version;

pub use conn::{Client, Event};
pub use error::{Error, Result};
pub use store::{Installed, Store};
pub use version::Version;

/// Minisign public key that signs module releases.
pub const PUBLIC_KEY: &str = "RWRHTthtAXmrtllj0pmuB4vQnpEuIgnCR49Qr/pPFes6cfZgiqeCCjEM";

/// File name of the module executable, inside the release zip and installed.
pub const EXE_NAME: &str = "ugsm-monitor.exe";
