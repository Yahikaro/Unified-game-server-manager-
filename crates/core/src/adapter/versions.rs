//! Version catalogs: which server versions (and flavours) can be installed.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variant {
    pub id: String,
    pub label_key: String,
    /// Localization key with a one-line explanation for the wizard.
    pub hint_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameVersion {
    pub id: String,
    /// False for snapshots, betas and pre-releases.
    pub stable: bool,
}

pub trait VersionCatalog: Send + Sync {
    /// Flavours of the server (empty if the game has just one).
    fn variants(&self) -> Vec<Variant>;

    /// Versions for a variant, newest first.
    #[cfg(feature = "net")]
    fn list<'a>(
        &'a self,
        variant: Option<&'a str>,
        fetcher: &'a dyn crate::net::Fetcher,
    ) -> crate::net::BoxFuture<'a, crate::Result<Vec<GameVersion>>>;
}
