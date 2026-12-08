use std::path::PathBuf;

/// Errors carry a stable `code` so the UI can show a localized explanation
/// (`errors.<code>` in the locale files) instead of a raw technical message.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid JSON in {path}: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[cfg(feature = "storage")]
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("database schema version {found} is newer than this application supports ({supported})")]
    DbTooNew { found: i64, supported: i64 },
    #[error("invalid setting {field}: {reason}")]
    InvalidSetting { field: &'static str, reason: String },
    #[error("unknown game: {0}")]
    UnknownGame(String),
    #[error("could not determine the user's {0} directory")]
    NoUserDir(&'static str),
    /// The adapter does not implement this optional operation (key = feature).
    #[error("not supported: {0}")]
    Unsupported(&'static str),
    /// A mod operation failed; `code` is a key under `errors.mods.*`.
    #[error("mods: {code}: {message}")]
    Mods { code: &'static str, message: String },
    #[cfg(feature = "net")]
    #[error(transparent)]
    Install(#[from] crate::install::InstallError),
    #[cfg(feature = "net")]
    #[error(transparent)]
    Net(#[from] crate::net::NetError),
    #[cfg(feature = "net")]
    #[error(transparent)]
    Catalog(#[from] crate::catalog::store::StoreError),
    #[error("invalid input for {field}: {reason}")]
    InvalidInput { field: &'static str, reason: String },
    /// Error reported by a game adapter. `code` is a stable, game-scoped key
    /// (e.g. `project-zomboid.parse`) used for localization.
    #[error("{game}: {message}")]
    Adapter {
        game: &'static str,
        code: &'static str,
        message: String,
    },
    /// A failed operation with its own localized explanation
    /// (`errors.<code>`), e.g. `backup_no_space`, `restore_server_running`.
    #[error("{code}: {detail}")]
    Op { code: &'static str, detail: String },
}

impl Error {
    /// Stable machine-readable code used as a localization key suffix.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Io { .. } => "io",
            Error::Json { .. } => "json",
            #[cfg(feature = "storage")]
            Error::Db(_) => "db",
            Error::DbTooNew { .. } => "db_too_new",
            Error::InvalidSetting { .. } => "invalid_setting",
            Error::UnknownGame(_) => "unknown_game",
            Error::NoUserDir(_) => "no_user_dir",
            Error::Unsupported(_) => "unsupported",
            Error::Mods { code, .. } => code,
            #[cfg(feature = "net")]
            Error::Install(e) => e.code(),
            #[cfg(feature = "net")]
            Error::Net(_) => "install.network",
            #[cfg(feature = "net")]
            Error::Catalog(e) => e.code(),
            Error::InvalidInput { .. } => "invalid_input",
            Error::Adapter { code, .. } => code,
            Error::Op { code, .. } => code,
            Error::Adapter { code, .. } => code,
        }
    }

    pub fn op(code: &'static str, detail: impl Into<String>) -> Self {
        Error::Op {
            code,
            detail: detail.into(),
        }
    }

    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Error::Io {
            path: path.into(),
            source,
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
