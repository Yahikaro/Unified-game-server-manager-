//! `MODS` for Minecraft: Fabric/Forge/NeoForge mods in `mods/`, Paper plugins
//! in `plugins/`, installed from Modrinth. See `docs/architecture/09-modding.md`.
//!
//! * Which Modrinth version a jar is comes from `<dir>/.ugsm-modrinth.json`,
//!   written by UGSM together with the jar (inside the same transaction, so
//!   backups and undo cover it). Jars without an entry are "found on disk":
//!   their name and version come from the jar's own metadata.
//! * Side: Modrinth's declaration (see `mods::modrinth`); for jars found on
//!   disk only an explicit Fabric `environment` counts. Every jar in a Paper
//!   `plugins/` folder is a server plugin. Nothing else is assumed.
//! * Disabled = `name.jar.disabled` (neither Fabric/Forge nor Paper load it).
//! * Online mode (`online-mode=false` servers) does not change anything here:
//!   mods and plugins come from Modrinth the same way, and loaders do not care.

use super::{Flavor, McData};
use crate::adapter::mods::{ModContext, ModPlatform};
use crate::mods::model::*;
use crate::mods::modrinth::{self, ApiProject, ApiVersion, Modrinth, SearchQuery};
use crate::mods::{side, version};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Adapter-owned index of jars installed from Modrinth, inside the mods/plugins folder.
pub const INDEX_FILE: &str = ".ugsm-modrinth.json";
const DISABLED: &str = ".disabled";
/// Jar metadata files larger than this are ignored (corrupt or hostile jars).
const MAX_META: u64 = 1024 * 1024;

/// The mod loader / plugin platform of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McLoader {
    Fabric,
    Forge,
    NeoForge,
    Paper,
}

impl McLoader {
    pub fn parse(kind: &str) -> Option<Self> {
        match kind.to_ascii_lowercase().as_str() {
            "fabric" => Some(Self::Fabric),
            "forge" => Some(Self::Forge),
            "neoforge" => Some(Self::NeoForge),
            "paper" => Some(Self::Paper),
            _ => None,
        }
    }

    /// Loader of a server: the manifest's loader, else the flavour UGSM
    /// installed. `None` = vanilla (no mods possible).
    pub fn of(ctx: &ModContext) -> Option<Self> {
        if let Some(l) = &ctx.manifest.version.loader {
            return Self::parse(&l.kind);
        }
        match McData::from_instance(&ctx.manifest).ok()?.flavor {
            Flavor::Fabric => Some(Self::Fabric),
            Flavor::Paper => Some(Self::Paper),
            Flavor::Vanilla => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Fabric => "fabric",
            Self::Forge => "forge",
            Self::NeoForge => "neoforge",
            Self::Paper => "paper",
        }
    }

    /// Modrinth loaders whose files run on this server.
    pub fn modrinth_loaders(self) -> &'static [&'static str] {
        match self {
            Self::Fabric => &["fabric"],
            Self::Forge => &["forge"],
            Self::NeoForge => &["neoforge"],
            Self::Paper => &["paper", "spigot", "bukkit"],
        }
    }

    pub fn is_plugin_platform(self) -> bool {
        self == Self::Paper
    }

    pub fn dir(self) -> &'static str {
        if self.is_plugin_platform() { "plugins" } else { "mods" }
    }

    pub fn project_type(self) -> &'static str {
        if self.is_plugin_platform() { "plugin" } else { "mod" }
    }
}

fn no_loader() -> Error {
    Error::Mods {
        code: "mods_no_loader",
        message: "vanilla Minecraft servers cannot load mods".into(),
    }
}

fn mods_err(code: &'static str, message: impl Into<String>) -> Error {
    Error::Mods {
        code,
        message: message.into(),
    }
}

// ---- index ----

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Index {
    #[serde(default)]
    pub mods: Vec<IndexEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    /// Jar file name when enabled (no `.disabled`).
    pub file: String,
    pub size: u64,
    pub project_id: String,
    pub version_id: String,
    pub title: String,
    pub version_number: String,
    pub side: SideEvidence,
    #[serde(default)]
    pub deps: Vec<Dependency>,
}

fn load_index(path: &Path) -> Index {
    // A damaged index only loses "this jar is from Modrinth"; the jars then show
    // as found on disk, which is the safe direction.
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

// ---- jars found on disk ----

/// What a jar says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JarMeta {
    pub name: Option<String>,
    pub version: Option<String>,
    pub side: SideEvidence,
}

