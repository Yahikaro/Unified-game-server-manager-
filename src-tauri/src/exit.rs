//! Quitting while game servers run: the `on_exit_with_running_servers` setting.
//!
//! Servers live in their own `ugsm-host` processes, so by default they survive
//! UGSM. The user can choose: ask every time, stop them, or leave them running.

use crate::state::AppState;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use ugsm_core::host_protocol::Request;
use ugsm_core::settings::{ExitWithRunningServers, Language};

enum Decision {
    Stop,
    Keep,
    Cancel,
}

/// Quit the app, first dealing with running servers as the setting says.
/// Never blocks the caller: the question and the wait run on a worker thread.
pub fn request_quit(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let running = state.live.ids();
        if running.is_empty() {
            app.exit(0);
            return;
        }
        let (mode, lang) = {
            let s = state.settings.lock().unwrap();
            (s.behavior.on_exit_with_running_servers, s.language)
        };
        let decision = match mode {
            ExitWithRunningServers::Stop => Decision::Stop,
            ExitWithRunningServers::Keep => Decision::Keep,
            ExitWithRunningServers::Ask => ask(&app, lang, running.len()),
        };
        match decision {
            Decision::Cancel => {}
            Decision::Keep => app.exit(0),
            Decision::Stop => {
                tracing::info!(
                    topic = "lifecycle",
                    msg_key = "lifecycle.stop_all_on_exit",
                    count = running.len(),
                    "stopping servers before exit"
                );
                for id in &running {
                    if let Some(tx) = state.live.sender(id) {
                        let _ = tx.blocking_send(Request::Stop);
                    }
                }
                // Graceful stop saves the world; give it time, then leave regardless.
                let deadline = Instant::now() + Duration::from_secs(60);
                while Instant::now() < deadline && !state.live.ids().is_empty() {
                    std::thread::sleep(Duration::from_millis(200));
                }
                app.exit(0);
            }
        }
    });
}

fn ask(app: &AppHandle, lang: Language, count: usize) -> Decision {
    let (title, text, stop, keep, cancel) = match lang {
        Language::Ru => (
            "Серверы ещё работают",
            format!(
                "Работающих серверов: {count}. Остановить их перед выходом? Если оставить, они продолжат работать без окна и значка."
            ),
            "Остановить и выйти",
            "Оставить работать",
            "Отмена",
        ),
        Language::En => (
            "Servers are still running",
            format!(
                "Running servers: {count}. Stop them before quitting? If you keep them, they continue without a window or tray icon."
            ),
            "Stop and quit",
            "Keep running",
            "Cancel",
        ),
    };
    // Yes = stop, No = keep, Cancel = stay in the app.
    let answer = app
        .dialog()
        .message(text)
        .title(title)
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            stop.into(),
            keep.into(),
            cancel.into(),
        ))
        .blocking_show_with_result();
    use tauri_plugin_dialog::MessageDialogResult as R;
    match answer {
        R::Custom(c) if c == stop => Decision::Stop,
        R::Custom(c) if c == keep => Decision::Keep,
        R::Yes => Decision::Stop,
        R::No => Decision::Keep,
        _ => Decision::Cancel,
    }
}
