//! Game catalog: every game the library shows, with an honest support state,
//! and installable game packages. See `docs/architecture/11-game-catalog.md`.
//!
//! - The catalog ([`Catalog`]) lists games. A copy is compiled into the app,
//!   so the library works offline from the first launch. Newer copies come
//!   from GitHub and are accepted only with a valid minisign signature.
//! - A game is supported in one of two ways: a compiled-in Rust adapter
//!   (`builtin`), or a declarative game package ([`package::GamePackage`]):
//!   a JSON file with install steps, launch command, stop method and config
//!   fields. Packages are data, never code, and are pinned by SHA-256 in the
//!   catalog that lists them.
//! - Everything else is `planned`: shown, but with no install button.

pub mod declarative;
pub mod kv;
pub mod package;
pub mod store;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CATALOG_SCHEMA: u32 = 1;

/// The catalog shipped inside this build.
pub const BUNDLED_CATALOG: &str = include_str!("../../../../catalog/catalog.json");

/// Text in every UI language. English is the fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalizedText {
    pub en: String,
    #[serde(default)]
    pub ru: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub schema: u32,
    /// Grows with every published catalog. An older catalog is never
    /// accepted over a newer one (protects against replaying old files).
    pub sequence: u64,
    pub games: Vec<CatalogGame>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogGame {
    pub id: String,
    pub title: LocalizedText,
    /// `#rrggbb`, the game's color on its tile.
    pub accent: String,
    /// Name of a stylized UGSM glyph (`ui/src/components/GameGlyph.svelte`).
    /// Unknown names fall back to a monogram. Never a game's real logo.
    pub glyph: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub support: Support,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Support {
    /// A Rust adapter compiled into the app. Whether this build has it is
    /// checked against the adapter registry, not trusted from the catalog.
    Builtin,
    /// A declarative package downloadable from GitHub.
    Package(PackageRef),
    /// Not supported yet.
    Planned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageRef {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Oldest app version that understands this package.
    pub min_app_version: String,
    /// Operating systems the package has launch instructions for.
    pub platforms: Vec<package::Os>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CatalogError {
    #[error("catalog JSON is invalid: {0}")]
    Parse(String),
    #[error("catalog schema {0} is not supported")]
    Schema(u32),
    #[error("catalog entry {id}: {reason}")]
    Entry { id: String, reason: String },
}

pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

pub fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Only HTTPS from known hosts may be used for packages and their downloads.
pub fn is_https(url: &str) -> bool {
    url.starts_with("https://") && !url.contains(char::is_whitespace)
}

impl Catalog {
    pub fn parse(bytes: &[u8]) -> Result<Self, CatalogError> {
        let c: Catalog = serde_json::from_slice(bytes).map_err(|e| CatalogError::Parse(e.to_string()))?;
        c.validate()?;
        Ok(c)
    }

    pub fn bundled() -> Self {
        Self::parse(BUNDLED_CATALOG.as_bytes()).expect("bundled catalog is valid (checked by tests)")
    }

    pub fn validate(&self) -> Result<(), CatalogError> {
        if self.schema != CATALOG_SCHEMA {
            return Err(CatalogError::Schema(self.schema));
        }
        let mut seen = std::collections::BTreeSet::new();
        for g in &self.games {
            let bad = |reason: &str| CatalogError::Entry {
                id: g.id.clone(),
                reason: reason.into(),
            };
            if !is_valid_id(&g.id) {
                return Err(bad("id must be kebab-case"));
            }
            if !seen.insert(g.id.as_str()) {
                return Err(bad("duplicate id"));
            }
            if g.title.en.trim().is_empty() {
                return Err(bad("empty title"));
            }
            if !is_hex_color(&g.accent) {
                return Err(bad("accent must be #rrggbb"));
            }
            if let Support::Package(p) = &g.support {
                if !is_https(&p.url) {
                    return Err(bad("package url must be https"));
                }
                if !is_sha256(&p.sha256) {
                    return Err(bad("package sha256 must be 64 lowercase hex digits"));
                }
                if parse_version(&p.version).is_none() || parse_version(&p.min_app_version).is_none() {
                    return Err(bad("versions must look like 1.2.3"));
                }
                if p.platforms.is_empty() {
                    return Err(bad("package lists no platforms"));
                }
            }
        }
        Ok(())
    }

    pub fn game(&self, id: &str) -> Option<&CatalogGame> {
        self.games.iter().find(|g| g.id == id)
    }
}

/// `1.2.3` → `[1, 2, 3]`. Pre-release suffixes are not used in packages.
pub fn parse_version(v: &str) -> Option<Vec<u64>> {
    let parts: Option<Vec<u64>> = v.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty() && p.len() <= 4)
}

pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (parse_version(a).unwrap_or_default(), parse_version(b).unwrap_or_default());
    let n = a.len().max(b.len());
    let pad = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
    (0..n)
        .map(|i| pad(&a, i).cmp(&pad(&b, i)))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// What the library tile shows and which button it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TileState {
    /// Compiled-in adapter: create servers right away.
    Ready,
    /// Package installed and up to date.
    Installed,
    /// Package installed, the catalog has a newer one.
    UpdateAvailable,
    /// Package available: "Install" button.
    Available,
    /// Package exists, but not for this operating system.
    UnsupportedPlatform,
    /// Package needs a newer UGSM.
    NeedsAppUpdate,
    /// Listed, not supported yet.
    Planned,
}

#[derive(Debug, Clone, Serialize)]
pub struct LibraryTile {
    pub id: String,
    pub title: LocalizedText,
    pub accent: String,
    pub glyph: String,
    pub tags: Vec<String>,
    pub state: TileState,
    /// Version of the installed package, if any.
    pub installed_version: Option<String>,
    /// Version the catalog offers, if it lists a package.
    pub available_version: Option<String>,
    pub download_size: Option<u64>,
}

/// Facts about this machine and build that decide a tile's state.
pub struct TileContext<'a> {
    /// Ids of adapters compiled into this build.
    pub builtin: &'a [String],
    /// Installed packages: id → version.
    pub installed: &'a BTreeMap<String, String>,
    pub os: package::Os,
    pub app_version: &'a str,
}

