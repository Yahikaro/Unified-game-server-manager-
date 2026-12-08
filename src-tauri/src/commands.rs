//! Commands invoked by the UI. Errors are returned as `{ code, message }` so
//! the UI can show a localized explanation (`errors.<code>`).

use crate::state::AppState;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_opener::OpenerExt as _;
use ugsm_core::adapter::registry::GameSummary;
use ugsm_core::logging::CleanupReport;
use ugsm_core::paths::AppPaths;
use ugsm_core::settings::Settings;

#[derive(Debug, Serialize)]
pub struct CommandError {
    pub code: String,
    pub message: String,
}

impl CommandError {
    pub fn new(code: &str, message: impl ToString) -> Self {
        err(code, message)
    }
}

impl From<ugsm_core::Error> for CommandError {
    fn from(e: ugsm_core::Error) -> Self {
        // Every error the UI shows also lands in app.log, so it can be diagnosed later.
        tracing::warn!(topic = "app", code = e.code(), msg_key = "command.failed", "{e}");
        Self {
            code: e.code().into(),
            message: e.to_string(),
        }
    }
}

impl From<rusqlite::Error> for CommandError {
    fn from(e: rusqlite::Error) -> Self {
        ugsm_core::Error::from(e).into()
    }
}

impl From<std::io::Error> for CommandError {
    fn from(e: std::io::Error) -> Self {
        tracing::warn!(topic = "app", code = "io", msg_key = "command.failed", "{e}");
        Self {
            code: "io".into(),
            message: e.to_string(),
        }
    }
}

pub fn err(code: &str, message: impl ToString) -> CommandError {
    let message = message.to_string();
    tracing::warn!(topic = "app", code, msg_key = "command.failed", "{message}");
    CommandError {
        code: code.into(),
        message,
    }
}

pub type CmdResult<T> = Result<T, CommandError>;

#[derive(Serialize)]
pub struct GameEntry {
    #[serde(flatten)]
    summary: GameSummary,
    server_count: u32,
}

#[derive(Serialize)]
pub struct Bootstrap {
    version: &'static str,
    settings: Settings,
    paths: AppPaths,
    settings_recovered: bool,
    games: Vec<GameEntry>,
    /// UI text of installed game packages (`games.<id>.*`), per language.
    game_strings: crate::catalog::GameStrings,
}

pub fn games(state: &AppState) -> CmdResult<Vec<GameEntry>> {
    let counts = state.db.lock().unwrap().server_counts_by_game()?;
    Ok(state
        .manager
        .registry
        .summaries()
        .into_iter()
        .map(|summary| {
            let server_count = counts
                .iter()
                .find(|(g, _)| *g == summary.descriptor.id)
                .map_or(0, |(_, n)| *n);
            GameEntry { summary, server_count }
        })
        .collect())
}

#[tauri::command]
pub fn get_bootstrap(state: State<'_, AppState>) -> CmdResult<Bootstrap> {
    Ok(Bootstrap {
        version: env!("CARGO_PKG_VERSION"),
        settings: state.settings.lock().unwrap().clone(),
        paths: state.paths.lock().unwrap().clone(),
        settings_recovered: state.settings_recovered,
        games: games(&state)?,
        game_strings: crate::catalog::game_strings(&state.packages.lock().unwrap()),
    })
}

#[derive(Serialize)]
pub struct SettingsSaved {
    settings: Settings,
    paths: AppPaths,
    /// Changes that take effect only after restarting the app.
    restart_required: bool,
}

#[tauri::command]
pub fn update_settings(app: AppHandle, state: State<'_, AppState>, settings: Settings) -> CmdResult<SettingsSaved> {
    settings.validate()?;
    let old = state.settings.lock().unwrap().clone();
    let config_file = state.paths.lock().unwrap().settings_file();

    if settings.behavior.start_with_windows != old.behavior.start_with_windows {
        let autostart = app.autolaunch();
        let r = if settings.behavior.start_with_windows {
            autostart.enable()
        } else {
            autostart.disable()
        };
        r.map_err(|e| err("autostart", e))?;
    }

    settings.save(&config_file)?;
    tracing::info!(topic = "app", msg_key = "settings.saved", "settings saved");

    state.logs.set_limits(
        settings.maintenance.log_retention_per_topic,
        u64::from(settings.maintenance.log_max_size_mb) * 1024 * 1024,
    );
    let new_paths = AppPaths::resolve(&state.base, &settings.storage);
    let restart_required = new_paths.logs_dir != state.paths.lock().unwrap().logs_dir;
    {
        let mut paths = state.paths.lock().unwrap();
        let logs_dir = paths.logs_dir.clone();
        *paths = AppPaths { logs_dir, ..new_paths };
    }
    if settings.language != old.language {
        crate::tray::refresh_menu(&app, settings.language);
    }
    *state.settings.lock().unwrap() = settings.clone();
    Ok(SettingsSaved {
        settings,
        paths: state.paths.lock().unwrap().clone(),
        restart_required,
    })
}

#[derive(Serialize)]
pub struct LogFileInfo {
    name: String,
    topic: String,
    size: u64,
    active: bool,
}

#[tauri::command]
pub fn list_log_files(state: State<'_, AppState>) -> CmdResult<Vec<LogFileInfo>> {
    let active = state.logs.active_topics();
    let mut out = Vec::new();
    for entry in std::fs::read_dir(state.logs.dir())? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".log") else { continue };
        let (topic, previous) = match stem.strip_suffix(".1") {
            Some(t) => (t.to_owned(), true),
            None => (stem.to_owned(), false),
        };
        out.push(LogFileInfo {
            active: !previous && active.contains(&topic),
            topic,
            size: entry.metadata().map(|m| m.len()).unwrap_or(0),
            name,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[tauri::command]
pub fn cleanup_logs(state: State<'_, AppState>) -> CmdResult<CleanupReport> {
    let report = state.logs.cleanup()?;
    tracing::info!(
        topic = "app",
        msg_key = "logs.cleaned",
        removed = report.removed_files,
        "logs cleaned up"
    );
    Ok(report)
}

#[tauri::command]
pub fn open_folder(app: AppHandle, state: State<'_, AppState>, kind: String) -> CmdResult<()> {
    let paths = state.paths.lock().unwrap().clone();
    let dir: PathBuf = match kind.as_str() {
        "logs" => paths.logs_dir,
        "servers" => paths.servers_dir,
        "backups" => paths.backups_dir,
        "config" => paths.config_dir,
        other => return Err(err("unknown_folder", other)),
    };
    std::fs::create_dir_all(&dir)?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| err("open_failed", e))
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    tracing::info!(topic = "app", msg_key = "app.quit", "quit requested");
    crate::exit::request_quit(&app);
}

#[tauri::command]
pub fn hide_to_tray(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        // Destroying (not hiding) the window frees WebView2 memory.
        let _ = w.destroy();
    }
}