fn zip_text(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let f = zip.by_name(name).ok()?;
    if f.size() > MAX_META {
        return None;
    }
    let mut s = String::new();
    f.take(MAX_META).read_to_string(&mut s).ok()?;
    Some(s)
}

/// First `key = "value"` in a TOML text (enough for `mods.toml` display data).
fn toml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
    })
}

/// First `key: value` of a YAML text (`plugin.yml`).
fn yaml_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k == key).then(|| v.trim().trim_matches(['"', '\'']).to_string())
    })
}

pub fn read_jar_meta(path: &Path, loader: McLoader) -> JarMeta {
    let mut meta = JarMeta {
        side: SideEvidence {
            server_only_platform: loader.is_plugin_platform(),
            ..Default::default()
        },
        ..Default::default()
    };
    let Ok(file) = std::fs::File::open(path) else {
        return meta;
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return meta;
    };
    if let Some(text) = zip_text(&mut zip, "fabric.mod.json")
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
    {
        meta.name = v["name"].as_str().or(v["id"].as_str()).map(str::to_owned);
        meta.version = v["version"].as_str().map(str::to_owned);
        // Fabric's own declaration: "client"/"server" are explicit; "*" only
        // means "may load on both" and says nothing about who needs it.
        match v["environment"].as_str() {
            Some("client") => {
                meta.side.client = Some(EnvSupport::Required);
                meta.side.server = Some(EnvSupport::Unsupported);
            }
            Some("server") => {
                meta.side.client = Some(EnvSupport::Unsupported);
                meta.side.server = Some(EnvSupport::Required);
            }
            _ => {}
        }
    } else if let Some(text) =
        zip_text(&mut zip, "META-INF/neoforge.mods.toml").or_else(|| zip_text(&mut zip, "META-INF/mods.toml"))
    {
        meta.name = toml_value(&text, "displayName").or_else(|| toml_value(&text, "modId"));
        meta.version = toml_value(&text, "version").filter(|v| !v.starts_with("${"));
    } else if let Some(text) = zip_text(&mut zip, "paper-plugin.yml").or_else(|| zip_text(&mut zip, "plugin.yml")) {
        meta.name = yaml_value(&text, "name");
        meta.version = yaml_value(&text, "version");
    }
    meta
}

// ---- platform ----

/// Modrinth-backed mod platform of the Minecraft adapter.
pub struct MinecraftMods {
    client: Mutex<Option<Arc<Modrinth>>>,
}

impl Default for MinecraftMods {
    fn default() -> Self {
        Self::new()
    }
}

impl MinecraftMods {
    /// Connects to the real Modrinth on first use.
    pub fn new() -> Self {
        Self {
            client: Mutex::new(None),
        }
    }

    /// Use a given client (tests: recorded responses).
    pub fn with_client(client: Arc<Modrinth>) -> Self {
        Self {
            client: Mutex::new(Some(client)),
        }
    }

    fn client(&self) -> Result<Arc<Modrinth>> {
        let mut c = self.client.lock().unwrap();
        if let Some(c) = c.as_ref() {
            return Ok(c.clone());
        }
        let fetcher = crate::net::HttpFetcher::new().map_err(Error::Net)?;
        let made = Arc::new(Modrinth::new(Arc::new(fetcher)));
        *c = Some(made.clone());
        Ok(made)
    }
}

