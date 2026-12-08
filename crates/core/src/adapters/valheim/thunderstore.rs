//! Thunderstore, the mod repository Valheim players use (and r2modman/
//! Thunderstore Mod Manager read from). Package metadata, dependency strings,
//! where a package's files go on a server, and an honest server/client/both
//! classification.
//!
//! API used: `GET https://thunderstore.io/api/experimental/package/{namespace}/{name}/`.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub const BASE: &str = "https://thunderstore.io";
pub const COMMUNITY: &str = "valheim";
/// The BepInEx build packaged for Valheim (what every Valheim mod depends on).
pub const BEPINEX_PACK: (&str, &str) = ("denikson", "BepInExPack_Valheim");

pub fn package_url(namespace: &str, name: &str) -> String {
    format!("{BASE}/api/experimental/package/{namespace}/{name}/")
}

pub fn web_url(namespace: &str, name: &str) -> String {
    format!("{BASE}/c/{COMMUNITY}/p/{namespace}/{name}/")
}

/// `manifest.json` inside every Thunderstore package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub version_number: String,
    #[serde(default)]
    pub website_url: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
}

impl Manifest {
    /// Thunderstore writes manifests with a UTF-8 BOM now and then.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        serde_json::from_slice(bytes).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageVersion {
    pub name: String,
    pub full_name: String,
    #[serde(default)]
    pub namespace: Option<String>,
    pub version_number: String,
    pub download_url: String,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub website_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommunityListing {
    #[serde(default)]
    pub community: String,
    #[serde(default)]
    pub categories: Vec<String>,
}

/// Response of the experimental package endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Package {
    pub namespace: String,
    pub name: String,
    pub full_name: String,
    #[serde(default)]
    pub is_deprecated: bool,
    pub latest: PackageVersion,
    #[serde(default)]
    pub community_listings: Vec<CommunityListing>,
}

impl Package {
    pub fn categories(&self) -> Vec<String> {
        self.community_listings
            .iter()
            .filter(|l| l.community.is_empty() || l.community == COMMUNITY)
            .flat_map(|l| l.categories.iter().cloned())
            .collect()
    }
}

/// `Namespace-Name-1.2.3` as used in `dependencies`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DependencyString {
    pub namespace: String,
    pub name: String,
    pub version: String,
}

impl DependencyString {
    /// Namespaces may not contain `-`, names may not either; the version is the last part.
    pub fn parse(s: &str) -> Option<Self> {
        let (rest, version) = s.trim().rsplit_once('-')?;
        let (namespace, name) = rest.split_once('-')?;
        if namespace.is_empty() || name.is_empty() || version.is_empty() || name.contains('-') {
            return None;
        }
        Some(Self {
            namespace: namespace.into(),
            name: name.into(),
            version: version.into(),
        })
    }

    /// `Namespace-Name`, the folder a package is installed into.
    pub fn id(&self) -> String {
        format!("{}-{}", self.namespace, self.name)
    }

    pub fn is_bepinex(&self) -> bool {
        (self.namespace.as_str(), self.name.as_str()) == BEPINEX_PACK
    }
}

/// Who needs a mod. `Unknown` is the honest default: absence of evidence is
/// not evidence (same rule as the shared mod model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Server,
    Client,
    Both,
    Unknown,
}

/// Why a side was chosen; shown to the user (`mods.valheim.side_reason.<code>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideReason {
    /// Tagged both "Server-side" and "Client-side" on Thunderstore.
    BothCategories,
    /// Tagged only "Client-side".
    ClientCategory,
    /// Tagged only "Server-side": the server needs it; the author did not say
    /// whether players need it too.
    ServerCategoryOnly,
    /// The description says it is needed on the server only / vanilla clients can join.
    DescriptionServerOnly,
    /// The description says every player needs it as well.
    DescriptionEveryone,
    /// The description says it is a client-only mod.
    DescriptionClientOnly,
    /// The package is BepInEx itself (server needs it; players only for their own mods).
    Loader,
    NoEvidence,
}

