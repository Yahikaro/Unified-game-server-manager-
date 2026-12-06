//! `ugsm_core::adapter::ModPlatform` for Project Zomboid: Steam Workshop and local mods.
//!
//! The pure game logic (ini lists, `mod.info`, validation, load order) is in [`crate::mods`];
//! this module maps it onto the core's mod model.
//!
//! ## Keys
//! * Workshop mod: source `steam-workshop`, project `<item id>/<Mod ID>`. One Workshop item can hold
//!   several mods, which are enabled separately, so the item id alone is not enough; the item id
//!   in the key lets a collection reproduce the mod on another server.
//! * Install request: project `<item id>`, a Workshop URL, or `<item id>/<Mod ID>`.
//! * Local mod (`<install>/mods`, `<data>/mods`): source `local`, project `<Mod ID>`.
//! * A Mod ID in `Mods=` that no downloaded item provides: source `steam-workshop`, project
//!   `<Mod ID>` (item unknown).
//!
//! ## What a change does
//! Only `<data>/Server/<name>.ini` is written (`WorkshopItems=`, `Mods=`, `Map=`), as one
//! `WriteText` op the core applies with backup and rollback. The server downloads Workshop items
//! itself on its next start; clients get them from Steam when they join. To know which Mod IDs an
//! item contains, a not-yet-downloaded item is fetched with SteamCMD into the shared mod cache
//! (`<cache>/steam-workshop`), never into the server folder.

use crate::ProjectZomboid;
use crate::core_adapter::{data_layout, err, ini_rel_path, install_layout};
use crate::ini::IniDocument;
use crate::mods::{self as pz, ModCatalog, ModOrigin, ModSet, VANILLA_MAP};
use crate::version::PzVersion;
use crate::workshop;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use ugsm_core::adapter::{ModContext, ModPlatform};
use ugsm_core::mods::model::*;
use ugsm_core::mods::side;

pub const SOURCE_WORKSHOP: &str = "steam-workshop";
pub const SOURCE_LOCAL: &str = ModSourceId::LOCAL;
/// Folder in the shared mod cache used as SteamCMD's install dir for Workshop downloads.
pub const CACHE_SUBDIR: &str = "steam-workshop";

/// Everything known about one server's mods.
pub(crate) struct ModState {
    pub ini_rel: PathBuf,
    pub ini_exists: bool,
    pub ini: IniDocument,
    pub set: ModSet,
    pub bad_items: Vec<String>,
    pub catalog: ModCatalog,
    /// Items present in the server's own Workshop folder (the rest come from the cache).
    pub on_server: BTreeSet<u64>,
    /// `timeupdated` of each item on disk (server acf first, then cache acf).
    pub item_time: HashMap<u64, u64>,
    pub game: Option<PzVersion>,
}

fn read_acf(path: &Path) -> HashMap<u64, u64> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| crate::vdf::workshop_items_from_acf(&t).ok())
        .map(|v| v.into_iter().map(|i| (i.id, i.time_updated)).collect())
        .unwrap_or_default()
}

fn cache_root(ctx: &ModContext) -> PathBuf {
    ctx.cache_dir.join(CACHE_SUBDIR)
}

/// Scan the server: ini lists, the server's Workshop folder, the Workshop cache, local mod folders.
pub(crate) fn load_state(ctx: &ModContext) -> ugsm_core::Result<ModState> {
    load_state_at(&ctx.instance_root, &ctx.manifest, Some(&cache_root(ctx)))
}

/// [`load_state`] without a mod context. `cache` = UGSM's Workshop cache, if known.
pub(crate) fn load_state_at(
    root: &Path,
    m: &ugsm_core::instance::InstanceManifest,
    cache: Option<&Path>,
) -> ugsm_core::Result<ModState> {
    let install = install_layout(root);
    let data = data_layout(m, root)?;
    let ini_rel = ini_rel_path(m)?;
    let ini_path = root.join(&ini_rel);
    let (text, ini_exists) = match std::fs::read_to_string(&ini_path) {
        Ok(t) => (t, true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), false),
        Err(e) => return Err(ugsm_core::Error::io(ini_path, e)),
    };
    let ini = IniDocument::parse(&text);
    let (set, bad_items) = ModSet::from_ini(&ini);
    let game = crate::core_adapter::installed_version(m, root);
    let local_dirs = vec![install.local_mods(), data.local_mods()];
    let mut catalog = ModCatalog::scan(&install.workshop_content(), &local_dirs, game);
    let on_server = catalog.downloaded_items.clone();
    // Items only in the cache: UGSM downloaded them to read their contents; the server has not yet.
    let cached = match cache {
        Some(c) => ModCatalog::scan(&workshop::content_dir(c), &[], game),
        None => ModCatalog::default(),
    };
    for wid in cached.downloaded_items {
        if on_server.contains(&wid) {
            continue;
        }
        catalog.downloaded_items.insert(wid);
        catalog
            .mods
            .extend(cached.mods.iter().filter(|x| x.origin == ModOrigin::Workshop(wid)).cloned());
    }
    catalog.broken.extend(cached.broken);
    let mut item_time = cache.map(|c| read_acf(&workshop::acf_path(c))).unwrap_or_default();
    item_time.extend(read_acf(&install.workshop_acf()));
    Ok(ModState {
        ini_rel,
        ini_exists,
        ini,
        set,
        bad_items,
        catalog,
        on_server,
        item_time,
        game,
    })
}