fn scan(ctx: &ModContext, loader: McLoader) -> Result<Vec<InstalledMod>> {
    let dir_name = loader.dir();
    let dir = ctx.instance_root.join(dir_name);
    let index = load_index(&dir.join(INDEX_FILE));
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(&dir, e)),
    };
    let mut mods = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(&dir, e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let enabled = name.to_ascii_lowercase().ends_with(".jar");
        let base = match name.strip_suffix(DISABLED) {
            Some(b) if !enabled && b.to_ascii_lowercase().ends_with(".jar") => b.to_string(),
            _ if enabled => name.clone(),
            _ => continue,
        };
        let Ok(md) = entry.metadata() else { continue };
        if !md.is_file() {
            continue;
        }
        let path = format!("{dir_name}/{name}");
        let files = vec![InstalledFile {
            path,
            sha256: String::new(),
            size: md.len(),
        }];
        if let Some(e) = index.mods.iter().find(|e| e.file == base && e.size == md.len()) {
            let side = side::classify(&e.side);
            mods.push(InstalledMod {
                r#ref: ModRef {
                    source: modrinth::source_id(),
                    project: e.project_id.clone(),
                    version: Some(e.version_id.clone()),
                },
                display_name: e.title.clone(),
                version_label: Some(e.version_number.clone()),
                files,
                side,
                client_delivery: side::client_delivery(side, false),
                enabled,
                deps: e.deps.clone(),
                origin: Origin::FoundOnDisk,
                load_after: Vec::new(),
                load_before: Vec::new(),
            });
        } else {
            let meta = read_jar_meta(&entry.path(), loader);
            let side = side::classify(&meta.side);
            mods.push(InstalledMod {
                r#ref: ModRef {
                    source: ModSourceId::new(ModSourceId::LOCAL),
                    project: base.clone(),
                    version: None,
                },
                display_name: meta.name.unwrap_or_else(|| base.trim_end_matches(".jar").to_string()),
                version_label: meta.version,
                files,
                side,
                client_delivery: side::client_delivery(side, false),
                enabled,
                deps: Vec::new(),
                origin: Origin::FoundOnDisk,
                load_after: Vec::new(),
                load_before: Vec::new(),
            });
        }
    }
    mods.sort_by_key(|m| (m.display_name.to_lowercase(), m.r#ref.project.clone()));
    Ok(mods)
}

/// Builds one plan. Holds everything a change needs between network calls.
struct Planner<'a> {
    ctx: &'a ModContext,
    loader: McLoader,
    client: Arc<Modrinth>,
    result: Vec<InstalledMod>,
    index: Index,
    index_changed: bool,
    ops: Vec<FileOp>,
    issues: Vec<ModIssue>,
    /// Projects of jars found on disk, looked up on Modrinth by hash (lazy).
    on_disk_projects: Option<BTreeSet<String>>,
}

enum Want<'a> {
    Latest,
    Exact(&'a str),
}

impl<'a> Planner<'a> {
    fn target(&self) -> ModTarget {
        let mut t = self.ctx.target();
        t.loader = Some(self.loader.id().into());
        t
    }

