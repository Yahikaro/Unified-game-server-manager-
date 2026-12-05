//! Protocol between the app and `ugsm-host` (one host process per running
//! server). See `docs/architecture/05-process-management.md`.
//!
//! Transport: a local socket (named pipe on Windows, Unix socket elsewhere),
//! one JSON object per line in each direction.

use crate::adapter::lifecycle::{LaunchSpec, Readiness, ServerStatus, StopStrategy};
use crate::instance::ProcessPriority;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Bumped on any incompatible change. The app refuses hosts with another major.
pub const HOST_PROTOCOL_VERSION: u32 = 1;

/// Everything the host needs, written to a JSON file and passed via `--spec`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostSpec {
    pub server_id: String,
    pub launch: LaunchSpec,
    pub stop: StopStrategy,
    pub readiness: Readiness,
    pub priority: ProcessPriority,
    pub affinity: Option<Vec<u16>>,
    /// Directory for `console.log` / `console.1.log`.
    pub console_log_dir: PathBuf,
    /// Lines kept in memory for clients that connect later.
    pub backlog_lines: usize,
}

/// Name of the local socket for a server. Server ids are ULIDs, so they are
/// safe in pipe names and file names.
pub fn socket_name(server_id: &str) -> String {
    format!("ugsm-host-{server_id}")
}

#[cfg(windows)]
pub fn socket_path(server_id: &str) -> String {
    format!(r"\\.\pipe\{}", socket_name(server_id))
}

#[cfg(not(windows))]
pub fn socket_path(server_id: &str) -> String {
    std::env::temp_dir()
        .join(format!("{}.sock", socket_name(server_id)))
        .to_string_lossy()
        .into_owned()
}

/// Client → host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// First message. The host answers with `Hello` and replays the backlog.
    Hello { protocol: u32 },
    /// Send a line to the server's stdin.
    Stdin { line: String },
    /// Graceful stop using the adapter's strategy.
    Stop,
    /// Kill the server's whole process tree.
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Host → client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum Event {
    Hello {
        protocol: u32,
        server_id: String,
        pid: u32,
        status: ServerStatus,
    },
    Output {
        stream: Stream,
        line: String,
    },
    Status {
        status: ServerStatus,
    },
    /// Graceful stop did not finish in time; the user decides whether to kill.
    StopTimeout {
        waited_secs: u64,
    },
    Exited {
        code: Option<i32>,
        expected: bool,
    },
    Error {
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_stable() {
        assert_eq!(
            serde_json::to_string(&Request::Stdin { line: "say hi".into() }).unwrap(),
            r#"{"op":"stdin","line":"say hi"}"#
        );
        let ev = Event::Output {
            stream: Stream::Stdout,
            line: "x".into(),
        };
        assert_eq!(
            serde_json::to_string(&ev).unwrap(),
            r#"{"ev":"output","stream":"stdout","line":"x"}"#
        );
        let back: Event = serde_json::from_str(r#"{"ev":"status","status":"running"}"#).unwrap();
        assert_eq!(
            back,
            Event::Status {
                status: ServerStatus::Running
            }
        );
    }
}
