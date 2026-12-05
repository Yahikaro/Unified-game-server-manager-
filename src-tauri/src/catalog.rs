//! Game catalog commands: the library tiles, catalog updates from GitHub and
//! installing or removing game packages. Logic lives in `ugsm_core::catalog`.

use crate::commands::{CmdResult, GameEntry, err, games};
use crate::state::AppState;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use ugsm_core::catalog::declarative::DeclarativeAdapter;
use ugsm_core::catalog::package::{GamePackage, Os};
use ugsm_core::catalog::store::{CATALOG_URL, CatalogStatus};
use ugsm_core::catalog::{LibraryTile, TileContext, app_version, tiles};

#[derive(Serialize)]
pub struct Tile {
    #[serde(flatten)]
    tile: LibraryTile,
    server_count: u32,
}

#[derive(Serialize)]
pub struct LibraryView {
    tiles: Vec<Tile>,
    status: CatalogStatus,
}

/// After installing or removing a package the UI needs the new tiles, the
/// game list (for the wizard) and the package's UI text.
#[derive(Serialize)]
pub struct LibraryUpdate {
    library: LibraryView,
    games: Vec<GameEntry>,
    game_strings: GameStrings,
}

/// Flat UI text of installed packages per language: `games.<id>.<key>` → text.
pub type GameStrings = BTreeMap<String, BTreeMap<String, String>>;

pub fn game_strings(packages: &BTreeMap<String, GamePackage>) -> GameStrings {
    let mut out: GameStrings = BTreeMap::new();
    for p in packages.values() {
        for (lang, strings) in &p.strings {
            let dict = out.entry(lang.clone()).or_default();
            for (k, v) in strings {
                dict.insert(format!("games.{}.{k}", p.id), v.clone());
            }
        }
    }
    out
}

/// Register installed packages as adapters. Called once at startup.
pub fn load_installed(state: &AppState) {
    let packages = state.catalog.load_installed();
    let mut map = state.packages.lock().unwrap();
    for p in packages {
        let id = p.id.clone();
        match state
            .manager
            .registry
            .register_dynamic(Arc::new(DeclarativeAdapter::new(p.clone())))
        {
            Ok(()) => {
                map.insert(id, p);
            }
            Err(e) => {
                tracing::warn!(topic = "catalog", msg_key = "catalog.package_skipped", id = %id, error = %e, "package not loaded")
            }
        }
    }
}

fn library(state: &AppState) -> CmdResult<LibraryView> {
    let (catalog, _) = state.catalog.current();
    let packages = state.packages.lock().unwrap().clone();
    let installed: BTreeMap<String, String> = packages.iter().map(|(id, p)| (id.clone(), p.version.clone())).collect();
    let builtin = state.manager.registry.builtin_ids();
    let extra = {
        let mut list: Vec<GamePackage> = packages.into_values().collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        let mut e = state.catalog.installed_entries(&list);
        // Compiled-in adapters the catalog does not list (e.g. the dev test game).
        for s in state.manager.registry.summaries() {
            if builtin.contains(&s.descriptor.id) && catalog.game(&s.descriptor.id).is_none() {
                e.push(ugsm_core::catalog::CatalogGame {
                    id: s.descriptor.id.clone(),
                    title: ugsm_core::catalog::LocalizedText {
                        en: s.descriptor.id.clone(),
                        ru: None,
                    },
                    accent: s.accent_hex.clone(),
                    glyph: String::new(),
                    tags: vec![],
                    support: ugsm_core::catalog::Support::Builtin,
                });
            }
        }
        e
    };
    let ctx = TileContext {
        builtin: &builtin,
        installed: &installed,
        os: Os::current(),
        app_version: app_version(),
    };
    let counts = state.db.lock().unwrap().server_counts_by_game()?;
    let tiles = tiles(&catalog, &extra, &ctx)
        .into_iter()
        .map(|tile| {
            let server_count = counts.iter().find(|(g, _)| *g == tile.id).map_or(0, |(_, n)| *n);
            Tile { tile, server_count }
        })
        .collect();
    Ok(LibraryView {
        tiles,
        status: state.catalog.status(),
    })
}

fn update(state: &AppState) -> CmdResult<LibraryUpdate> {
    Ok(LibraryUpdate {
        library: library(state)?,
        games: games(state)?,
        game_strings: game_strings(&state.packages.lock().unwrap()),
    })
}

#[tauri::command]
pub fn library_catalog(state: State<'_, AppState>) -> CmdResult<LibraryView> {
    library(&state)
}

/// Check GitHub for a newer signed catalog. Errors are part of the status
/// (shown under the header), so the library stays usable offline.
#[tauri::command]
pub async fn refresh_catalog(state: State<'_, AppState>) -> CmdResult<LibraryView> {
    if let Err(e) = state.catalog.refresh(state.manager.fetcher.as_ref(), CATALOG_URL).await {
        tracing::info!(topic = "catalog", msg_key = e.code(), error = %e, "catalog not updated");
    }
    library(&state)
}

/// Quiet check at startup, unless the user turned update checks off.
pub fn refresh_in_background(app: AppHandle) {
    let state = app.state::<AppState>();
    let off = matches!(
        state.settings.lock().unwrap().maintenance.check_updates,
        ugsm_core::settings::UpdateCheck::Off
    );
    if off || !state.catalog.status().online_updates {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        if let Err(e) = state.catalog.refresh(state.manager.fetcher.as_ref(), CATALOG_URL).await {
            tracing::info!(topic = "catalog", msg_key = e.code(), error = %e, "catalog not updated");
        }
    });
}

/// Download and verify the game's package, then make the game available.
/// Also used to update an installed package.
#[tauri::command]
pub async fn install_game_package(state: State<'_, AppState>, game_id: String) -> CmdResult<LibraryUpdate> {
    if state.manager.registry.builtin_ids().contains(&game_id) {
        return Err(err("catalog.not_installable", format!("{game_id} is built in")));
    }
    let (catalog, _) = state.catalog.current();
    let game = catalog.game(&game_id).cloned().ok_or_else(|| err("unknown_game", &game_id))?;
    let pkg = state
        .catalog
        .install(state.manager.fetcher.as_ref(), &game, Os::current())
        .await
        .map_err(ugsm_core::Error::from)?;
    state
        .manager
        .registry
        .register_dynamic(Arc::new(DeclarativeAdapter::new(pkg.clone())))?;
    tracing::info!(topic = "catalog", msg_key = "catalog.package_installed", id = %pkg.id, version = %pkg.version, "game package installed");
    state.packages.lock().unwrap().insert(pkg.id.clone(), pkg);
    update(&state)
}

/// Remove a package. Refused while servers of that game exist, so no server
/// is left without the instructions to start it.
#[tauri::command]
pub fn remove_game_package(state: State<'_, AppState>, game_id: String) -> CmdResult<LibraryUpdate> {
    let counts = state.db.lock().unwrap().server_counts_by_game()?;
    if counts.iter().any(|(g, n)| *g == game_id && *n > 0) {
        return Err(ugsm_core::Error::from(ugsm_core::catalog::store::StoreError::InUse(game_id)).into());
    }
    state.catalog.remove(&game_id).map_err(ugsm_core::Error::from)?;
    state.manager.registry.unregister_dynamic(&game_id);
    state.packages.lock().unwrap().remove(&game_id);
    tracing::info!(topic = "catalog", msg_key = "catalog.package_removed", id = %game_id, "game package removed");
    update(&state)
}