impl ModState {
    /// The installed copy the game would use for `mod_id`, like [`pz::validate`] picks it.
    fn pick<'a>(&'a self, mod_id: &str, set: &ModSet) -> Option<&'a pz::InstalledMod> {
        let cands: Vec<&pz::InstalledMod> = self.catalog.mods.iter().filter(|m| m.info.id == mod_id).collect();
        cands
            .iter()
            .find(|m| matches!(m.origin, ModOrigin::Workshop(w) if set.workshop_items.contains(&w)))
            .or_else(|| cands.iter().find(|m| m.origin == ModOrigin::Local))
            .or_else(|| cands.first())
            .copied()
    }

    fn key_of(&self, mod_id: &str, set: &ModSet) -> ModKey {
        match self.pick(mod_id, set) {
            Some(m) => key_for(m),
            None => ModKey {
                source: ModSourceId::new(SOURCE_WORKSHOP),
                project: mod_id.to_string(),
            },
        }
    }

    /// Core view of `set`: enabled mods in load order, then disabled mods of listed items and
    /// local mods.
    pub(crate) fn to_core(&self, set: &ModSet) -> Vec<InstalledMod> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for id in &set.mods {
            if !seen.insert(id.clone()) {
                // Keep duplicates visible: the core reports them.
                if let Some(m) = self.pick(id, set) {
                    out.push(self.core_mod(m, set, true));
                }
                continue;
            }
            match self.pick(id, set) {
                Some(m) => out.push(self.core_mod(m, set, true)),
                None => out.push(InstalledMod {
                    r#ref: ModRef {
                        source: ModSourceId::new(SOURCE_WORKSHOP),
                        project: id.clone(),
                        version: None,
                    },
                    display_name: id.clone(),
                    version_label: None,
                    files: Vec::new(),
                    side: Side::Both,
                    client_delivery: ClientDelivery::Unknown,
                    enabled: true,
                    deps: Vec::new(),
                    origin: Origin::FoundOnDisk,
                    load_after: Vec::new(),
                    load_before: Vec::new(),
                }),
            }
        }
        let mut disabled: Vec<&pz::InstalledMod> = self
            .catalog
            .mods
            .iter()
            .filter(|m| !set.mods.contains(&m.info.id))
            .filter(|m| match m.origin {
                ModOrigin::Workshop(w) => set.workshop_items.contains(&w),
                ModOrigin::Local => true,
            })
            .collect();
        disabled.sort_by_key(|m| m.info.name.to_lowercase());
        let mut seen_keys = BTreeSet::new();
        for m in disabled {
            if seen_keys.insert(key_for(m)) {
                out.push(self.core_mod(m, set, false));
            }
        }
        out
    }

    fn core_mod(&self, m: &pz::InstalledMod, set: &ModSet, enabled: bool) -> InstalledMod {
        let key = key_for(m);
        let version = match m.origin {
            ModOrigin::Workshop(w) => self.item_time.get(&w).map(u64::to_string),
            ModOrigin::Local => None,
        };
        // PZ multiplayer needs every enabled mod on clients too: always Both.
        let side = side::classify(&SideEvidence {
            game_requires_client_copy: true,
            ..Default::default()
        });
        let auto = matches!(m.origin, ModOrigin::Workshop(_)) && m.info.java_jar.is_none();
        let dep = |id: &String, kind| Dependency {
            target: {
                let k = self.key_of(id, set);
                ModRef {
                    source: k.source,
                    project: k.project,
                    version: None,
                }
            },
            kind,
        };
        let mut deps: Vec<Dependency> = m.info.require.iter().map(|d| dep(d, DependencyKind::Required)).collect();
        deps.extend(m.info.incompatible.iter().map(|d| dep(d, DependencyKind::Incompatible)));
        let hint = |ids: &[String]| ids.iter().map(|i| self.key_of(i, set).project).collect();
        InstalledMod {
            r#ref: ModRef {
                source: key.source,
                project: key.project,
                version,
            },
            display_name: m.info.name.clone(),
            version_label: m.info.mod_version.clone(),
            files: Vec::new(),
            side,
            client_delivery: side::client_delivery(side, auto),
            enabled,
            deps,
            origin: Origin::FoundOnDisk,
            load_after: hint(&m.info.load_after),
            load_before: hint(&m.info.load_before),
        }
    }
}