const SERVER_ONLY_PHRASES: &[&str] = &[
    "server-side only",
    "server side only",
    "serverside only",
    "only needs to be installed on the server",
    "only needed on the server",
    "only required on the server",
    "vanilla clients can join",
    "clients do not need",
    "clients don't need",
    "not required on clients",
    "no client install",
];
const EVERYONE_PHRASES: &[&str] = &[
    "must be installed on all clients",
    "must be installed on both",
    "required on both server and client",
    "required on server and client",
    "all players need",
    "all clients and the server",
    "server and all clients",
    "needs to be installed on the server and all clients",
    "everyone must have",
];
const CLIENT_ONLY_PHRASES: &[&str] = &[
    "client-side only",
    "client side only",
    "clientside only",
    "does not need to be installed on the server",
    "not needed on the server",
    "no server install",
];

/// Classify from Thunderstore categories and the author's description.
/// Explicit text wins over categories (authors tag loosely); otherwise both
/// tags mean Both, a lone "Client-side" means Client, and a lone
/// "Server-side" stays Unknown with its own reason.
pub fn classify(full_id: &str, categories: &[String], description: &str) -> (Side, SideReason) {
    if let Some(dep) = DependencyString::parse(&format!("{full_id}-0"))
        && dep.is_bepinex()
    {
        return (Side::Server, SideReason::Loader);
    }
    let text = description.to_lowercase();
    if EVERYONE_PHRASES.iter().any(|p| text.contains(p)) {
        return (Side::Both, SideReason::DescriptionEveryone);
    }
    if SERVER_ONLY_PHRASES.iter().any(|p| text.contains(p)) {
        return (Side::Server, SideReason::DescriptionServerOnly);
    }
    if CLIENT_ONLY_PHRASES.iter().any(|p| text.contains(p)) {
        return (Side::Client, SideReason::DescriptionClientOnly);
    }
    let has = |c: &str| categories.iter().any(|x| x.eq_ignore_ascii_case(c));
    match (has("Server-side"), has("Client-side")) {
        (true, true) => (Side::Both, SideReason::BothCategories),
        (false, true) => (Side::Client, SideReason::ClientCategory),
        (true, false) => (Side::Unknown, SideReason::ServerCategoryOnly),
        (false, false) => (Side::Unknown, SideReason::NoEvidence),
    }
}

// ---------------------------------------------------------------------------
// Where package files go (same layout r2modman uses for BepInEx games)
// ---------------------------------------------------------------------------

/// Map one archive entry of package `id` (`Namespace-Name`) to a path relative
/// to the server folder. `None` = not installed (package metadata).
pub fn destination(id: &str, entry: &str) -> Option<PathBuf> {
    let entry = entry.replace('\\', "/");
    let parts: Vec<&str> = entry.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if parts.is_empty() || parts.contains(&"..") || entry.starts_with('/') {
        return None;
    }
    // Package metadata at the archive root.
    if parts.len() == 1
        && [
            "manifest.json",
            "icon.png",
            "readme.md",
            "changelog.md",
            "license",
            "license.md",
        ]
        .contains(&parts[0].to_ascii_lowercase().as_str())
    {
        return None;
    }
    let lower0 = parts[0].to_ascii_lowercase();
    let join = |base: &[&str], rest: &[&str]| -> PathBuf { base.iter().chain(rest.iter()).collect() };
    let (bucket, rest): (&str, &[&str]) = if lower0 == "bepinex" && parts.len() > 1 {
        (parts[1], &parts[2..])
    } else if ["plugins", "patchers", "config", "core", "monomod"].contains(&lower0.as_str()) {
        (parts[0], &parts[1..])
    } else {
        ("plugins", &parts[..])
    };
    if rest.is_empty() {
        return None;
    }
    Some(match bucket.to_ascii_lowercase().as_str() {
        // Config files are shared by name; plugins look for them there.
        "config" => join(&["BepInEx", "config"], rest),
        "patchers" => join(&["BepInEx", "patchers", id], rest),
        "monomod" => join(&["BepInEx", "monomod", id], rest),
        "core" => join(&["BepInEx", "core"], rest),
        _ => join(&["BepInEx", "plugins", id], rest),
    })
}

/// A file written by [`install_package`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrittenFile {
    /// Relative to the server folder, `/`-separated.
    pub path: String,
    pub sha256: String,
    pub size: u64,
    /// The file already existed (a shared config) and was left untouched.
    pub kept_existing: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error("not a valid package archive: {0}")]
    Format(String),
    #[error("file error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn is_safe(rel: &Path) -> bool {
    rel.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Read `manifest.json` from a package archive.
