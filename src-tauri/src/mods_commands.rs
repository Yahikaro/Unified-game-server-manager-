//! Mod commands for the UI (`ui/src/lib/api.ts`, `modsApi`). Thin wrappers over
//! `ugsm_core::mods::service`. Commands that touch the disk or open a dialog
//! are `async` so they run off the main thread.

use crate::commands::{CmdResult, CommandError};
use crate::state::AppState;
use std::path::PathBuf;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt as _;
use ugsm_core::mods::collection::ModCollection;
use ugsm_core::mods::history::{CollectionSummary, HistoryEntry};
use ugsm_core::mods::service::{self, ApplyOutcome, CollectionApplyPlan, InstalledView, ModEnv, ModServer};
use ugsm_core::mods::version::UpdateInfo;
use ugsm_core::mods::{ApplyPlan, ModChange, ModKey, ModSearch, ModSearchPage};

/// Run `f` with a [`ModEnv`] built from the current state.
fn with_env<T>(state: &AppState, f: impl FnOnce(&ModEnv) -> ugsm_core::Result<T>) -> CmdResult<T> {
    let paths = state.paths.lock().unwrap().clone();
    let db = state.db.lock().unwrap();
    let env = ModEnv {
        registry: &state.manager.registry,
        conn: db.conn(),
        backups_dir: &paths.backups_dir,
        cache_dir: &paths.temp_dir,
        fail_after_ops: None,
    };
    f(&env).map_err(CommandError::from)
}

/// Mod files must not change under a running server, nor during its install.
fn ensure_stopped(state: &AppState, server_id: &str) -> CmdResult<()> {
    if state.live.is_running(server_id) || state.installs.lock().unwrap().contains_key(server_id) {
        return Err(CommandError::new("mods_server_running", server_id));
    }
    Ok(())
}

#[tauri::command]
pub async fn mods_servers(state: State<'_, AppState>) -> CmdResult<Vec<ModServer>> {
    with_env(&state, service::servers)
}

#[tauri::command]
pub async fn mods_installed(state: State<'_, AppState>, server_id: String) -> CmdResult<InstalledView> {
    with_env(&state, |e| service::installed(e, &server_id))
}

#[tauri::command]
pub async fn mods_search(state: State<'_, AppState>, server_id: String, query: ModSearch) -> CmdResult<ModSearchPage> {
    with_env(&state, |e| service::search(e, &server_id, &query))
}

#[tauri::command]
pub async fn mods_plan(state: State<'_, AppState>, server_id: String, changes: Vec<ModChange>) -> CmdResult<ApplyPlan> {
    with_env(&state, |e| service::plan(e, &server_id, &changes))
}

#[tauri::command]
pub async fn mods_apply(state: State<'_, AppState>, server_id: String, changes: Vec<ModChange>) -> CmdResult<ApplyOutcome> {
    ensure_stopped(&state, &server_id)?;
    with_env(&state, |e| service::apply(e, &server_id, &changes))
}

#[tauri::command]
pub async fn mods_updates(state: State<'_, AppState>, server_id: String) -> CmdResult<Vec<UpdateInfo>> {
    with_env(&state, |e| service::updates(e, &server_id, false))
}

#[tauri::command]
pub async fn mods_plan_load_order(state: State<'_, AppState>, server_id: String, order: Vec<ModKey>) -> CmdResult<ApplyPlan> {
    with_env(&state, |e| service::plan_load_order(e, &server_id, &order))
}

#[tauri::command]
pub async fn mods_set_load_order(state: State<'_, AppState>, server_id: String, order: Vec<ModKey>) -> CmdResult<ApplyOutcome> {
    ensure_stopped(&state, &server_id)?;
    with_env(&state, |e| service::set_load_order(e, &server_id, &order))
}

#[tauri::command]
pub async fn mods_history(state: State<'_, AppState>, server_id: String, limit: u32) -> CmdResult<Vec<HistoryEntry>> {
    with_env(&state, |e| service::history(e, &server_id, limit.min(1000)))
}