pub(crate) fn key_for(m: &pz::InstalledMod) -> ModKey {
    match m.origin {
        ModOrigin::Workshop(w) => ModKey {
            source: ModSourceId::new(SOURCE_WORKSHOP),
            project: format!("{w}/{}", m.info.id),
        },
        ModOrigin::Local => ModKey {
            source: ModSourceId::new(SOURCE_LOCAL),
            project: m.info.id.clone(),
        },
    }
}

/// What a key or install request points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Item {
        item: u64,
        mod_id: Option<String>,
    },
    Local {
        mod_id: String,
    },
    /// Mod ID without a known Workshop item.
    ModId {
        mod_id: String,
    },
}

pub(crate) fn parse_target(source: &str, project: &str) -> Option<Target> {
    let p = project.trim();
    if p.is_empty() {
        return None;
    }
    match source {
        SOURCE_LOCAL => Some(Target::Local { mod_id: p.to_string() }),
        SOURCE_WORKSHOP => {
            if let Some((a, b)) = p.split_once('/')
                && let Ok(item) = a.parse::<u64>()
                && !b.is_empty()
            {
                return Some(Target::Item {
                    item,
                    mod_id: Some(b.to_string()),
                });
            }
            if let Some(item) = pz::parse_workshop_ref(p) {
                return Some(Target::Item { item, mod_id: None });
            }
            Some(Target::ModId { mod_id: p.to_string() })
        }
        _ => None,
    }
}

fn issue(level: WarningLevel, code: &str) -> ModIssue {
    ModIssue::new(level, &format!("pz.{code}"))
}

/// PZ validation issues the core does not already raise from deps/hints, as core issues.
pub(crate) fn pz_issues(state: &ModState, set: &ModSet) -> Vec<ModIssue> {
    use pz::ModIssue as I;
    let mut out = Vec::new();
    let name = |id: &str| {
        state
            .pick(id, set)
            .map(|m| m.info.name.clone())
            .unwrap_or_else(|| id.to_string())
    };
    for v in &state.bad_items {
        out.push(issue(WarningLevel::Error, "invalid_workshop_id").with("value", v.clone()));
    }
    for i in pz::validate(set, &state.catalog, state.game) {
        let level = match i.severity() {
            pz::Severity::Info => WarningLevel::Info,
            pz::Severity::Warning => WarningLevel::Warning,
            pz::Severity::Error => WarningLevel::Error,
        };
        let x = match i {
            // Raised by the core from `deps`, `load_after`/`load_before` and duplicate keys.
            I::MissingDependency { .. } | I::LoadOrder { .. } | I::Incompatible { .. } | I::DuplicateMod { .. } => continue,
            // The core's players_must_install covers these per mod.
            I::JavaModClientManual { .. } | I::LocalModClientManual { .. } => continue,
            I::InvalidWorkshopId { .. } => continue, // reported above from the raw values
            I::ItemNotDownloaded { item } => {
                // Downloaded to the cache already: the server will fetch it on start.
                issue(level, "item_not_downloaded").with("item", item.to_string())
            }
            I::ModNotFound { mod_id } => issue(level, "mod_not_found").with("mod", mod_id),
            I::ItemNotListed { mod_id, item } => issue(level, "item_not_listed")
                .with("mod", name(&mod_id))
                .with("item", item.to_string()),
            I::ItemUnused { item } => issue(level, "item_unused").with("item", item.to_string()),
            I::AmbiguousModId { mod_id, sources } => issue(level, "ambiguous_mod_id")
                .with("mod", name(&mod_id))
                .with("sources", sources.join(", ")),
            I::NeedsNewerGame { mod_id, required, game } => issue(level, "needs_newer_game")
                .with("mod", name(&mod_id))
                .with("required", required)
                .with("game", game),
            I::MapNotListed { mod_id, map } => issue(level, "map_not_listed").with("mod", name(&mod_id)).with("map", map),
            I::VanillaMapNotLast => issue(level, "vanilla_map_not_last").with("map", VANILLA_MAP),
            I::UnknownMap { map } => issue(level, "unknown_map").with("map", map),
            I::BrokenModInfo { folder, error } => issue(level, "broken_mod_info").with("folder", folder).with("error", error),
        };
        out.push(x);
    }
    out
}