/// Build the tiles: catalog order first, then installed or compiled-in games
/// the catalog does not know (e.g. a dev adapter or a package from an older
/// catalog), so nothing installed ever disappears from the library.
pub fn tiles(catalog: &Catalog, extra: &[CatalogGame], ctx: &TileContext) -> Vec<LibraryTile> {
    let mut out: Vec<LibraryTile> = Vec::new();
    for g in catalog
        .games
        .iter()
        .chain(extra.iter().filter(|e| catalog.game(&e.id).is_none()))
    {
        let installed_version = ctx.installed.get(&g.id).cloned();
        let (state, available_version, download_size) = if ctx.builtin.contains(&g.id) {
            (TileState::Ready, None, None)
        } else {
            match (&g.support, &installed_version) {
                (Support::Package(p), Some(v)) if version_cmp(&p.version, v).is_gt() && can_use(p, ctx) => {
                    (TileState::UpdateAvailable, Some(p.version.clone()), Some(p.size))
                }
                (Support::Package(p), Some(_)) => (TileState::Installed, Some(p.version.clone()), Some(p.size)),
                (_, Some(_)) => (TileState::Installed, None, None),
                (Support::Package(p), None) if !p.platforms.contains(&ctx.os) => {
                    (TileState::UnsupportedPlatform, Some(p.version.clone()), Some(p.size))
                }
                (Support::Package(p), None) if version_cmp(&p.min_app_version, ctx.app_version).is_gt() => {
                    (TileState::NeedsAppUpdate, Some(p.version.clone()), Some(p.size))
                }
                (Support::Package(p), None) => (TileState::Available, Some(p.version.clone()), Some(p.size)),
                // The catalog promises an adapter this build does not have.
                (Support::Builtin | Support::Planned, None) => (TileState::Planned, None, None),
            }
        };
        out.push(LibraryTile {
            id: g.id.clone(),
            title: g.title.clone(),
            accent: g.accent.clone(),
            glyph: g.glyph.clone(),
            tags: g.tags.clone(),
            state,
            installed_version,
            available_version,
            download_size,
        });
    }
    out
}

fn can_use(p: &PackageRef, ctx: &TileContext) -> bool {
    p.platforms.contains(&ctx.os) && !version_cmp(&p.min_app_version, ctx.app_version).is_gt()
}

#[cfg(test)]
pub(crate) mod tests;
