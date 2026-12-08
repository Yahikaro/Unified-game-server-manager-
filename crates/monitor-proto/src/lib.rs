//! Monitoring protocol v1: the only contract between `ugsm` and the optional
//! `ugsm-monitor` module. See `docs/architecture/08-monitoring-module.md` and
//! the generated JSON Schema in `docs/protocol/monitor-v1.schema.json`.
//!
//! Rules:
//! - JSON-RPC 2.0, one message per line (`\n`), UTF-8.
//! - The first request on a connection must be `hello`.
//! - The major version is part of the endpoint name. A minor bump may only add
//!   optional fields, methods or capabilities; old peers ignore unknown fields.
//! - Units: bytes, bytes per second, percent of the whole machine (0..=100),
//!   degrees Celsius, Unix time in milliseconds.

pub mod endpoint;
pub mod rpc;
pub mod types;

pub use rpc::*;
pub use types::*;

/// Major protocol version. Part of the endpoint name.
pub const PROTOCOL_MAJOR: u32 = 1;
/// Full protocol version announced in `hello`.
pub const PROTOCOL_VERSION: &str = "1.0";

/// Shortest allowed `subscribe` interval. Keeps the module cheap.
pub const MIN_INTERVAL_MS: u32 = 1000;

/// Endpoint name for a given user.
///
/// Windows: named pipe `\\.\pipe\ugsm-monitor-v1-<SID>`.
/// Other OSes (development and CI only): a Unix socket file name placed in
/// the runtime or temp directory by the caller.
pub fn endpoint_name(user_id: &str) -> String {
    if cfg!(windows) {
        format!(r"\\.\pipe\ugsm-monitor-v{PROTOCOL_MAJOR}-{user_id}")
    } else {
        format!("ugsm-monitor-v{PROTOCOL_MAJOR}-{user_id}.sock")
    }
}

/// True if a peer announcing `version` ("1.0", "1.3", …) speaks our major.
pub fn is_compatible(version: &str) -> bool {
    version
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok())
        .is_some_and(|m| m == PROTOCOL_MAJOR)
}

#[cfg(test)]
mod tests;