/// Working copy of the ini lists while a batch of changes is planned.
struct Draft<'a> {
    state: &'a ModState,
    set: ModSet,
    issues: Vec<ModIssue>,
}

impl Draft<'_> {
    fn ids_in_item(&self, item: u64) -> Vec<String> {
        let mut v: Vec<String> = self
            .state
            .catalog
            .mods_in_item(item)
            .iter()
            .map(|m| m.info.id.clone())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    fn list_item(&mut self, item: u64) {
        if !self.set.workshop_items.contains(&item) {
            self.set.workshop_items.push(item);
        }
    }

    /// Enable a mod and, transitively, the required mods that are available on disk.
    fn enable(&mut self, mod_id: &str, via: Option<&str>) {
        if self.set.mods.iter().any(|m| m == mod_id) {
            return;
        }
        self.set.mods.push(mod_id.to_string());
        let Some(m) = self.state.pick(mod_id, &self.set).cloned() else {
            return;
        };
        if let ModOrigin::Workshop(w) = m.origin {
            self.list_item(w);
        }
        if let Some(parent) = via {
            self.issues.push(
                issue(WarningLevel::Info, "dependency_enabled")
                    .with("mod", m.info.name.clone())
                    .with("dependency_of", parent.to_string()),
            );
        }
        for map in &m.maps {
            self.add_map(map);
        }
        for r in &m.info.require {
            if self.state.catalog.mods.iter().any(|x| &x.info.id == r) {
                self.enable(r, Some(&m.info.name));
            }
            // Otherwise the core reports `missing_dependency`: we cannot tell which Workshop item
            // provides a Mod ID without downloading it.
        }
    }

    fn disable(&mut self, mod_id: &str) {
        let before = self.set.mods.len();
        self.set.mods.retain(|m| m != mod_id);
        if before == self.set.mods.len() {
            return;
        }
        if let Some(m) = self.state.pick(mod_id, &self.set).cloned() {
            for map in &m.maps {
                // Keep a map another enabled mod still provides.
                let still = self.set.mods.iter().any(|id| {
                    self.state
                        .catalog
                        .mods
                        .iter()
                        .any(|x| &x.info.id == id && x.maps.contains(map))
                });
                if !still {
                    self.set.maps.retain(|x| x != map);
                }
            }
        }
    }

    fn add_map(&mut self, map: &str) {
        if self.set.maps.iter().any(|m| m == map) {
            return;
        }
        // Mod maps go before the vanilla map, which must stay last.
        if self.set.maps.is_empty() {
            self.set.maps.push(VANILLA_MAP.to_string());
        }
        let pos = self
            .set
            .maps
            .iter()
            .position(|m| m == VANILLA_MAP)
            .unwrap_or(self.set.maps.len());
        self.set.maps.insert(pos, map.to_string());
    }

    /// Remove an item from `WorkshopItems=` when none of its mods stays enabled.
    fn unlist_if_unused(&mut self, item: u64) {
        let ids = self.ids_in_item(item);
        if !ids.iter().any(|id| self.set.mods.contains(id)) {
            self.set.workshop_items.retain(|w| *w != item);
        }
    }
}

impl ProjectZomboid {
    /// Make sure the contents of `item` are known: on the server, in the cache, or downloaded now.
    fn ensure_item(&self, ctx: &ModContext, state: &mut ModState, item: u64) -> Result<(), String> {
        if state.catalog.downloaded_items.contains(&item) {
            return Ok(());
        }
        let cache = cache_root(ctx);
        let dir = self.workshop.download(item, &cache).map_err(|e| e.to_string())?;
        let mods_dir = dir.join("mods");
        let one = ModCatalog::scan(&workshop::content_dir(&cache), &[], state.game);
        let found: Vec<_> = one
            .mods
            .into_iter()
            .filter(|m| m.origin == ModOrigin::Workshop(item))
            .collect();
        if found.is_empty() {
            return Err(format!("no mods/<folder>/mod.info in {}", mods_dir.display()));
        }
        state.catalog.downloaded_items.insert(item);
        state.catalog.mods.extend(found);
        state.item_time.extend(read_acf(&workshop::acf_path(&cache)));
        Ok(())
    }