    fn find(&self, key: &ModKey) -> Result<usize> {
        self.result
            .iter()
            .position(|m| m.r#ref.key() == *key)
            .ok_or_else(|| mods_err("mods_not_installed", key.project.clone()))
    }

    fn has_project(&self, project: &str) -> bool {
        self.result
            .iter()
            .any(|m| m.r#ref.source.as_str() == modrinth::SOURCE && m.r#ref.project == project)
    }

    /// Whether a jar found on disk is (by hash) a version of `project`.
    async fn on_disk(&mut self, project: &str) -> Result<bool> {
        if self.on_disk_projects.is_none() {
            let mut found = BTreeSet::new();
            for m in self.result.iter().filter(|m| m.r#ref.source.as_str() == ModSourceId::LOCAL) {
                for f in &m.files {
                    let sha1 = modrinth::sha1_file(&self.ctx.instance_root.join(&f.path))?;
                    if let Some(v) = self.client.version_by_sha1(&sha1).await? {
                        found.insert(v.project_id);
                    }
                }
            }
            self.on_disk_projects = Some(found);
        }
        Ok(self.on_disk_projects.as_ref().is_some_and(|s| s.contains(project)))
    }

    /// Pick the version to install: the requested one if it fits the server,
    /// else the newest compatible release (a beta/alpha only when nothing else
    /// exists). Records issues; `None` when nothing fits.
    async fn choose(&mut self, project: &ApiProject, want: Want<'_>) -> Result<Option<ApiVersion>> {
        let target = self.target();
        let fits = |v: &ApiVersion| version::is_compatible(&modrinth::to_mod_version(v, ""), &target);
        let mut wanted_label = None;
        if let Want::Exact(id) = want {
            let v = self.client.version(id).await?;
            if v.project_id != project.id {
                return Err(mods_err(
                    "mods_source_missing",
                    format!("version {id} is not part of {}", project.id),
                ));
            }
            if fits(&v) {
                return Ok(Some(v));
            }
            wanted_label = Some(v.version_number.clone());
        }
        let list = self
            .client
            .versions(&project.id, self.loader.modrinth_loaders(), target.game_version.as_deref())
            .await?;
        let list: Vec<ApiVersion> = list.into_iter().filter(|v| fits(v)).collect();
        let converted: Vec<ModVersion> = list.iter().map(|v| modrinth::to_mod_version(v, "")).collect();
        let pick = version::latest_compatible(&converted, &target, false)
            .or_else(|| version::latest_compatible(&converted, &target, true))
            .and_then(|mv| list.iter().find(|v| Some(&v.id) == mv.r#ref.version.as_ref()))
            .cloned();
        match &pick {
            None => self.issues.push(
                ModIssue::new(WarningLevel::Error, "no_compatible_version")
                    .with("mod", project.title.clone())
                    .with("game_version", target.game_version.clone().unwrap_or_default())
                    .with("loader", self.loader.id()),
            ),
            Some(v) => {
                if let Some(w) = wanted_label {
                    self.issues.push(
                        ModIssue::new(WarningLevel::Warning, "version_replaced")
                            .with("mod", project.title.clone())
                            .with("wanted", w)
                            .with("used", v.version_number.clone()),
                    );
                }
                if v.stability() != Stability::Release {
                    self.issues.push(
                        ModIssue::new(WarningLevel::Warning, "only_unstable")
                            .with("mod", project.title.clone())
                            .with("version", v.version_number.clone()),
                    );
                }
            }
        }
        Ok(pick)
    }

    /// Download `v`, add the Put op, the result entry and the index entry.
    /// Returns the version's dependencies.
    async fn add(&mut self, project: &ApiProject, mut v: ApiVersion, enabled: bool) -> Result<Vec<Dependency>> {
        self.client.resolve_dependency_projects(&mut v).await?;
        let file = v
            .primary_file()
            .cloned()
            .ok_or_else(|| mods_err("mods_source_missing", format!("{} has no files", v.id)))?;
        let name = modrinth::safe_file_name(&file.filename)?.to_string();
        let dir = self.loader.dir();
        let on_disk = format!("{name}{}", if enabled { "" } else { DISABLED });
        let to = format!("{dir}/{on_disk}");
        let taken = self
            .result
            .iter()
            .any(|m| m.files.iter().any(|f| f.path.eq_ignore_ascii_case(&to)))
            || (self.ctx.instance_root.join(&to).exists()
                && !self
                    .ops
                    .iter()
                    .any(|o| matches!(o, FileOp::Remove { path } if path.eq_ignore_ascii_case(&to))));
        if taken {
            self.issues.push(
                ModIssue::new(WarningLevel::Error, "file_exists")
                    .with("mod", project.title.clone())
                    .with("file", to),
            );
            return Ok(Vec::new());
        }
        let got = self.client.download(&file, &self.ctx.cache_dir).await?;
        self.ops.push(FileOp::Put {
            from: got.path,
            to: to.clone(),
            sha256: got.sha256.clone(),
        });
        let evidence = modrinth::side_evidence(
            &v.environment,
            &project.environment,
            project.client_side.as_deref(),
            project.server_side.as_deref(),
            self.loader.is_plugin_platform(),
        );
        let side = side::classify(&evidence);
        let deps = modrinth::dependencies(&v);
        self.result.push(InstalledMod {
            r#ref: ModRef {
                source: modrinth::source_id(),
                project: project.id.clone(),
                version: Some(v.id.clone()),
            },
            display_name: project.title.clone(),
            version_label: Some(v.version_number.clone()),
            files: vec![InstalledFile {
                path: to,
                sha256: got.sha256,
                size: got.size,
            }],
            side,
            client_delivery: side::client_delivery(side, false),
            enabled,
            deps: deps.clone(),
            origin: Origin::Ugsm,
            load_after: Vec::new(),
            load_before: Vec::new(),
        });
        self.index.mods.retain(|e| e.project_id != project.id && e.file != name);
        self.index.mods.push(IndexEntry {
            file: name,
            size: got.size,
            project_id: project.id.clone(),
            version_id: v.id.clone(),
            title: project.title.clone(),
            version_number: v.version_number.clone(),
            side: evidence,
            deps: deps.clone(),
        });
        self.index_changed = true;
        Ok(deps)
    }

    fn remove_at(&mut self, i: usize) {
        let m = self.result.remove(i);
        for f in &m.files {
            self.ops.push(FileOp::Remove { path: f.path.clone() });
        }
        if m.r#ref.source.as_str() == modrinth::SOURCE {
            let before = self.index.mods.len();
            self.index.mods.retain(|e| e.project_id != m.r#ref.project);
            self.index_changed |= self.index.mods.len() != before;
        }
    }

    /// Install required dependencies that are not on the server yet.
    async fn install_dependencies(&mut self, parent: &str, deps: Vec<Dependency>) -> Result<()> {
        let mut queue: VecDeque<(String, Dependency)> = deps.into_iter().map(|d| (parent.to_string(), d)).collect();
        let mut seen = BTreeSet::new();
        while let Some((parent, dep)) = queue.pop_front() {
            let project_id = dep.target.project.clone();
            if dep.kind != DependencyKind::Required || !seen.insert(project_id.clone()) || self.has_project(&project_id) {
                continue;
            }
            if self.on_disk(&project_id).await? {
                continue;
            }
            let project = match self.client.project(&project_id).await {
                Ok(p) => p,
                Err(Error::Mods {
                    code: "mods_source_missing",
                    ..
                }) => {
                    self.issues.push(
                        ModIssue::new(WarningLevel::Error, "dependency_unavailable")
                            .with("mod", parent)
                            .with("dependency", project_id),
                    );
                    continue;
                }
                Err(e) => return Err(e),
            };
            let want = match &dep.target.version {
                Some(v) => Want::Exact(v),
                None => Want::Latest,
            };
            let Some(v) = self.choose(&project, want).await? else {
                self.issues.push(
                    ModIssue::new(WarningLevel::Error, "dependency_unavailable")
                        .with("mod", parent)
                        .with("dependency", project.title.clone()),
                );
                continue;
            };
            let more = self.add(&project, v, true).await?;
            self.issues.push(
                ModIssue::new(WarningLevel::Info, "dependency_added")
                    .with("mod", parent)
                    .with("dependency", project.title.clone()),
            );
            queue.extend(more.into_iter().map(|d| (project.title.clone(), d)));
        }
        Ok(())
    }

    async fn apply(&mut self, change: &ModChange) -> Result<()> {
        match change {
            ModChange::Install { r#ref } => {
                if r#ref.source.as_str() != modrinth::SOURCE {
                    return Err(Error::Unsupported("mods.source"));
                }
                let project = self.client.project(&r#ref.project).await?;
                if self.has_project(&project.id) {
                    return Err(mods_err("mods_already_installed", project.title));
                }
                let want = match &r#ref.version {
                    Some(v) => Want::Exact(v),
                    None => Want::Latest,
                };
                if let Some(v) = self.choose(&project, want).await? {
                    let deps = self.add(&project, v, true).await?;
                    self.install_dependencies(&project.title, deps).await?;
                }
            }
            ModChange::Update { key, to } => {
                if key.source.as_str() != modrinth::SOURCE {
                    return Err(Error::Unsupported("mods.update"));
                }
                let i = self.find(key)?;
                let current = self.result[i].r#ref.version.clone();
                let enabled = self.result[i].enabled;
                let project = self.client.project(&key.project).await?;
                let want = match to {
                    Some(v) => Want::Exact(v),
                    None => Want::Latest,
                };
                let Some(v) = self.choose(&project, want).await? else {
                    return Ok(());
                };
                if Some(&v.id) == current.as_ref() {
                    return Ok(());
                }
                self.remove_at(i);
                let deps = self.add(&project, v, enabled).await?;
                self.install_dependencies(&project.title, deps).await?;
            }
            ModChange::Remove { key } => {
                let i = self.find(key)?;
                self.remove_at(i);
            }
            ModChange::SetEnabled { key, enabled } => {
                let i = self.find(key)?;
                let m = &mut self.result[i];
                if m.enabled == *enabled {
                    return Ok(());
                }
                for f in &mut m.files {
                    let to = if *enabled {
                        f.path.strip_suffix(DISABLED).unwrap_or(&f.path).to_string()
                    } else {
                        format!("{}{DISABLED}", f.path)
                    };
                    self.ops.push(FileOp::Rename {
                        from: f.path.clone(),
                        to: to.clone(),
                    });
                    f.path = to;
                }
                m.enabled = *enabled;
            }
        }
        Ok(())
    }
}

impl ModPlatform for MinecraftMods {
    fn sources(&self) -> Vec<ModSourceId> {
        vec![modrinth::source_id(), ModSourceId::new(ModSourceId::LOCAL)]
    }

    fn installed(&self, ctx: &ModContext) -> Result<Vec<InstalledMod>> {
        match McLoader::of(ctx) {
            Some(loader) => scan(ctx, loader),
            None => Ok(Vec::new()),
        }
    }

    fn versions(&self, ctx: &ModContext, key: &ModKey) -> Result<Vec<ModVersion>> {
        let Some(loader) = McLoader::of(ctx) else {
            return Ok(Vec::new());
        };
        if key.source.as_str() != modrinth::SOURCE {
            return Ok(Vec::new());
        }
        let client = self.client()?;
        let gv = ctx.manifest.version.game.clone();
        let list = modrinth::block_on(async { client.versions(&key.project, loader.modrinth_loaders(), gv.as_deref()).await })?;
        Ok(list.iter().map(|v| modrinth::to_mod_version(v, loader.dir())).collect())
    }

    fn search(&self, ctx: &ModContext, query: &ModSearch) -> Result<ModSearchPage> {
        let loader = McLoader::of(ctx).ok_or_else(no_loader)?;
        let client = self.client()?;
        let q = SearchQuery {
            query: query.query.trim().to_string(),
            project_type: loader.project_type().into(),
            loaders: loader.modrinth_loaders().iter().map(|s| s.to_string()).collect(),
            game_version: ctx.manifest.version.game.clone(),
            server_usable_only: true,
            offset: query.offset,
            limit: if query.limit == 0 {
                20
            } else {
                query.limit.min(modrinth::MAX_PAGE)
            },
        };
        let page = modrinth::block_on(async { client.search(&q).await })?;
        let hits = page
            .hits
            .into_iter()
            .map(|h| {
                let evidence = modrinth::side_evidence(
                    &[],
                    &h.environment,
                    h.client_side.as_deref(),
                    h.server_side.as_deref(),
                    loader.is_plugin_platform(),
                );
                ModSearchHit {
                    r#ref: ModRef {
                        source: modrinth::source_id(),
                        project: h.project_id,
                        version: None,
                    },
                    title: h.title,
                    description: h.description,
                    author: h.author,
                    downloads: h.downloads,
                    icon_url: h.icon_url,
                    side: side::classify(&evidence),
                    installed: false,
                }
            })
            .collect();
        Ok(ModSearchPage {
            hits,
            total: page.total_hits,
            offset: page.offset,
        })
    }

    fn plan(&self, ctx: &ModContext, installed: &[InstalledMod], changes: &[ModChange]) -> Result<ApplyPlan> {
        let loader = McLoader::of(ctx).ok_or_else(no_loader)?;
        let index_path = ctx.instance_root.join(loader.dir()).join(INDEX_FILE);
        let network = changes
            .iter()
            .any(|c| matches!(c, ModChange::Install { .. } | ModChange::Update { .. }));
        let client = if network {
            self.client()?
        } else {
            // Offline changes never call it; avoid building an HTTP client for them.
            Arc::new(Modrinth::new(Arc::new(NoNetwork)))
        };
        let mut p = Planner {
            ctx,
            loader,
            client,
            result: installed.to_vec(),
            index: load_index(&index_path),
            index_changed: false,
            ops: Vec::new(),
            issues: Vec::new(),
            on_disk_projects: None,
        };
        modrinth::block_on(async {
            for c in changes {
                p.apply(c).await?;
            }
            Ok::<_, Error>(())
        })?;
        if p.index_changed && !p.ops.is_empty() {
            let mut index = p.index.clone();
            index.mods.sort_by(|a, b| a.file.cmp(&b.file));
            let json = serde_json::to_string_pretty(&index).expect("index serializes");
            p.ops.push(FileOp::WriteText {
                path: format!("{}/{INDEX_FILE}", loader.dir()),
                contents: json + "\n",
            });
        }
        Ok(ApplyPlan {
            ops: p.ops,
            result: p.result,
            issues: p.issues,
        })
    }
}

/// Fetcher for plans that must not touch the network.
struct NoNetwork;

impl crate::net::Fetcher for NoNetwork {
    fn get_bytes<'a>(&'a self, url: &'a str) -> crate::net::BoxFuture<'a, std::result::Result<Vec<u8>, crate::net::NetError>> {
        Box::pin(async move {
            Err(crate::net::NetError::Request {
                url: url.into(),
                message: "no network for this change".into(),
            })
        })
    }
    fn download<'a>(
        &'a self,
        url: &'a str,
        _dest: &'a Path,
        _progress: crate::net::Progress<'a>,
    ) -> crate::net::BoxFuture<'a, std::result::Result<u64, crate::net::NetError>> {
        Box::pin(async move {
            Err(crate::net::NetError::Request {
                url: url.into(),
                message: "no network for this change".into(),
            })
        })
    }
}

#[cfg(test)]
#[path = "mods_tests.rs"]
mod tests;
