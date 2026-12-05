//! Steam Workshop mods for a Project Zomboid server.
//!
//! How PZ server modding works (verified on Build 42.22.2):
//! * `<server>.ini` has three lists, `;`-separated:
//!   `WorkshopItems=` numeric Workshop ids the server downloads on start (and clients are told to download);
//!   `Mods=` Mod IDs to activate, **in load order**; `Map=` map folders, vanilla `Muldraugh, KY` last.
//! * One Workshop item can contain several mods: `content/108600/<wid>/mods/<Folder>/`.
//! * Build 42 layout: `mods/<Folder>/{common,42,42.13,...}/`; `mod.info` lives in the version folder
//!   (the game picks the highest version folder not newer than itself). Build 41 layout: `mod.info`
//!   directly in `mods/<Folder>/`.
//! * In multiplayer **every** enabled mod must also be present on the client (Lua checksums and assets
//!   are compared). Workshop mods are delivered to clients automatically on join; local mods and
//!   Java-patching mods (`javaJarFile=`, require a loader such as ZombieBuddy) are not.
//!
//! Everything here is pure: scanning reads the disk, everything else works on values.

use crate::version::{ModListStyle, PzVersion};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const VANILLA_MAP: &str = "Muldraugh, KY";

// ---------------------------------------------------------------------------------------------
// ini lists
// ---------------------------------------------------------------------------------------------