pub fn read_manifest(zip_path: &Path) -> Result<Manifest, PackageError> {
    let f = std::fs::File::open(zip_path).map_err(|source| PackageError::Io {
        path: zip_path.into(),
        source,
    })?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| PackageError::Format(e.to_string()))?;
    let mut entry = zip
        .by_name("manifest.json")
        .map_err(|_| PackageError::Format("manifest.json is missing".into()))?;
    let mut buf = Vec::new();
    entry.read_to_end(&mut buf).map_err(|source| PackageError::Io {
        path: zip_path.into(),
        source,
    })?;
    Manifest::parse(&buf).ok_or_else(|| PackageError::Format("manifest.json is not valid".into()))
}

/// Install a downloaded package into `server_dir`. Existing config files are
/// kept (they hold the owner's settings); everything else is overwritten.
/// Returns what was written so it can be tracked and removed later.
pub fn install_package(zip_path: &Path, server_dir: &Path, id: &str) -> Result<Vec<WrittenFile>, PackageError> {
    use sha2::Digest;
    let io = |p: &Path| {
        let p = p.to_path_buf();
        move |source| PackageError::Io { path: p, source }
    };
    let f = std::fs::File::open(zip_path).map_err(io(zip_path))?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| PackageError::Format(e.to_string()))?;
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| PackageError::Format(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|e| PackageError::Format(e.to_string()))?.into_owned();
        let Some(rel) = destination(id, &name) else { continue };
        if !is_safe(&rel) {
            return Err(PackageError::Format(format!("unsafe path {name}")));
        }
        let dest = server_dir.join(&rel);
        let rel_str = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let is_config = rel.starts_with("BepInEx/config");
        if is_config && dest.exists() {
            let bytes = std::fs::read(&dest).map_err(io(&dest))?;
            out.push(WrittenFile {
                path: rel_str,
                sha256: hex::encode(sha2::Sha256::digest(&bytes)),
                size: bytes.len() as u64,
                kept_existing: true,
            });
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(io(&dest))?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        crate::fsutil::write_atomic(&dest, &bytes).map_err(|e| PackageError::Format(e.to_string()))?;
        out.push(WrittenFile {
            path: rel_str,
            sha256: hex::encode(sha2::Sha256::digest(&bytes)),
            size: bytes.len() as u64,
            kept_existing: false,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// What is installed
// ---------------------------------------------------------------------------

/// A mod found in `BepInEx/plugins`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundPlugin {
    /// Folder or file name under `BepInEx/plugins`.
    pub entry: String,
    /// Present when the folder came from a mod manager or UGSM.
    pub manifest: Option<Manifest>,
    /// `Namespace-Name` when the folder name follows the mod manager convention.
    pub id: Option<String>,
    pub dlls: Vec<String>,
}

/// Scan `BepInEx/plugins`. Read-only.
pub fn scan_plugins(server_dir: &Path) -> Vec<FoundPlugin> {
    let dir = server_dir.join("BepInEx").join("plugins");
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<FoundPlugin> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            if path.is_dir() {
                let manifest = std::fs::read(path.join("manifest.json"))
                    .ok()
                    .and_then(|b| Manifest::parse(&b));
                let mut dlls = Vec::new();
                collect_dlls(&path, &path, &mut dlls, 0);
                dlls.sort();
                let id = DependencyString::parse(&format!("{name}-0")).map(|d| d.id());
                Some(FoundPlugin {
                    entry: name,
                    manifest,
                    id,
                    dlls,
                })
            } else if name.to_ascii_lowercase().ends_with(".dll") {
                Some(FoundPlugin {
                    entry: name.clone(),
                    manifest: None,
                    id: None,
                    dlls: vec![name],
                })
            } else {
                None
            }
        })
        .collect();
    out.sort_by_key(|a| a.entry.to_lowercase());
    out
}

fn collect_dlls(base: &Path, dir: &Path, out: &mut Vec<String>, depth: u32) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_dlls(base, &p, out, depth + 1);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dll"))
            && let Ok(rel) = p.strip_prefix(base)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

/// Compare dotted versions numerically (`1.10.0` > `1.9.3`).
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| s.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(a).cmp(&parse(b))
}
