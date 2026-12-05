//! Catalog and installed packages on disk, and their updates from GitHub.
//!
//! Trust chain:
//! - the catalog compiled into the app is trusted as part of the app;
//! - a downloaded catalog is used only with a valid minisign signature from
//!   [`CATALOG_PUBLIC_KEY`] and a `sequence` not lower than the one in use;
//! - a package is accepted only if its SHA-256 and size match the catalog
//!   entry that pointed to it, so it is as trusted as that catalog.
//!
//! Without network everything keeps working from the last good catalog and
//! the installed packages.

use super::package::{GamePackage, Os};
use super::{Catalog, CatalogGame, Support, version_cmp};
use crate::fsutil::write_atomic;
use crate::net::Fetcher;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where the signed catalog is published (rolling release `catalog`, see
/// `.github/workflows/catalog-publish.yml`).
pub const CATALOG_URL: &str = "https://github.com/Yahikaro/Unified-game-server-manager-/releases/download/catalog/catalog.json";

/// Minisign public key that signs published catalogs. `None` until the
/// project owner creates the key and adds `CATALOG_MINISIGN_KEY` to the
/// repository secrets: then online catalog updates switch on. Until then the
/// app uses the catalog compiled into it, and package downloads are still
/// verified by the SHA-256 values in that catalog.
pub const CATALOG_PUBLIC_KEY: Option<&str> = None;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Net(#[from] crate::net::NetError),
    #[error("online catalog updates are off: no signing key in this build")]
    SigningNotConfigured,
    #[error("catalog signature is invalid: {0}")]
    Signature(String),
    #[error("downloaded catalog is older ({got}) than the one in use ({have})")]
    Rollback { got: u64, have: u64 },
    #[error(transparent)]
    Catalog(#[from] super::CatalogError),
    #[error(transparent)]
    Package(#[from] super::package::PackageError),
    #[error("{what} does not match the catalog (expected {expected}, got {got})")]
    Mismatch {
        what: &'static str,
        expected: String,
        got: String,
    },
    #[error("{0} cannot be installed: {1}")]
    NotInstallable(String, &'static str),
    #[error("{0} still has servers; remove them first")]
    InUse(String),
    #[error("file error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            StoreError::Net(_) => "catalog.network",
            StoreError::SigningNotConfigured => "catalog.signing_off",
            StoreError::Signature(_) => "catalog.signature",
            StoreError::Rollback { .. } => "catalog.rollback",
            StoreError::Catalog(_) | StoreError::Package(_) => "catalog.invalid",
            StoreError::Mismatch { .. } => "catalog.checksum",
            StoreError::NotInstallable(_, _) => "catalog.not_installable",
            StoreError::InUse(_) => "catalog.in_use",
            StoreError::Io { .. } => "catalog.io",
        }
    }

    fn io(path: &Path, source: std::io::Error) -> Self {
        StoreError::Io {
            path: path.into(),
            source,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSource {
    Bundled,
    Downloaded,
}

/// Shown under the library header: where the catalog came from and when it
/// was last checked.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogStatus {
    pub source: CatalogSource,
    pub sequence: u64,
    /// RFC 3339, last successful check (even if nothing changed).
    pub checked_at: Option<String>,
    /// Error code of the last failed check, cleared by a successful one.
    pub last_error: Option<String>,
    /// Whether this build can update the catalog online at all.
    pub online_updates: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoreState {
    checked_at: Option<String>,
    last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPackage {
    pub version: String,
    pub sha256: String,
    pub installed_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RefreshOutcome {
    Updated,
    Unchanged,
}

pub struct CatalogStore {
    dir: PathBuf,
    public_key: Option<String>,
}

fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

fn sha256_hex(b: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(b))
}

pub fn verify_signature(public_key: &str, data: &[u8], signature: &str) -> Result<(), StoreError> {
    let pk = minisign_verify::PublicKey::from_base64(public_key).map_err(|e| StoreError::Signature(e.to_string()))?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|e| StoreError::Signature(e.to_string()))?;
    pk.verify(data, &sig, false).map_err(|e| StoreError::Signature(e.to_string()))
}

impl CatalogStore {
    /// `dir` is `<config_dir>/catalog`.
    pub fn new(dir: impl Into<PathBuf>, public_key: Option<&str>) -> Self {
        Self {
            dir: dir.into(),
            public_key: public_key.map(str::to_string),
        }
    }

    pub fn for_paths(paths: &crate::paths::AppPaths) -> Self {
        Self::new(paths.config_dir.join("catalog"), CATALOG_PUBLIC_KEY)
    }

    fn catalog_file(&self) -> PathBuf {
        self.dir.join("catalog.json")
    }
    fn state_file(&self) -> PathBuf {
        self.dir.join("state.json")
    }
    fn installed_file(&self) -> PathBuf {
        self.dir.join("installed.json")
    }
    fn package_file(&self, id: &str) -> PathBuf {
        self.dir.join("packages").join(format!("{id}.json"))
    }

    fn read_json<T: for<'de> Deserialize<'de> + Default>(&self, path: &Path) -> T {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write_json<T: Serialize>(&self, path: &Path, v: &T) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec_pretty(v).expect("serializable");
        write_atomic(path, &bytes).map_err(|e| StoreError::Io {
            path: path.into(),
            source: std::io::Error::other(e.to_string()),
        })
    }

    /// The downloaded catalog, if it is still valid and not older than the
    /// bundled one (an app update may ship a newer catalog).
    fn cached(&self) -> Option<Catalog> {
        let bytes = std::fs::read(self.catalog_file()).ok()?;
        let c = Catalog::parse(&bytes).ok()?;
        (c.sequence > Catalog::bundled().sequence).then_some(c)
    }

    pub fn current(&self) -> (Catalog, CatalogSource) {
        match self.cached() {
            Some(c) => (c, CatalogSource::Downloaded),
            None => (Catalog::bundled(), CatalogSource::Bundled),
        }
    }

    pub fn status(&self) -> CatalogStatus {
        let (c, source) = self.current();
        let st: StoreState = self.read_json(&self.state_file());
        CatalogStatus {
            source,
            sequence: c.sequence,
            checked_at: st.checked_at,
            last_error: st.last_error,
            online_updates: self.public_key.is_some(),
        }
    }

    fn record_check(&self, result: &Result<RefreshOutcome, StoreError>) {
        let mut st: StoreState = self.read_json(&self.state_file());
        match result {
            Ok(_) => {
                st.checked_at = Some(now());
                st.last_error = None;
            }
            Err(e) => st.last_error = Some(e.code().to_string()),
        }
        let _ = self.write_json(&self.state_file(), &st);
    }

    /// Download the published catalog, verify it and keep it if it is newer.
    pub async fn refresh(&self, fetcher: &dyn Fetcher, url: &str) -> Result<RefreshOutcome, StoreError> {
        let r = self.refresh_inner(fetcher, url).await;
        self.record_check(&r);
        r
    }

    async fn refresh_inner(&self, fetcher: &dyn Fetcher, url: &str) -> Result<RefreshOutcome, StoreError> {
        let key = self.public_key.as_deref().ok_or(StoreError::SigningNotConfigured)?;
        let data = fetcher.get_bytes(url).await?;
        let sig_url = format!("{url}.minisig");
        let sig = fetcher.get_bytes(&sig_url).await?;
        verify_signature(key, &data, &String::from_utf8_lossy(&sig))?;
        let fresh = Catalog::parse(&data)?;
        let (have, _) = self.current();
        if fresh.sequence < have.sequence {
            return Err(StoreError::Rollback {
                got: fresh.sequence,
                have: have.sequence,
            });
        }
        if fresh.sequence == have.sequence {
            return Ok(RefreshOutcome::Unchanged);
        }
        let path = self.catalog_file();
        write_atomic(&path, &data).map_err(|e| StoreError::io(&path, std::io::Error::other(e.to_string())))?;
        Ok(RefreshOutcome::Updated)
    }

    pub fn installed(&self) -> BTreeMap<String, InstalledPackage> {
        self.read_json(&self.installed_file())
    }

    /// Packages to register at startup. A file that is missing or altered
    /// since install is skipped (and logged), never half-loaded.
    pub fn load_installed(&self) -> Vec<GamePackage> {
        let mut out = Vec::new();
        for (id, rec) in self.installed() {
            let path = self.package_file(&id);
            let loaded = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| {
                if sha256_hex(&b) == rec.sha256 {
                    GamePackage::parse(&b).map_err(|e| e.to_string())
                } else {
                    Err("file changed since install".into())
                }
            });
            match loaded {
                Ok(p) if p.id == id => out.push(p),
                Ok(_) => tracing::warn!(topic = "catalog", msg_key = "catalog.package_skipped", id = %id, "package id mismatch"),
                Err(e) => {
                    tracing::warn!(topic = "catalog", msg_key = "catalog.package_skipped", id = %id, error = %e, "installed package skipped")
                }
            }
        }
        out
    }

    /// Download, verify and save the package the catalog lists for `game`.
    pub async fn install(&self, fetcher: &dyn Fetcher, game: &CatalogGame, os: Os) -> Result<GamePackage, StoreError> {
        let Support::Package(r) = &game.support else {
            return Err(StoreError::NotInstallable(game.id.clone(), "no package"));
        };
        if !r.platforms.contains(&os) {
            return Err(StoreError::NotInstallable(game.id.clone(), "not for this operating system"));
        }
        if version_cmp(&r.min_app_version, super::app_version()).is_gt() {
            return Err(StoreError::NotInstallable(game.id.clone(), "needs a newer UGSM"));
        }
        let bytes = fetcher.get_bytes(&r.url).await?;
        let got = sha256_hex(&bytes);
        if got != r.sha256 {
            return Err(StoreError::Mismatch {
                what: "package SHA-256",
                expected: r.sha256.clone(),
                got,
            });
        }
        if bytes.len() as u64 != r.size {
            return Err(StoreError::Mismatch {
                what: "package size",
                expected: r.size.to_string(),
                got: bytes.len().to_string(),
            });
        }
        let pkg = GamePackage::parse(&bytes)?;
        if pkg.id != game.id || pkg.version != r.version {
            return Err(StoreError::Mismatch {
                what: "package id or version",
                expected: format!("{} {}", game.id, r.version),
                got: format!("{} {}", pkg.id, pkg.version),
            });
        }
        let path = self.package_file(&pkg.id);
        write_atomic(&path, &bytes).map_err(|e| StoreError::io(&path, std::io::Error::other(e.to_string())))?;
        let mut installed = self.installed();
        installed.insert(
            pkg.id.clone(),
            InstalledPackage {
                version: pkg.version.clone(),
                sha256: got,
                installed_at: now(),
            },
        );
        self.write_json(&self.installed_file(), &installed)?;
        Ok(pkg)
    }

    /// Forget an installed package. Callers check that no servers use it.
    pub fn remove(&self, id: &str) -> Result<(), StoreError> {
        let mut installed = self.installed();
        if installed.remove(id).is_none() {
            return Ok(());
        }
        self.write_json(&self.installed_file(), &installed)?;
        let path = self.package_file(id);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StoreError::io(&path, e)),
        }
    }

    /// Catalog entries for installed packages, from the package itself, so
    /// a game stays in the library even if a newer catalog dropped it.
    pub fn installed_entries(&self, packages: &[GamePackage]) -> Vec<CatalogGame> {
        packages
            .iter()
            .map(|p| CatalogGame {
                id: p.id.clone(),
                title: super::LocalizedText {
                    en: p
                        .strings
                        .get("en")
                        .and_then(|s| s.get("title"))
                        .cloned()
                        .unwrap_or_else(|| p.id.clone()),
                    ru: p.strings.get("ru").and_then(|s| s.get("title")).cloned(),
                },
                accent: p.accent.clone(),
                glyph: String::new(),
                tags: vec![],
                support: Support::Planned,
            })
            .collect()
    }
}