/// Split a `;`-separated ini list. Strips the optional B42 `\` prefix and surrounding whitespace.
/// Inner spaces are kept: real Mod IDs like `Authentic Z - Current` contain them.
pub fn parse_list(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(|s| s.trim())
        .map(|s| s.strip_prefix('\\').unwrap_or(s).trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn format_mod_list(ids: &[String], style: ModListStyle) -> String {
    ids.iter()
        .map(|id| match style {
            ModListStyle::Plain => id.clone(),
            ModListStyle::Backslash => format!("\\{id}"),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// Mod configuration of one server as stored in its ini.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModSet {
    pub workshop_items: Vec<u64>,
    /// Load order = list order.
    pub mods: Vec<String>,
    pub maps: Vec<String>,
}

impl ModSet {
    pub fn from_ini(ini: &crate::ini::IniDocument) -> (Self, Vec<String>) {
        let mut bad = Vec::new();
        let workshop_items = parse_list(ini.get("WorkshopItems").unwrap_or(""))
            .into_iter()
            .filter_map(|s| match s.parse::<u64>() {
                Ok(v) => Some(v),
                Err(_) => {
                    bad.push(s);
                    None
                }
            })
            .collect();
        let set = Self {
            workshop_items,
            mods: parse_list(ini.get("Mods").unwrap_or("")),
            maps: parse_list(ini.get("Map").unwrap_or("")),
        };
        (set, bad)
    }

    /// Plan writing this set into the ini. Style: keep the file's current style if it has one,
    /// otherwise derive it from the game version.
    pub fn plan_write(
        &self,
        ini: &crate::ini::IniDocument,
        version: Option<PzVersion>,
    ) -> crate::Result<crate::ini::ChangePlan> {
        let style = ini
            .get("Mods")
            .and_then(ModListStyle::detect)
            .or_else(|| version.map(ModListStyle::for_version))
            .unwrap_or(ModListStyle::Plain);
        for m in &self.mods {
            if m.contains(';') || m.contains('\\') {
                return Err(crate::Error::InvalidValue {
                    key: "Mods".into(),
                    msg: format!("invalid Mod ID {m:?}"),
                });
            }
        }
        let mods = format_mod_list(&self.mods, style);
        let items = self
            .workshop_items
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(";");
        let maps = self.maps.join(";");
        ini.plan_set(&[("WorkshopItems", &items), ("Mods", &mods), ("Map", &maps)])
    }
}

/// Accepts a Workshop URL (`...filedetails/?id=123`) or a bare id.
pub fn parse_workshop_ref(input: &str) -> Option<u64> {
    let s = input.trim();
    if let Ok(v) = s.parse() {
        return Some(v);
    }
    let idx = s.find("id=")?;
    let digits: String = s[idx + 3..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

// ---------------------------------------------------------------------------------------------
// mod.info
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub author: Option<String>,
    pub url: Option<String>,
    pub mod_version: Option<String>,
    /// `pzversion=` / `versionMin=`: lowest game version the author targets.
    pub min_game_version: Option<String>,
    pub max_game_version: Option<String>,
    pub require: Vec<String>,
    pub load_after: Vec<String>,
    pub load_before: Vec<String>,
    pub incompatible: Vec<String>,
    /// `javaJarFile=`: the mod patches game Java code and needs a Java mod loader on server and clients.
    pub java_jar: Option<String>,
}

fn split_refs(v: &str) -> Vec<String> {
    v.split([',', ';'])
        .map(|s| s.trim())
        .map(|s| s.strip_prefix('\\').unwrap_or(s).trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

impl ModInfo {
    pub fn parse(text: &str) -> crate::Result<Self> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut m = ModInfo::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            let opt = || {
                if v.is_empty() {
                    None
                } else {
                    Some(v.to_string())
                }
            };
            match k.trim().to_ascii_lowercase().as_str() {
                "id" => m.id = v.to_string(),
                "name" => m.name = v.to_string(),
                "description" => m.description = opt(),
                "author" | "authors" => m.author = opt(),
                "url" => m.url = opt(),
                "modversion" => m.mod_version = opt(),
                "pzversion" | "versionmin" => {
                    m.min_game_version = m.min_game_version.take().or_else(opt)
                }
                "versionmax" => m.max_game_version = opt(),
                "require" => m.require.extend(split_refs(v)),
                "loadmodafter" => m.load_after.extend(split_refs(v)),
                "loadmodbefore" => m.load_before.extend(split_refs(v)),
                "incompatible" => m.incompatible.extend(split_refs(v)),
                "javajarfile" => m.java_jar = opt(),
                _ => {}
            }
        }
        if m.id.is_empty() {
            return Err(crate::Error::parse("mod.info", "missing id="));
        }
        if m.name.is_empty() {
            m.name = m.id.clone();
        }
        Ok(m)
    }
}

// ---------------------------------------------------------------------------------------------
// Installed mods on disk
// ---------------------------------------------------------------------------------------------

/// Who must have the mod. PZ multiplayer loads every enabled mod on clients too, so a PZ mod is
/// always [`Side::Both`]; what differs is whether clients get it automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Server,
    Client,
    Both,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientDelivery {
    /// Steam downloads it for the player when joining.
    Automatic,
    /// Players must install something themselves (local mod, Java loader).
    Manual,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModOrigin {
    Workshop(u64),
    /// `<install>/mods` or `<cachedir>/mods`.
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledMod {
    pub info: ModInfo,
    pub origin: ModOrigin,
    /// `mods/<Folder>` directory.
    pub folder: PathBuf,
    /// Directory holding the selected `mod.info` (version folder on B42).
    pub info_dir: PathBuf,
    /// Map folder names found under `media/maps` (candidates for `Map=`).
    pub maps: Vec<String>,
    pub has_lua: LuaScopes,
    pub side: Side,
    pub client_delivery: ClientDelivery,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LuaScopes {
    pub client: bool,
    pub server: bool,
    pub shared: bool,
}

/// Version folders of a B42 mod (`42`, `42.13`, ...) sorted ascending, ignoring `common`.
fn version_dirs(folder: &Path) -> Vec<(PzVersion, PathBuf)> {
    let mut v: Vec<(PzVersion, PathBuf)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with(|c: char| c.is_ascii_digit()) {
                return None;
            }
            PzVersion::parse(&name).map(|ver| (ver, e.path()))
        })
        .collect();
    v.sort_by_key(|a| a.0);
    v
}

/// Pick the directory whose `mod.info` the given game version would load.
pub fn select_info_dir(folder: &Path, game: Option<PzVersion>) -> Option<PathBuf> {
    let b41 = game.map(|g| g.is_b41()).unwrap_or(false);
    if b41 {
        return folder
            .join("mod.info")
            .is_file()
            .then(|| folder.to_path_buf());
    }
    let candidates: Vec<_> = version_dirs(folder)
        .into_iter()
        .filter(|(v, p)| v.major >= 42 && p.join("mod.info").is_file())
        .collect();
    let chosen = match game {
        Some(g) => candidates
            .iter()
            .rev()
            .find(|(v, _)| *v <= g)
            .or_else(|| candidates.first()),
        None => candidates.last(),
    };
    if let Some((_, p)) = chosen {
        return Some(p.clone());
    }
    if folder.join("common").join("mod.info").is_file() {
        return Some(folder.join("common"));
    }
    folder
        .join("mod.info")
        .is_file()
        .then(|| folder.to_path_buf())
}

fn list_dirs(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    v.sort();
    v
}

fn scan_media(roots: &[PathBuf]) -> (Vec<String>, LuaScopes) {
    let mut maps = BTreeSet::new();
    let mut lua = LuaScopes::default();
    for r in roots {
        let media = r.join("media");
        for m in list_dirs(&media.join("maps")) {
            maps.insert(m);
        }
        lua.client |= media.join("lua").join("client").is_dir();
        lua.server |= media.join("lua").join("server").is_dir();
        lua.shared |= media.join("lua").join("shared").is_dir();
    }
    (maps.into_iter().collect(), lua)
}

fn classify(info: &ModInfo, origin: ModOrigin) -> (Side, ClientDelivery) {
    let delivery = if info.java_jar.is_some() {
        ClientDelivery::Manual
    } else {
        match origin {
            ModOrigin::Workshop(_) => ClientDelivery::Automatic,
            ModOrigin::Local => ClientDelivery::Manual,
        }
    };
    (Side::Both, delivery)
}

fn load_folder(
    folder: &Path,
    origin: ModOrigin,
    game: Option<PzVersion>,
) -> Option<crate::Result<InstalledMod>> {
    let info_dir = select_info_dir(folder, game)?;
    let text = match std::fs::read_to_string(info_dir.join("mod.info")) {
        Ok(t) => t,
        Err(e) => return Some(Err(crate::Error::io(info_dir.join("mod.info"), e))),
    };
    let info = match ModInfo::parse(&text) {
        Ok(i) => i,
        Err(e) => return Some(Err(e)),
    };
    let mut roots = vec![info_dir.clone()];
    if folder.join("common").is_dir() && info_dir != folder.join("common") {
        roots.push(folder.join("common"));
    }
    let (maps, has_lua) = scan_media(&roots);
    let (side, client_delivery) = classify(&info, origin);
    Some(Ok(InstalledMod {
        info,
        origin,
        folder: folder.to_path_buf(),
        info_dir,
        maps,
        has_lua,
        side,
        client_delivery,
    }))
}

/// Result of scanning disk for installed mods.
#[derive(Debug, Default)]
pub struct ModCatalog {
    pub mods: Vec<InstalledMod>,
    /// Workshop item ids that have a folder on disk.
    pub downloaded_items: BTreeSet<u64>,
    /// Folders whose mod.info could not be read/parsed.
    pub broken: Vec<(PathBuf, String)>,
}

impl ModCatalog {
    /// Scan `<install>/steamapps/workshop/content/108600` plus optional local mod folders.
    pub fn scan(
        workshop_content: &Path,
        local_mod_dirs: &[PathBuf],
        game: Option<PzVersion>,
    ) -> Self {
        let mut cat = ModCatalog::default();
        for item in list_dirs(workshop_content) {
            let Ok(wid) = item.parse::<u64>() else {
                continue;
            };
            cat.downloaded_items.insert(wid);
            let mods_dir = workshop_content.join(&item).join("mods");
            for f in list_dirs(&mods_dir) {
                cat.push(
                    load_folder(&mods_dir.join(&f), ModOrigin::Workshop(wid), game),
                    &mods_dir.join(&f),
                );
            }
        }
        for dir in local_mod_dirs {
            for f in list_dirs(dir) {
                cat.push(
                    load_folder(&dir.join(&f), ModOrigin::Local, game),
                    &dir.join(&f),
                );
            }
        }
        cat
    }

    fn push(&mut self, r: Option<crate::Result<InstalledMod>>, folder: &Path) {
        match r {
            Some(Ok(m)) => self.mods.push(m),
            Some(Err(e)) => self.broken.push((folder.to_path_buf(), e.to_string())),
            None => {}
        }
    }

    pub fn by_id(&self) -> HashMap<&str, Vec<&InstalledMod>> {
        let mut m: HashMap<&str, Vec<&InstalledMod>> = HashMap::new();
        for x in &self.mods {
            m.entry(x.info.id.as_str()).or_default().push(x);
        }
        m
    }

    pub fn mods_in_item(&self, wid: u64) -> Vec<&InstalledMod> {
        self.mods
            .iter()
            .filter(|m| m.origin == ModOrigin::Workshop(wid))
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Every issue carries a stable code (used as localization key `pz.mods.<code>`) and parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum ModIssue {
    /// Workshop item listed but not downloaded yet; the server downloads it on next start.
    ItemNotDownloaded {
        item: u64,
    },
    /// Mod ID enabled but not found in any downloaded item or local folder.
    ModNotFound {
        mod_id: String,
    },
    /// Mod comes from a Workshop item missing in `WorkshopItems=`: clients will not get it.
    ItemNotListed {
        mod_id: String,
        item: u64,
    },
    /// Workshop item listed but none of its mods is enabled (wasted download for every player).
    ItemUnused {
        item: u64,
    },
    MissingDependency {
        mod_id: String,
        requires: String,
    },
    /// Dependency is present but enabled after the mod that needs it.
    LoadOrder {
        mod_id: String,
        must_load_after: String,
    },
    Incompatible {
        mod_id: String,
        other: String,
    },
    DuplicateMod {
        mod_id: String,
    },
    /// Same Mod ID provided by several installed folders; the game picks one, which may be the wrong one.
    AmbiguousModId {
        mod_id: String,
        sources: Vec<String>,
    },
    /// Author declares a newer game version than the server runs.
    NeedsNewerGame {
        mod_id: String,
        required: String,
        game: String,
    },
    /// Mod patches Java code: every player must install the Java loader manually.
    JavaModClientManual {
        mod_id: String,
    },
    /// Mod is local (not Workshop): every player must install it manually.
    LocalModClientManual {
        mod_id: String,
    },
    /// Enabled mod contains a map that is not in `Map=`.
    MapNotListed {
        mod_id: String,
        map: String,
    },
    /// `Map=` does not end with the vanilla map.
    VanillaMapNotLast,
    /// Map listed in `Map=` that no enabled mod provides.
    UnknownMap {
        map: String,
    },
    /// `WorkshopItems=` entry that is not a number.
    InvalidWorkshopId {
        value: String,
    },
    BrokenModInfo {
        folder: String,
        error: String,
    },
}

impl ModIssue {
    pub fn severity(&self) -> Severity {
        use ModIssue::*;
        match self {
            ItemNotDownloaded { .. }
            | ItemUnused { .. }
            | JavaModClientManual { .. }
            | LocalModClientManual { .. } => Severity::Info,
            LoadOrder { .. }
            | DuplicateMod { .. }
            | AmbiguousModId { .. }
            | NeedsNewerGame { .. }
            | MapNotListed { .. }
            | VanillaMapNotLast
            | UnknownMap { .. }
            | BrokenModInfo { .. } => Severity::Warning,
            ModNotFound { .. }
            | ItemNotListed { .. }
            | MissingDependency { .. }
            | Incompatible { .. }
            | InvalidWorkshopId { .. } => Severity::Error,
        }
    }
}

pub fn validate(set: &ModSet, cat: &ModCatalog, game: Option<PzVersion>) -> Vec<ModIssue> {
    let mut issues = Vec::new();
    let by_id = cat.by_id();
    let listed_items: HashSet<u64> = set.workshop_items.iter().copied().collect();
    let enabled: HashSet<&str> = set.mods.iter().map(String::as_str).collect();
    let pos: HashMap<&str, usize> = set
        .mods
        .iter()
        .enumerate()
        .rev()
        .map(|(i, m)| (m.as_str(), i))
        .collect();

    for (folder, error) in &cat.broken {
        issues.push(ModIssue::BrokenModInfo {
            folder: folder.display().to_string(),
            error: error.clone(),
        });
    }
    for &wid in &set.workshop_items {
        if !cat.downloaded_items.contains(&wid) {
            issues.push(ModIssue::ItemNotDownloaded { item: wid });
        } else if cat
            .mods_in_item(wid)
            .iter()
            .all(|m| !enabled.contains(m.info.id.as_str()))
        {
            issues.push(ModIssue::ItemUnused { item: wid });
        }
    }
    let any_not_downloaded = set
        .workshop_items
        .iter()
        .any(|w| !cat.downloaded_items.contains(w));

    let mut seen = HashSet::new();
    for (i, id) in set.mods.iter().enumerate() {
        if !seen.insert(id.as_str()) {
            issues.push(ModIssue::DuplicateMod { mod_id: id.clone() });
            continue;
        }
        let Some(cands) = by_id.get(id.as_str()) else {
            // Cannot judge while listed items are still to be downloaded.
            if !any_not_downloaded {
                issues.push(ModIssue::ModNotFound { mod_id: id.clone() });
            }
            continue;
        };
        // Prefer a candidate from a listed Workshop item, then local.
        let m = cands
            .iter()
            .find(|m| matches!(m.origin, ModOrigin::Workshop(w) if listed_items.contains(&w)))
            .or_else(|| cands.iter().find(|m| m.origin == ModOrigin::Local))
            .copied()
            .unwrap_or(cands[0]);
        if cands.len() > 1 {
            let sources = cands
                .iter()
                .map(|c| match c.origin {
                    ModOrigin::Workshop(w) => w.to_string(),
                    ModOrigin::Local => c.folder.display().to_string(),
                })
                .collect();
            issues.push(ModIssue::AmbiguousModId {
                mod_id: id.clone(),
                sources,
            });
        }
        match m.origin {
            ModOrigin::Workshop(w) if !listed_items.contains(&w) => {
                issues.push(ModIssue::ItemNotListed {
                    mod_id: id.clone(),
                    item: w,
                })
            }
            ModOrigin::Local => issues.push(ModIssue::LocalModClientManual { mod_id: id.clone() }),
            _ => {}
        }
        if m.info.java_jar.is_some() {
            issues.push(ModIssue::JavaModClientManual { mod_id: id.clone() });
        }
        for r in &m.info.require {
            match pos.get(r.as_str()) {
                None => issues.push(ModIssue::MissingDependency {
                    mod_id: id.clone(),
                    requires: r.clone(),
                }),
                Some(&p) if p > i => issues.push(ModIssue::LoadOrder {
                    mod_id: id.clone(),
                    must_load_after: r.clone(),
                }),
                _ => {}
            }
        }
        for a in &m.info.load_after {
            if let Some(&p) = pos.get(a.as_str()) {
                if p > i && !m.info.require.contains(a) {
                    issues.push(ModIssue::LoadOrder {
                        mod_id: id.clone(),
                        must_load_after: a.clone(),
                    });
                }
            }
        }
        for b in &m.info.load_before {
            if let Some(&p) = pos.get(b.as_str()) {
                if p < i {
                    issues.push(ModIssue::LoadOrder {
                        mod_id: b.clone(),
                        must_load_after: id.clone(),
                    });
                }
            }
        }
        for x in &m.info.incompatible {
            if enabled.contains(x.as_str()) && id < x {
                issues.push(ModIssue::Incompatible {
                    mod_id: id.clone(),
                    other: x.clone(),
                });
            }
        }
        if let (Some(g), Some(req)) = (
            game,
            m.info
                .min_game_version
                .as_deref()
                .and_then(PzVersion::parse),
        ) {
            if req > g {
                issues.push(ModIssue::NeedsNewerGame {
                    mod_id: id.clone(),
                    required: req.to_string(),
                    game: g.to_string(),
                });
            }
        }
        for map in &m.maps {
            if !set.maps.iter().any(|x| x == map) {
                issues.push(ModIssue::MapNotListed {
                    mod_id: id.clone(),
                    map: map.clone(),
                });
            }
        }
    }

    if !set.maps.is_empty() && set.maps.last().map(String::as_str) != Some(VANILLA_MAP) {
        issues.push(ModIssue::VanillaMapNotLast);
    }
    let provided: HashSet<&str> = set
        .mods
        .iter()
        .filter_map(|id| by_id.get(id.as_str()))
        .flat_map(|v| v.iter().flat_map(|m| m.maps.iter().map(String::as_str)))
        .collect();
    if !any_not_downloaded {
        for map in &set.maps {
            if map != VANILLA_MAP && !provided.contains(map.as_str()) {
                issues.push(ModIssue::UnknownMap { map: map.clone() });
            }
        }
    }
    issues
}

/// Reorder `mods` so that `require`/`loadModAfter`/`loadModBefore` constraints hold, changing as little
/// as possible (stable topological sort over the current order). Returns `Err(cycle members)` on a cycle.
pub fn suggest_load_order(mods: &[String], cat: &ModCatalog) -> Result<Vec<String>, Vec<String>> {
    let by_id = cat.by_id();
    let idx: BTreeMap<&str, usize> = mods
        .iter()
        .enumerate()
        .map(|(i, m)| (m.as_str(), i))
        .collect();
    let n = mods.len();
    let mut after: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n]; // after[i] = must come before i
    for (i, id) in mods.iter().enumerate() {
        let Some(m) = by_id.get(id.as_str()).and_then(|v| v.first()) else {
            continue;
        };
        for d in m.info.require.iter().chain(&m.info.load_after) {
            if let Some(&j) = idx.get(d.as_str()) {
                if j != i {
                    after[i].insert(j);
                }
            }
        }
        for d in &m.info.load_before {
            if let Some(&j) = idx.get(d.as_str()) {
                if j != i {
                    after[j].insert(i);
                }
            }
        }
    }
    let mut placed = vec![false; n];
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let next = (0..n).find(|&i| !placed[i] && after[i].iter().all(|&j| placed[j]));
        match next {
            Some(i) => {
                placed[i] = true;
                out.push(mods[i].clone());
            }
            None => {
                return Err((0..n)
                    .filter(|&i| !placed[i])
                    .map(|i| mods[i].clone())
                    .collect());
            }
        }
    }
    Ok(out)
}

/// Add every mod of a Workshop item (or the chosen ones) to the set, keeping order valid.
pub fn add_item(set: &ModSet, wid: u64, mod_ids: &[String]) -> ModSet {
    let mut s = set.clone();
    if !s.workshop_items.contains(&wid) {
        s.workshop_items.push(wid);
    }
    for m in mod_ids {
        if !s.mods.contains(m) {
            s.mods.push(m.clone());
        }
    }
    s
}

/// Remove a Workshop item and its mods (those not provided by another listed item).
pub fn remove_item(set: &ModSet, wid: u64, cat: &ModCatalog) -> ModSet {
    let mut s = set.clone();
    s.workshop_items.retain(|w| *w != wid);
    let still: HashSet<String> = s
        .workshop_items
        .iter()
        .flat_map(|w| cat.mods_in_item(*w))
        .map(|m| m.info.id.clone())
        .collect();
    let gone: HashSet<String> = cat
        .mods_in_item(wid)
        .into_iter()
        .map(|m| m.info.id.clone())
        .filter(|id| !still.contains(id))
        .collect();
    let gone_maps: HashSet<String> = cat
        .mods_in_item(wid)
        .into_iter()
        .filter(|m| gone.contains(&m.info.id))
        .flat_map(|m| m.maps.clone())
        .collect();
    s.mods.retain(|m| !gone.contains(m));
    s.maps.retain(|m| !gone_maps.contains(m));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ini::IniDocument;

    #[test]
    fn list_parsing() {
        assert_eq!(parse_list("\\A;\\B; C ;;"), vec!["A", "B", "C"]);
        assert_eq!(
            parse_list("Authentic Z - Current;AuthenticZLite"),
            vec!["Authentic Z - Current", "AuthenticZLite"]
        );
        assert!(parse_list("").is_empty());
        assert_eq!(
            format_mod_list(&["A".into(), "B".into()], ModListStyle::Backslash),
            "\\A;\\B"
        );
    }

    #[test]
    fn workshop_refs() {
        assert_eq!(parse_workshop_ref("3619862853"), Some(3619862853));
        assert_eq!(
            parse_workshop_ref(
                "https://steamcommunity.com/sharedfiles/filedetails/?id=3619862853&searchtext="
            ),
            Some(3619862853)
        );
        assert_eq!(parse_workshop_ref("nope"), None);
    }

    #[test]
    fn mod_info_parsing() {
        let t = "name=Belt Physics\r\nid=BlackDivisionGearPhysics\r\nrequire=\\BlackDivisionGear,\\ZombieBuddy\r\nloadModAfter=\\ZombieBuddy,\\BlackDivisionGear\r\npzversion=42.21\r\njavaJarFile=media/java/client/x.jar\r\n";
        let m = ModInfo::parse(t).unwrap();
        assert_eq!(m.id, "BlackDivisionGearPhysics");
        assert_eq!(m.require, vec!["BlackDivisionGear", "ZombieBuddy"]);
        assert_eq!(m.load_after, vec!["ZombieBuddy", "BlackDivisionGear"]);
        assert_eq!(m.min_game_version.as_deref(), Some("42.21"));
        assert!(m.java_jar.is_some());
        assert!(ModInfo::parse("name=x").is_err());
        // B41 style require
        assert_eq!(
            ModInfo::parse("id=a\nrequire=B,C").unwrap().require,
            vec!["B", "C"]
        );
    }

    #[test]
    fn plan_write_keeps_style() {
        let ini = IniDocument::parse("Mods=\\A\nWorkshopItems=1\nMap=Muldraugh, KY\n");
        let set = ModSet {
            workshop_items: vec![1, 2],
            mods: vec!["A".into(), "B".into()],
            maps: vec![VANILLA_MAP.into()],
        };
        let p = set
            .plan_write(&ini, Some(PzVersion::new(42, 22, 0)))
            .unwrap();
        assert!(p.new_content.contains("Mods=\\A;\\B\n"));
        assert!(p.new_content.contains("WorkshopItems=1;2\n"));
        let empty = IniDocument::parse("Mods=\nWorkshopItems=\n");
        let p = set
            .plan_write(&empty, Some(PzVersion::new(42, 13, 0)))
            .unwrap();
        assert!(p.new_content.contains("Mods=\\A;\\B"));
        let p = set
            .plan_write(&empty, Some(PzVersion::new(42, 22, 2)))
            .unwrap();
        assert!(p.new_content.contains("Mods=A;B"));
    }

    fn fake(id: &str, wid: u64, f: impl FnOnce(&mut ModInfo)) -> InstalledMod {
        let mut info = ModInfo {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        };
        f(&mut info);
        let (side, client_delivery) = classify(&info, ModOrigin::Workshop(wid));
        InstalledMod {
            info,
            origin: ModOrigin::Workshop(wid),
            folder: PathBuf::from(id),
            info_dir: PathBuf::from(id),
            maps: vec![],
            has_lua: LuaScopes::default(),
            side,
            client_delivery,
        }
    }

    #[test]
    fn validation_and_order() {
        let mut cat = ModCatalog::default();
        cat.downloaded_items.extend([1, 2, 3]);
        cat.mods.push(fake("ZombieBuddy", 1, |_| {}));
        cat.mods.push(fake("Gear", 2, |_| {}));
        cat.mods.push(fake("GearPhysics", 2, |i| {
            i.require = vec!["Gear".into(), "ZombieBuddy".into()];
            i.java_jar = Some("x.jar".into());
        }));
        cat.mods.push(fake("Unused", 3, |_| {}));
        let set = ModSet {
            workshop_items: vec![2, 3],
            mods: vec![
                "GearPhysics".into(),
                "Gear".into(),
                "ZombieBuddy".into(),
                "Ghost".into(),
            ],
            maps: vec![VANILLA_MAP.into()],
        };
        let issues = validate(&set, &cat, Some(PzVersion::new(42, 22, 2)));
        assert!(issues.contains(&ModIssue::LoadOrder {
            mod_id: "GearPhysics".into(),
            must_load_after: "Gear".into()
        }));
        assert!(issues.contains(&ModIssue::ItemNotListed {
            mod_id: "ZombieBuddy".into(),
            item: 1
        }));
        assert!(issues.contains(&ModIssue::JavaModClientManual {
            mod_id: "GearPhysics".into()
        }));
        assert!(issues.contains(&ModIssue::ModNotFound {
            mod_id: "Ghost".into()
        }));
        assert!(issues.contains(&ModIssue::ItemUnused { item: 3 }));

        let order = suggest_load_order(&set.mods, &cat).unwrap();
        assert_eq!(order, vec!["Gear", "ZombieBuddy", "GearPhysics", "Ghost"]);

        let removed = remove_item(&set, 2, &cat);
        assert_eq!(removed.mods, vec!["ZombieBuddy", "Ghost"]);
    }

    #[test]
    fn cycle_detected() {
        let mut cat = ModCatalog::default();
        cat.mods
            .push(fake("A", 1, |i| i.load_after = vec!["B".into()]));
        cat.mods
            .push(fake("B", 1, |i| i.load_after = vec!["A".into()]));
        assert!(suggest_load_order(&["A".into(), "B".into()], &cat).is_err());
    }
}