    fn write_plan(&self, state: &ModState, set: &ModSet, issues: Vec<ModIssue>) -> ugsm_core::Result<ApplyPlan> {
        let mut issues = issues;
        let mut ops = Vec::new();
        if *set != state.set {
            let plan = set.plan_write(&state.ini, state.game).map_err(err)?;
            if !plan.changes.is_empty() {
                if !state.ini_exists {
                    issues.push(issue(WarningLevel::Info, "ini_before_first_start"));
                }
                ops.push(FileOp::WriteText {
                    path: state.ini_rel.to_string_lossy().replace('\\', "/"),
                    contents: plan.new_content,
                });
            }
        }
        for i in pz_issues(state, set) {
            if !issues.contains(&i) {
                issues.push(i);
            }
        }
        if !ops.is_empty() && set.workshop_items.iter().any(|w| !state.on_server.contains(w)) {
            issues.push(issue(WarningLevel::Info, "downloads_on_start"));
        }
        Ok(ApplyPlan {
            ops,
            result: state.to_core(set),
            issues,
        })
    }
}

impl ModPlatform for ProjectZomboid {
    fn sources(&self) -> Vec<ModSourceId> {
        vec![ModSourceId::new(SOURCE_WORKSHOP), ModSourceId::new(SOURCE_LOCAL)]
    }

    fn supports_load_order(&self) -> bool {
        true
    }

    fn installed(&self, ctx: &ModContext) -> ugsm_core::Result<Vec<InstalledMod>> {
        let s = load_state(ctx)?;
        Ok(s.to_core(&s.set))
    }

