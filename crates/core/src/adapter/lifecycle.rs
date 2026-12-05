//! Server lifecycle: how to launch, stop and detect readiness, plus the status
//! state machine shared by all games. See `docs/architecture/05-process-management.md`.

use crate::instance::InstanceManifest;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// Everything the host process needs to start a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
    pub env: BTreeMap<String, String>,
}

/// How a server is asked to shut down cleanly. After the timeout the app does
/// NOT kill the server on its own; it offers "Force stop" to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StopStrategy {
    /// Write a command to stdin (Minecraft: `stop`, Project Zomboid: `quit`).
    StdinCommand { command: String, timeout: Duration },
    /// Send Ctrl+C to the server's console (Valheim and many Unity servers).
    CtrlC { timeout: Duration },
    /// Send a command over RCON.
    Rcon { command: String, timeout: Duration },
}

impl StopStrategy {
    pub fn timeout(&self) -> Duration {
        match self {
            StopStrategy::StdinCommand { timeout, .. } | StopStrategy::CtrlC { timeout } | StopStrategy::Rcon { timeout, .. } => {
                *timeout
            }
        }
    }
}

/// How to tell that a starting server is ready for players.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Readiness {
    /// A console line containing this text.
    OutputContains { text: String },
    /// The given port starts accepting connections.
    PortOpen { port: u16, udp: bool },
    /// No reliable signal: treat the server as running once the process is up.
    ProcessStarted,
}

pub trait Lifecycle: Send + Sync {
    fn launch_spec(&self, instance: &InstanceManifest, ctx: &LaunchContext) -> crate::Result<LaunchSpec>;
    fn stop_strategy(&self, instance: &InstanceManifest) -> StopStrategy;
    fn readiness(&self, instance: &InstanceManifest) -> Readiness;
}

/// Machine-wide facts an adapter may need to build a launch command.
#[derive(Debug, Clone)]
pub struct LaunchContext {
    /// Absolute root folder of this server instance.
    pub instance_root: PathBuf,
    /// Shared runtimes such as Java (`%LOCALAPPDATA%\UGSM\runtimes`).
    pub runtimes_dir: PathBuf,
}

/// Operational status of a server, shown everywhere in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerStatus {
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
}

/// Events that move a server between statuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleEvent {
    StartRequested,
    Ready,
    StopRequested,
    /// Process exited. `expected` is true when we asked it to stop.
    Exited {
        expected: bool,
    },
    /// Process killed by the user via "Force stop".
    Killed,
}

impl ServerStatus {
    /// Apply an event. Returns `None` for transitions that make no sense
    /// (e.g. "start" while already running), so callers can reject them.
    pub fn apply(self, event: LifecycleEvent) -> Option<ServerStatus> {
        use LifecycleEvent::*;
        use ServerStatus::*;
        match (self, event) {
            (Stopped | Crashed, StartRequested) => Some(Starting),
            (Starting, Ready) => Some(Running),
            (Starting | Running, StopRequested) => Some(Stopping),
            (Stopping, Exited { .. }) => Some(Stopped),
            (Starting | Running, Exited { expected: false }) => Some(Crashed),
            (Starting | Running, Exited { expected: true }) => Some(Stopped),
            (Starting | Running | Stopping, Killed) => Some(Stopped),
            _ => None,
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, ServerStatus::Starting | ServerStatus::Running | ServerStatus::Stopping)
    }
}

#[cfg(test)]
mod tests {
    use super::LifecycleEvent::*;
    use super::ServerStatus::*;

    #[test]
    fn happy_path() {
        let s = Stopped.apply(StartRequested).unwrap();
        let s = s.apply(Ready).unwrap();
        let s = s.apply(StopRequested).unwrap();
        assert_eq!(s.apply(Exited { expected: true }), Some(Stopped));
    }

    #[test]
    fn unexpected_exit_is_a_crash_and_can_restart() {
        assert_eq!(Running.apply(Exited { expected: false }), Some(Crashed));
        assert_eq!(Crashed.apply(StartRequested), Some(Starting));
    }

    #[test]
    fn exit_while_stopping_is_never_a_crash() {
        assert_eq!(Stopping.apply(Exited { expected: false }), Some(Stopped));
    }

    #[test]
    fn invalid_transitions_are_rejected() {
        assert_eq!(Running.apply(StartRequested), None);
        assert_eq!(Stopped.apply(StopRequested), None);
        assert_eq!(Stopped.apply(Killed), None);
        assert_eq!(Stopped.apply(Ready), None);
    }
}
