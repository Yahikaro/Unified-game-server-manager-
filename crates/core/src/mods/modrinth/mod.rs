//! Modrinth (`api.modrinth.com/v2`) as a mod source: search, projects,
//! versions, dependencies and verified downloads. Game-agnostic; the
//! Minecraft adapter decides loaders, folders and what a change does.
//!
//! API notes (checked against the live API on 2026-12-05, see `fixtures/`):
//!
//! * Projects and search hits carry the old `client_side`/`server_side`
//!   (`required`/`optional`/`unsupported`/`unknown`) and the newer
//!   `environment` list (`client_only`, `server_only`, …). A version carries
//!   one `environment` string. The most specific explicit value wins:
//!   version environment → project environment (if all versions agree) →
//!   `client_side`/`server_side`. Anything else is `Side::Unknown`.
//! * Files have `sha1` and `sha512`; downloads are verified against `sha512`
//!   (or `sha1` when that is all there is) before anything uses them.
//! * A unique User-Agent is required (`net::user_agent`). 300 requests/min.

use crate::mods::model::*;
use crate::net::Fetcher;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub const SOURCE: &str = "modrinth";
pub const API_BASE: &str = "https://api.modrinth.com/v2";
/// Modrinth's maximum page size for search.
pub const MAX_PAGE: u32 = 100;

pub fn source_id() -> ModSourceId {
    ModSourceId::new(SOURCE)
}

// ---- API shapes (only the fields UGSM uses) ----