    /// Workshop always serves the latest version, so the only "version" is the latest one, with
    /// its update time as the id. Network failure is an error (the user sees "could not check"),
    /// an item that is gone from the Workshop simply has no versions.
    fn versions(&self, _ctx: &ModContext, key: &ModKey) -> ugsm_core::Result<Vec<ModVersion>> {
        let Some(Target::Item { item, .. }) = parse_target(key.source.as_str(), &key.project) else {
            return Ok(Vec::new());
        };
        let details = self.workshop.details(&[item]).map_err(err)?;
        let Some(d) = details.into_iter().find(|d| d.id == item && d.is_usable()) else {
            return Ok(Vec::new());
        };
        let Some(t) = d.time_updated else {
            return Ok(Vec::new());
        };
        let when = time::OffsetDateTime::from_unix_timestamp(t as i64).ok();
        let label = when
            .and_then(|w| {
                w.format(time::macros::format_description!("[year]-[month]-[day] [hour]:[minute]"))
                    .ok()
            })
            .unwrap_or_else(|| t.to_string());
        let published = when.and_then(|w| w.format(&time::format_description::well_known::Rfc3339).ok());
        Ok(vec![ModVersion {
            r#ref: ModRef {
                source: key.source.clone(),
                project: key.project.clone(),
                version: Some(t.to_string()),
            },
            version_label: label,
            published_at: published,
            game_versions: Vec::new(),
            loaders: Vec::new(),
            deps: Vec::new(),
            files: Vec::new(),
            stability: Stability::Release,
        }])
    }

    fn plan(&self, ctx: &ModContext, _installed: &[InstalledMod], changes: &[ModChange]) -> ugsm_core::Result<ApplyPlan> {
        let mut state = load_state(ctx)?;
        let mut pre_issues = Vec::new();
        // Downloads first (they need &mut state), then the edit of the lists.
        for c in changes {
            if let ModChange::Install { r#ref } = c
                && let Some(Target::Item { item, .. }) = parse_target(r#ref.source.as_str(), &r#ref.project)
                && let Err(e) = self.ensure_item(ctx, &mut state, item)
            {
                pre_issues.push(
                    issue(WarningLevel::Error, "workshop_download_failed")
                        .with("item", item.to_string())
                        .with("error", e),
                );
            }
        }
        let mut d = Draft {
            state: &state,
            set: state.set.clone(),
            issues: pre_issues,
        };
        for c in changes {
            match c {
                ModChange::Install { r#ref } => match parse_target(r#ref.source.as_str(), &r#ref.project) {
                    Some(Target::Item { item, mod_id }) => {
                        if !d.state.catalog.downloaded_items.contains(&item) {
                            continue; // download failed, already reported
                        }
                        d.list_item(item);
                        let ids = d.ids_in_item(item);
                        match mod_id {
                            Some(id) if ids.contains(&id) => d.enable(&id, None),
                            Some(id) => d.issues.push(
                                issue(WarningLevel::Error, "mod_not_in_item")
                                    .with("mod", id)
                                    .with("item", item.to_string()),
                            ),
                            None if ids.len() == 1 => d.enable(&ids[0], None),
                            None => d.issues.push(
                                // Several mods in one item are often alternatives (e.g. a "lite"
                                // variant): enabling all of them would be a guess.
                                issue(WarningLevel::Warning, "choose_mods")
                                    .with("item", item.to_string())
                                    .with("mods", ids.join(", ")),
                            ),
                        }
                    }
                    Some(Target::Local { mod_id }) | Some(Target::ModId { mod_id }) => {
                        if d.state.catalog.mods.iter().any(|m| m.info.id == mod_id) {
                            d.enable(&mod_id, None);
                        } else {
                            d.issues.push(issue(WarningLevel::Error, "mod_not_found").with("mod", mod_id));
                        }
                    }
                    None => {
                        return Err(crate::core_adapter::invalid(format!(
                            "unsupported mod source {}",
                            r#ref.source.as_str()
                        )));
                    }
                },
                ModChange::Update { key, .. } => {
                    // Nothing to write: the server fetches the newest version of every listed
                    // item when it starts.
                    d.issues
                        .push(issue(WarningLevel::Info, "updates_on_restart").with("mod", key.project.clone()));
                }
                ModChange::Remove { key } => match parse_target(key.source.as_str(), &key.project) {
                    Some(Target::Item { item, mod_id }) => {
                        let ids = match mod_id {
                            Some(id) => vec![id],
                            None => d.ids_in_item(item),
                        };
                        for id in &ids {
                            d.disable(id);
                        }
                        d.unlist_if_unused(item);
                    }
                    Some(Target::Local { mod_id }) => {
                        d.disable(&mod_id);
                        // Files the user put there are never deleted.
                        d.issues
                            .push(issue(WarningLevel::Info, "local_files_kept").with("mod", mod_id));
                    }
                    Some(Target::ModId { mod_id }) => d.disable(&mod_id),
                    None => {}
                },
                ModChange::SetEnabled { key, enabled } => {
                    let id = match parse_target(key.source.as_str(), &key.project) {
                        Some(Target::Item { mod_id: Some(id), .. })
                        | Some(Target::Local { mod_id: id })
                        | Some(Target::ModId { mod_id: id }) => id,
                        _ => continue,
                    };
                    if *enabled {
                        d.enable(&id, None);
                    } else {
                        // The item stays listed so the disabled mod stays visible.
                        d.disable(&id);
                    }
                }
            }
        }
        // Put new mods where their requirements allow, changing as little as possible.
        if let Ok(order) = pz::suggest_load_order(&d.set.mods, &d.state.catalog) {
            d.set.mods = order;
        }
        let Draft { set, issues, .. } = d;
        self.write_plan(&state, &set, issues)
    }

    fn plan_load_order(&self, ctx: &ModContext, _installed: &[InstalledMod], order: &[ModKey]) -> ugsm_core::Result<ApplyPlan> {
        let state = load_state(ctx)?;
        let current = state.to_core(&state.set);
        let mut ids = Vec::new();
        for k in order {
            let Some(m) = current.iter().find(|m| m.enabled && &m.r#ref.key() == k) else {
                return Err(crate::core_adapter::invalid(format!("{} is not an enabled mod", k.project)));
            };
            let id = match parse_target(m.r#ref.source.as_str(), &m.r#ref.project) {
                Some(Target::Item { mod_id: Some(id), .. })
                | Some(Target::Local { mod_id: id })
                | Some(Target::ModId { mod_id: id }) => id,
                _ => return Err(crate::core_adapter::invalid(format!("bad key {}", k.project))),
            };
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let enabled: BTreeSet<&String> = state.set.mods.iter().collect();
        if ids.len() != enabled.len() || !ids.iter().all(|i| enabled.contains(i)) {
            return Err(crate::core_adapter::invalid(
                "the new order must list every enabled mod exactly once",
            ));
        }
        let mut set = state.set.clone();
        set.mods = ids;
        self.write_plan(&state, &set, Vec::new())
    }
}
