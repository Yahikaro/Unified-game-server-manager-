//! Tauri shell: windows, tray, single instance, commands. All logic lives in
//! `ugsm-core`; this crate only wires it to the UI and to Windows.

mod catalog;
mod commands;
mod exit;
mod i18n;
mod maintenance;
mod mods_commands;
mod monitor;
mod servers;
mod state;
mod tray;

use state::AppState;
use std::sync::Mutex;
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tracing_subscriber::prelude::*;
use ugsm_core::logging::{LogConfig, Severity, TopicLayer, TopicLogs};
use ugsm_core::paths::{AppPaths, BaseDirs};
use ugsm_core::settings::Settings;
use ugsm_core::storage::Database;

/// Show the main window, creating it if it was destroyed when going to tray.
pub fn show_main_window(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let built = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("UGSM")
        .inner_size(1280.0, 800.0)
        .min_inner_size(960.0, 620.0)
        .center()
        .build();
    if let Err(e) = built {
        tracing::error!(topic = "app", msg_key = "app.window_failed", error = %e, "could not open main window");
    }
}

fn init_state() -> Result<AppState, Box<dyn std::error::Error>> {
    let base = BaseDirs::from_os()?;
    // Settings live in the fixed config dir, so resolve with defaults first.
    let settings_path = AppPaths::resolve(&base, &Default::default()).settings_file();
    let loaded = Settings::load(&settings_path)?;
    let settings = loaded.settings;
    let paths = AppPaths::resolve(&base, &settings.storage);

    let logs = TopicLogs::new(LogConfig {
        dir: paths.logs_dir.join("app"),
        retention: settings.maintenance.log_retention_per_topic,
        max_bytes: u64::from(settings.maintenance.log_max_size_mb) * 1024 * 1024,
        min_severity: if cfg!(debug_assertions) {
            Severity::Debug
        } else {
            Severity::Info
        },
    })?;
    tracing_subscriber::registry().with(TopicLayer::new(logs.clone())).init();
    tracing::info!(
        topic = "app",
        msg_key = "app.started",
        version = env!("CARGO_PKG_VERSION"),
        "application started"
    );
    if loaded.recovered_from_corruption {
        tracing::warn!(
            topic = "app",
            msg_key = "settings.recovered",
            "settings were reset because the file was damaged"
        );
    }

    let db = Database::open(&paths.database_file())?;
    let registry = state::build_registry(&paths);
    // Finish mod changes interrupted by a crash or power loss: roll them back.
    {
        let env = ugsm_core::mods::service::ModEnv {
            registry: &registry,
            conn: db.conn(),
            backups_dir: &paths.backups_dir,
            cache_dir: &paths.temp_dir,
            fail_after_ops: None,
        };
        for (server, result) in ugsm_core::mods::service::recover_all(&env) {
            match result {
                Ok(dirs) if !dirs.is_empty() => {
                    tracing::warn!(topic = "mods", msg_key = "mods.recovered", server = %server, count = dirs.len(), "interrupted mod changes rolled back")
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::error!(topic = "mods", msg_key = "mods.recover_failed", server = %server, error = %e, "could not roll back an interrupted mod change")
                }
            }
        }
    }
    let catalog = ugsm_core::catalog::store::CatalogStore::for_paths(&paths);
    let state = AppState {
        base,
        settings: Mutex::new(settings),
        paths: Mutex::new(paths),
        manager: ugsm_core::servers::ServerManager {
            registry,
            fetcher: std::sync::Arc::new(ugsm_core::net::HttpFetcher::new()?),
        },
        db: Mutex::new(db),
        live: Default::default(),
        installs: Default::default(),
        host_exe: servers::host_exe_path(),
        logs,
        settings_recovered: loaded.recovered_from_corruption,
        catalog,
        packages: Default::default(),
    };
    catalog::load_installed(&state);
    Ok(state)
}

pub fn run() {
    let state = match init_state() {
        Ok(s) => s,
        Err(e) => {
            // No logger may exist yet; stderr is the last resort.
            eprintln!("UGSM failed to start: {e}");
            std::process::exit(1);
        }
    };
    let start_minimized = state.settings.lock().unwrap().behavior.start_minimized;
    let lang = state.settings.lock().unwrap().language;

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main_window(app)))
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .manage(monitor::MonitorState::default())
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap,
            commands::update_settings,
            commands::list_log_files,
            commands::cleanup_logs,
            commands::open_folder,
            commands::quit_app,
            commands::hide_to_tray,
            maintenance::list_backups,
            maintenance::create_backup,
            maintenance::verify_backup,
            maintenance::restore_backup,
            maintenance::undo_restore,
            maintenance::finalize_restore,
            maintenance::set_backup_schedule,
            maintenance::open_backup_folder,
            maintenance::run_diagnostics,
            maintenance::apply_fix,
            maintenance::undo_fix,
            maintenance::list_fixes,
            mods_commands::mods_servers,
            mods_commands::mods_installed,
            mods_commands::mods_search,
            mods_commands::mods_plan,
            mods_commands::mods_apply,
            mods_commands::mods_updates,
            mods_commands::mods_plan_load_order,
            mods_commands::mods_set_load_order,
            mods_commands::mods_history,
            mods_commands::mods_undo,
            mods_commands::collections_list,
            mods_commands::collection_get,
            mods_commands::collection_from_server,
            mods_commands::collection_clone,
            mods_commands::collection_rename,
            mods_commands::collection_delete,
            mods_commands::collection_export,
            mods_commands::collection_import,
            mods_commands::collection_plan_apply,
            mods_commands::collection_apply,
            servers::list_servers,
            servers::game_versions,
            servers::install_preview,
            servers::create_server,
            servers::cancel_install,
            servers::resume_install,
            servers::delete_server,
            servers::start_server,
            servers::stop_server,
            servers::kill_server,
            servers::send_console,
            servers::server_config,
            servers::save_server_config,
            servers::console_backlog,
            servers::console_commands,
            servers::config_advice,
            monitor::monitor_status,
            monitor::monitor_check_update,
            monitor::monitor_install,
            monitor::monitor_uninstall,
            monitor::monitor_start_live,
            monitor::monitor_stop_live,
            monitor::monitor_history,
            monitor::monitor_configure,
            catalog::library_catalog,
            catalog::refresh_catalog,
            catalog::install_game_package,
            catalog::remove_game_package,
        ])
        .on_window_event(|window, event| {
            // No metrics while in the tray: the main window is destroyed there.
            if matches!(event, WindowEvent::Destroyed) && window.label() == "main" {
                monitor::stop_live(window.app_handle());
            }
        })
        .setup(move |app| {
            tray::create(app.handle(), lang)?;
            servers::reattach_all(app.handle().clone());
            maintenance::start_background(app.handle());
            catalog::refresh_in_background(app.handle().clone());
            if !start_minimized {
                show_main_window(app.handle());
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build Tauri application");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            // Stop running installations (SteamCMD also dies with the app's job object).
            for flag in app.state::<AppState>().installs.lock().unwrap().values() {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            monitor::on_exit(app);
        }
        // Closing the last window keeps the app in the tray when enabled.
        // `code: None` means "all windows closed", not an explicit exit.
        if let RunEvent::ExitRequested { code: None, api, .. } = event {
            let close_to_tray = app.state::<AppState>().settings.lock().unwrap().behavior.close_to_tray;
            if close_to_tray {
                api.prevent_exit();
            } else if !app.state::<AppState>().live.ids().is_empty() {
                // Closing the last window quits: ask about running servers first.
                api.prevent_exit();
                exit::request_quit(app);
            }
        }
    });
}