/// `environment` is a list on projects and a single string on versions.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> {
    Ok(match Option::<OneOrMany>::deserialize(d)? {
        None => Vec::new(),
        Some(OneOrMany::One(s)) => vec![s],
        Some(OneOrMany::Many(v)) => v,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiProject {
    pub id: String,
    pub slug: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub project_type: Option<String>,
    #[serde(default)]
    pub client_side: Option<String>,
    #[serde(default)]
    pub server_side: Option<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub environment: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiSearch {
    pub hits: Vec<ApiHit>,
    #[serde(default)]
    pub offset: u32,
    #[serde(default)]
    pub total_hits: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiHit {
    pub project_id: String,
    #[serde(default)]
    pub slug: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub downloads: Option<u64>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub client_side: Option<String>,
    #[serde(default)]
    pub server_side: Option<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub environment: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiVersion {
    pub id: String,
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    pub version_number: String,
    #[serde(default)]
    pub version_type: Option<String>,
    #[serde(default)]
    pub date_published: Option<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default, deserialize_with = "one_or_many")]
    pub environment: Vec<String>,
    #[serde(default)]
    pub files: Vec<ApiFile>,
    #[serde(default)]
    pub dependencies: Vec<ApiDependency>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiFile {
    #[serde(default)]
    pub hashes: ApiHashes,
    pub url: String,
    pub filename: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Default)]
pub struct ApiHashes {
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha512: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiDependency {
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    pub dependency_type: String,
}

impl ApiVersion {
    /// The file to install: the one marked primary, else the first.
    pub fn primary_file(&self) -> Option<&ApiFile> {
        self.files.iter().find(|f| f.primary).or_else(|| self.files.first())
    }

    pub fn stability(&self) -> Stability {
        match self.version_type.as_deref() {
            Some("beta") => Stability::Beta,
            Some("alpha") => Stability::Alpha,
            _ => Stability::Release,
        }
    }
}

// ---- side ----

/// Old per-environment declaration (`client_side`/`server_side`).
pub fn env_support(s: Option<&str>) -> Option<EnvSupport> {
    match s? {
        "required" => Some(EnvSupport::Required),
        "optional" => Some(EnvSupport::Optional),
        "unsupported" => Some(EnvSupport::Unsupported),
        "unknown" => Some(EnvSupport::Unknown),
        _ => None,
    }
}

/// A new-style `environment` value as a (client, server) declaration with
/// the semantics `side::classify` expects. `None` for `unknown` and values
/// this version of UGSM does not know.
pub fn environment_pair(env: &str) -> Option<(EnvSupport, EnvSupport)> {
    use EnvSupport::*;
    Some(match env {
        // Does nothing on a dedicated server.
        "client_only" | "singleplayer_only" => (Required, Unsupported),
        "server_only" | "dedicated_server_only" => (Unsupported, Required),
        "client_and_server" => (Required, Required),
        "server_only_client_optional" => (Optional, Required),
        // The server may run it, but then every player needs it too.
        "client_only_server_optional" => (Required, Optional),
        // Works on the server alone; vanilla clients can join.
        "client_or_server" | "client_or_server_prefers_both" => (Optional, Optional),
        _ => return None,
    })
}

/// The single explicit pair a list of environment values agrees on.
fn agreed_pair(envs: &[String]) -> Option<(EnvSupport, EnvSupport)> {
    let mut pairs = envs.iter().filter_map(|e| environment_pair(e));
    let first = pairs.next()?;
    // Values that disagree (e.g. versions that differ) prove nothing.
    pairs.all(|p| p == first).then_some(first)
}

/// Side evidence from Modrinth data, most specific first.
///
/// * `version_env` — the chosen version's `environment`, if known.
/// * `project_env`, `client_side`, `server_side` — the project's (or search hit's) fields.
/// * `plugin_platform` — the server runs plugins (Paper): server-only by nature.
pub fn side_evidence(
    version_env: &[String],
    project_env: &[String],
    client_side: Option<&str>,
    server_side: Option<&str>,
    plugin_platform: bool,
) -> SideEvidence {
    let (client, server) = match agreed_pair(version_env).or_else(|| agreed_pair(project_env)) {
        Some((c, s)) => (Some(c), Some(s)),
        None => (env_support(client_side), env_support(server_side)),
    };
    SideEvidence {
        client,
        server,
        server_only_platform: plugin_platform,
        ..Default::default()
    }
}

// ---- conversion ----

pub fn dependency_kind(t: &str) -> Option<DependencyKind> {
    match t {
        "required" => Some(DependencyKind::Required),
        "optional" => Some(DependencyKind::Optional),
        "incompatible" => Some(DependencyKind::Incompatible),
        "embedded" => Some(DependencyKind::Embedded),
        _ => None,
    }
}

/// Dependencies that name a project. Ones that name only a version must be
/// resolved first (`Modrinth::resolve_dependency_projects`); ones that name
/// only a file (external jars) cannot be installed from Modrinth and are dropped.
pub fn dependencies(v: &ApiVersion) -> Vec<Dependency> {
    v.dependencies
        .iter()
        .filter_map(|d| {
            Some(Dependency {
                target: ModRef {
                    source: source_id(),
                    project: d.project_id.clone()?,
                    version: d.version_id.clone(),
                },
                kind: dependency_kind(&d.dependency_type)?,
            })
        })
        .collect()
}

/// Reject file names that could escape the target folder or are not jars.
pub fn safe_file_name(name: &str) -> Result<&str> {
    let bad = name.is_empty()
        || name.contains(['/', '\\', ':'])
        || name.starts_with('.')
        || !name.to_ascii_lowercase().ends_with(".jar");
    if bad {
        return Err(Error::Mods {
            code: "mods_unsafe_path",
            message: format!("Modrinth file name {name:?}"),
        });
    }
    Ok(name)
}

pub fn to_mod_version(v: &ApiVersion, dest_dir: &str) -> ModVersion {
    ModVersion {
        r#ref: ModRef {
            source: source_id(),
            project: v.project_id.clone(),
            version: Some(v.id.clone()),
        },
        version_label: v.version_number.clone(),
        published_at: v.date_published.clone(),
        game_versions: v.game_versions.clone(),
        loaders: v.loaders.clone(),
        deps: dependencies(v),
        files: v
            .primary_file()
            .map(|f| RemoteFile {
                url: f.url.clone(),
                file_name: f.filename.clone(),
                sha256: None,
                sha512: f.hashes.sha512.clone(),
                sha1: f.hashes.sha1.clone(),
                size: f.size,
                dest_dir: dest_dir.into(),
            })
            .into_iter()
            .collect(),
        stability: v.stability(),
    }
}

// ---- URLs ----

/// `encodeURIComponent`: everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )`.
pub fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn json_param<T: Serialize>(v: &T) -> String {
    encode_component(&serde_json::to_string(v).expect("strings serialize"))
}

/// What to search for on behalf of a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    pub query: String,
    /// `mod` or `plugin`.
    pub project_type: String,
    /// Loaders the server can run (any of them matches).
    pub loaders: Vec<String>,
    pub game_version: Option<String>,
    /// Hide projects that declare they do not work on a server.
    pub server_usable_only: bool,
    pub offset: u32,
    pub limit: u32,
}

impl SearchQuery {
    pub fn facets(&self) -> Vec<Vec<String>> {
        let mut f = vec![vec![format!("project_type:{}", self.project_type)]];
        if !self.loaders.is_empty() {
            f.push(self.loaders.iter().map(|l| format!("categories:{l}")).collect());
        }
        if let Some(gv) = &self.game_version {
            f.push(vec![format!("versions:{gv}")]);
        }
        if self.server_usable_only {
            f.push(vec!["server_side!=unsupported".into()]);
        }
        f
    }
}

// ---- client ----

fn net_err(e: crate::net::NetError) -> Error {
    match e {
        crate::net::NetError::Status { status: 404, url } => Error::Mods {
            code: "mods_source_missing",
            message: url,
        },
        crate::net::NetError::Status { status: 429, url } => Error::Mods {
            code: "mods_rate_limited",
            message: url,
        },
        e => Error::Net(e),
    }
}

/// A file from Modrinth, downloaded into the cache and verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    pub path: PathBuf,
    pub sha256: String,
    pub size: u64,
}

pub struct Modrinth {
    fetcher: Arc<dyn Fetcher>,
    base: String,
}

impl Modrinth {
    pub fn new(fetcher: Arc<dyn Fetcher>) -> Self {
        Self::with_base(fetcher, API_BASE)
    }

    pub fn with_base(fetcher: Arc<dyn Fetcher>, base: &str) -> Self {
        Self {
            fetcher,
            base: base.trim_end_matches('/').into(),
        }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let url = format!("{}{path}", self.base);
        crate::net::get_json(self.fetcher.as_ref(), &url).await.map_err(net_err)
    }

    pub fn search_url(&self, q: &SearchQuery) -> String {
        format!(
            "{}/search?query={}&facets={}&limit={}&offset={}",
            self.base,
            encode_component(&q.query),
            json_param(&q.facets()),
            q.limit.clamp(1, MAX_PAGE),
            q.offset
        )
    }

    pub async fn search(&self, q: &SearchQuery) -> Result<ApiSearch> {
        let url = self.search_url(q);
        crate::net::get_json(self.fetcher.as_ref(), &url).await.map_err(net_err)
    }

    /// A project by id or slug. Missing → `mods_source_missing`.
    pub async fn project(&self, id_or_slug: &str) -> Result<ApiProject> {
        self.get(&format!("/project/{}", encode_component(id_or_slug))).await
    }

    /// Versions of a project for any of `loaders` and (if given) the game
    /// version, newest first as Modrinth returns them.
    pub async fn versions(&self, project: &str, loaders: &[&str], game_version: Option<&str>) -> Result<Vec<ApiVersion>> {
        let mut path = format!(
            "/project/{}/version?loaders={}",
            encode_component(project),
            json_param(&loaders)
        );
        if let Some(gv) = game_version {
            path.push_str(&format!("&game_versions={}", json_param(&[gv])));
        }
        self.get(&path).await
    }

    pub async fn version(&self, id: &str) -> Result<ApiVersion> {
        self.get(&format!("/version/{}", encode_component(id))).await
    }

    /// The Modrinth version a file belongs to, by its SHA-1. `None` if the
    /// file is not on Modrinth (or was changed).
    pub async fn version_by_sha1(&self, sha1: &str) -> Result<Option<ApiVersion>> {
        match self.get(&format!("/version_file/{sha1}?algorithm=sha1")).await {
            Ok(v) => Ok(Some(v)),
            Err(Error::Mods {
                code: "mods_source_missing",
                ..
            }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Fill in the project of dependencies that only name a version.
    pub async fn resolve_dependency_projects(&self, v: &mut ApiVersion) -> Result<()> {
        for d in &mut v.dependencies {
            if d.project_id.is_none()
                && let Some(vid) = &d.version_id
            {
                d.project_id = Some(self.version(vid).await?.project_id);
            }
        }
        Ok(())
    }

    /// Download `file` into `<cache_dir>/modrinth/`, verify its hash (and size,
    /// when known) and return it with its SHA-256. A verified cached copy is
    /// reused. A mismatch deletes the download and fails with `mods_hash_mismatch`.
    pub async fn download(&self, file: &ApiFile, cache_dir: &Path) -> Result<Downloaded> {
        safe_file_name(&file.filename)?;
        let (algo, want) = match (&file.hashes.sha512, &file.hashes.sha1) {
            (Some(h), _) => (HashAlgo::Sha512, h.to_ascii_lowercase()),
            (None, Some(h)) => (HashAlgo::Sha1, h.to_ascii_lowercase()),
            (None, None) => {
                return Err(Error::Mods {
                    code: "mods_hash_mismatch",
                    message: format!("{} has no checksum on Modrinth", file.filename),
                });
            }
        };
        if !want.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Mods {
                code: "mods_hash_mismatch",
                message: format!("bad checksum for {}", file.filename),
            });
        }
        let dir = cache_dir.join("modrinth");
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        let path = dir.join(format!("{want}.jar"));
        if path.is_file()
            && let Ok(d) = verify(&path, algo, &want, file.size)
        {
            return Ok(d);
        }
        let part = dir.join(format!("{want}.jar.part"));
        self.fetcher.download(&file.url, &part, &|_, _| {}).await.map_err(net_err)?;
        match verify(&part, algo, &want, file.size) {
            Ok(_) => {
                std::fs::rename(&part, &path).map_err(|e| Error::io(&path, e))?;
                verify(&path, algo, &want, file.size)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                Err(e)
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum HashAlgo {
    Sha1,
    Sha512,
}

/// Check a file against the expected hash and size; return its SHA-256.
fn verify(path: &Path, algo: HashAlgo, want: &str, size: Option<u64>) -> Result<Downloaded> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    let got = match algo {
        HashAlgo::Sha1 => hex::encode(sha1::Sha1::digest(&bytes)),
        HashAlgo::Sha512 => hex::encode(sha2::Sha512::digest(&bytes)),
    };
    if got != want || size.is_some_and(|s| s != bytes.len() as u64) {
        return Err(Error::Mods {
            code: "mods_hash_mismatch",
            message: format!("{} does not match its Modrinth checksum", path.display()),
        });
    }
    Ok(Downloaded {
        path: path.to_path_buf(),
        sha256: hex::encode(sha2::Sha256::digest(&bytes)),
        size: bytes.len() as u64,
    })
}

/// SHA-1 of a file, lower-case hex (to look a jar up on Modrinth).
pub fn sha1_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    Ok(hex::encode(sha1::Sha1::digest(&bytes)))
}

/// Run async network code from the synchronous `ModPlatform` methods.
///
/// The callers may themselves be on a Tokio worker (Tauri async commands), where
/// blocking on a runtime is not allowed, so the future runs on a scoped thread
/// against one long-lived runtime (its HTTP connection pool stays valid).
pub fn block_on<F>(fut: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let rt = RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("ugsm-mods-net")
            .enable_all()
            .build()
            .expect("tokio runtime for mod downloads")
    });
    std::thread::scope(|s| s.spawn(|| rt.block_on(fut)).join().expect("mod network thread panicked"))
}

#[cfg(test)]
pub(crate) mod tests;
