use std::io;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the monitoring module is not installed")]
    NotInstalled,
    /// The module speaks another major protocol version.
    #[error("the monitoring module speaks protocol {0}; update the module")]
    Incompatible(String),
    #[error("could not start the monitoring module: {0}")]
    StartFailed(String),
    #[error("no monitoring module release found")]
    NoRelease,
    #[error("checksum mismatch: {0}")]
    Checksum(String),
    #[error("signature check failed: {0}")]
    Signature(String),
    #[error("{0}")]
    Busy(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("the release package is invalid: {0}")]
    BadPackage(String),
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Io(#[from] io::Error),
    /// The module answered with a JSON-RPC error.
    #[error("module error {code}: {message}")]
    Rpc { code: i32, message: String },
    /// The module sent something we could not understand.
    #[error("invalid message from the module: {0}")]
    Protocol(String),
    #[error("no answer from the module within {0} s")]
    Timeout(u64),
    #[error("connection to the monitoring module lost: {0}")]
    Disconnected(String),
}

impl Error {
    /// Stable code for the UI (`errors.<code>`).
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotInstalled => "monitor_not_installed",
            Error::Incompatible(_) => "monitor_incompatible",
            Error::StartFailed(_) => "monitor_start_failed",
            Error::NoRelease => "monitor_no_release",
            Error::Checksum(_) => "monitor_checksum",
            Error::Signature(_) => "monitor_signature",
            Error::Busy(_) => "monitor_busy",
            Error::Network(_) => "network",
            Error::BadPackage(_) | Error::Cancelled | Error::Io(_) => "io",
            Error::Rpc { .. } | Error::Protocol(_) | Error::Timeout(_) | Error::Disconnected(_) => "monitor_rpc",
        }
    }
}