#[tauri::command]
pub async fn mods_undo(state: State<'_, AppState>, server_id: String, backup_dir: String) -> CmdResult<()> {
    ensure_stopped(&state, &server_id)?;
    with_env(&state, |e| service::undo(e, &server_id, &PathBuf::from(&backup_dir)))
}

#[tauri::command]
pub async fn collections_list(state: State<'_, AppState>) -> CmdResult<Vec<CollectionSummary>> {
    with_env(&state, |e| ugsm_core::mods::history::list_collections(e.conn))
}

#[tauri::command]
pub async fn collection_get(state: State<'_, AppState>, id: String) -> CmdResult<ModCollection> {
    with_env(&state, |e| service::collection_get(e, &id))
}

#[tauri::command]
pub async fn collection_from_server(state: State<'_, AppState>, server_id: String, name: String) -> CmdResult<ModCollection> {
    with_env(&state, |e| service::collection_from_server(e, &server_id, &name))
}

#[tauri::command]
pub async fn collection_clone(state: State<'_, AppState>, id: String, name: String) -> CmdResult<ModCollection> {
    with_env(&state, |e| service::collection_clone(e, &id, &name))
}

#[tauri::command]
pub async fn collection_rename(state: State<'_, AppState>, id: String, name: String) -> CmdResult<ModCollection> {
    with_env(&state, |e| service::collection_rename(e, &id, &name))
}

#[tauri::command]
pub async fn collection_delete(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    with_env(&state, |e| {
        ugsm_core::mods::history::delete_collection(e.conn, &id).map(|_| ())
    })
}

fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "collection".into()
    } else {
        trimmed.into()
    }
}

/// Ask where to save, then write the collection. `None` = the user cancelled.
#[tauri::command]
pub async fn collection_export(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<Option<String>> {
    let c = with_env(&state, |e| service::collection_get(e, &id))?;
    let picked = app
        .dialog()
        .file()
        .add_filter("UGSM collection", &["json"])
        .set_file_name(format!("{}.ugsm-collection.json", safe_file_name(&c.name)))
        .blocking_save_file();
    let Some(path) = picked else { return Ok(None) };
    let path = path.into_path().map_err(|e| CommandError::new("io", e))?;
    with_env(&state, |e| service::collection_export(e, &id, &path))?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Ask for a file, then import it. `None` = the user cancelled.
#[tauri::command]
pub async fn collection_import(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Option<ModCollection>> {
    let picked = app
        .dialog()
        .file()
        .add_filter("UGSM collection", &["json"])
        .blocking_pick_file();
    let Some(path) = picked else { return Ok(None) };
    let path = path.into_path().map_err(|e| CommandError::new("io", e))?;
    // Collections are small; refuse anything absurd before reading it whole.
    let len = std::fs::metadata(&path)?.len();
    if len > 8 * 1024 * 1024 {
        return Err(CommandError::new("collection_invalid", "file is too large"));
    }
    let bytes = std::fs::read(&path)?;
    with_env(&state, |e| service::collection_import(e, &bytes)).map(Some)
}

#[tauri::command]
pub async fn collection_plan_apply(state: State<'_, AppState>, id: String, server_id: String) -> CmdResult<CollectionApplyPlan> {
    with_env(&state, |e| service::collection_plan_apply(e, &id, &server_id))
}

#[tauri::command]
pub async fn collection_apply(state: State<'_, AppState>, id: String, server_id: String) -> CmdResult<ApplyOutcome> {
    ensure_stopped(&state, &server_id)?;
    with_env(&state, |e| service::collection_apply(e, &id, &server_id))
}

#[cfg(test)]
mod tests {
    use super::safe_file_name;

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(safe_file_name("Мой набор: v1/2"), "Мой набор_ v1_2");
        assert_eq!(safe_file_name("..."), "collection");
    }
}
