//! Server commands and live connections to `ugsm-host` processes.
//!
//! Each running server has one background task that holds the connection to
//! its host, forwards events to the UI as `server-event`, and relays
//! requests (console input, stop, kill). Closing the window does not stop
//! these tasks; quitting the app drops the connections but the hosts (and
//! servers) keep running and are re-attached on next start.

use crate::commands::{CmdResult, err};
use crate::state::AppState;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{broadcast, mpsc};
use ugsm_core::adapter::config::ConfigField;
use ugsm_core::adapter::lifecycle::ServerStatus;
use ugsm_core::adapter::versions::{GameVersion, Variant};
use ugsm_core::host_client::HostConnection;
use ugsm_core::host_protocol::{Event, Request};
use ugsm_core::install::InstallProgress;
use ugsm_core::instance::InstanceManifest;
use ugsm_core::servers::CreateRequest;

struct LiveServer {
    status: ServerStatus,
    pid: u32,
    tx: mpsc::Sender<Request>,
}

pub struct Live(Mutex<HashMap<String, LiveServer>>, broadcast::Sender<(String, String)>);

impl Default for Live {
    fn default() -> Self {
        Self(Mutex::default(), broadcast::channel(1024).0)
    }
}

impl Live {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, LiveServer>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Current status; a server without a live host is stopped.
    pub fn status(&self, server_id: &str) -> ServerStatus {
        self.lock().get(server_id).map_or(ServerStatus::Stopped, |l| l.status)
    }

    /// Channel to the server's host, if it is running.
    pub fn sender(&self, server_id: &str) -> Option<mpsc::Sender<Request>> {
        self.lock().get(server_id).map(|l| l.tx.clone())
    }

    /// Console lines of all servers as `(server_id, line)`, from now on.
    pub fn subscribe_output(&self) -> broadcast::Receiver<(String, String)> {
        self.1.subscribe()
    }

    /// Servers that have a live host.
    pub fn ids(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    /// Whether UGSM has a live host for this server (running, starting or stopping).
    pub fn is_running(&self, server_id: &str) -> bool {
        self.lock().contains_key(server_id)
    }
}

/// `ugsm-host` ships next to the app executable.
pub fn host_exe_path() -> PathBuf {
    let name = format!("ugsm-host{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

#[derive(Clone, Serialize)]
struct ServerEventPayload<'a> {
    server_id: &'a str,
    event: &'a Event,
}

#[derive(Clone, Serialize)]
struct InstallEventPayload {
    server_id: String,
    progress: Option<InstallProgress>,
    /// Set when the installation ended.
    finished: Option<InstallResult>,
}

#[derive(Clone, Serialize)]
struct InstallResult {
    ok: bool,
    code: Option<String>,
    message: Option<String>,
}

/// Connect to a server's host and pump events until it goes away.
fn attach(app: AppHandle, server_id: String, wait: Duration) {
    tauri::async_runtime::spawn(async move {
        let (mut conn, hello) = match HostConnection::connect(&server_id, wait).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(topic = "lifecycle", server = %server_id, msg_key = "lifecycle.attach_failed", error = %e, "could not attach to host");
                let state = app.state::<AppState>();
                let _ = state.db.lock().unwrap().clear_runtime(&server_id);
                let ev = Event::Status {
                    status: ServerStatus::Stopped,
                };
                let _ = app.emit(
                    "server-event",
                    ServerEventPayload {
                        server_id: &server_id,
                        event: &ev,
                    },
                );
                return;
            }
        };
        let (tx, mut rx) = mpsc::channel::<Request>(32);
        if let Event::Hello { status, pid, .. } = &hello {
            register_with_monitor(&app, &server_id, *pid);
            app.state::<AppState>().live.lock().insert(
                server_id.clone(),
                LiveServer {
                    status: *status,
                    pid: *pid,
                    tx,
                },
            );
            let ev = Event::Status { status: *status };
            let _ = app.emit(
                "server-event",
                ServerEventPayload {
                    server_id: &server_id,
                    event: &ev,
                },
            );
        }
        loop {
            tokio::select! {
                req = rx.recv() => match req {
                    Some(r) => {
                        if let Err(e) = conn.send(&r).await {
                            tracing::warn!(topic = "lifecycle", server = %server_id, error = %e, "lost connection to host");
                            break;
                        }
                    }
                    None => break,
                },
                ev = conn.next_event() => match ev {
                    Ok(Some(ev)) => {
                        if let Event::Status { status } = &ev
                            && let Some(l) = app.state::<AppState>().live.lock().get_mut(&server_id)
                        {
                            l.status = *status;
                        }
                        if let Event::Output { line, .. } = &ev {
                            // Nobody listening is the normal case.
                            let _ = app.state::<AppState>().live.1.send((server_id.clone(), line.clone()));
                        }
                        if let Event::Exited { code, expected } = &ev {
                            let level_crash = !expected;
                            if level_crash {
                                tracing::error!(topic = "lifecycle", server = %server_id, msg_key = "lifecycle.crashed", code = ?code, "server exited unexpectedly");
                            } else {
                                tracing::info!(topic = "lifecycle", server = %server_id, msg_key = "lifecycle.stopped", "server stopped");
                            }
                        }
                        let _ = app.emit("server-event", ServerEventPayload { server_id: &server_id, event: &ev });
                    }
                    // Host closed the pipe: the server is gone (or was killed).
                    Ok(None) | Err(_) => break,
                },
            }
        }
        let state = app.state::<AppState>();
        let removed = state.live.lock().remove(&server_id);
        if let Some(l) = &removed {
            crate::monitor::unwatch_servers(&app, &[l.pid]);
        }
        let last = removed.map(|l| l.status);
        let _ = state.db.lock().unwrap().clear_runtime(&server_id);
        // A host that vanished while the server was active was killed.
        if last.is_some_and(|s| s != ServerStatus::Stopped && s != ServerStatus::Crashed) {
            let ev = Event::Status {
                status: ServerStatus::Stopped,
            };
            let _ = app.emit(
                "server-event",
                ServerEventPayload {
                    server_id: &server_id,
                    event: &ev,
                },
            );
        }
    });
}

/// Lets the optional monitoring module track this server's process.
fn register_with_monitor(app: &AppHandle, server_id: &str, pid: u32) {
    if pid == 0 {
        return;
    }
    let row = app
        .state::<AppState>()
        .db
        .lock()
        .unwrap()
        .servers()
        .ok()
        .and_then(|rows| rows.into_iter().find(|r| r.id == server_id));
    let (label, game) = row.map_or((server_id.to_owned(), None), |r| (r.name, Some(r.game_id)));
    crate::monitor::watch_servers(
        app,
        &[ugsm_monitor_proto::WatchedProcess {
            pid,
            label,
            server_id: Some(server_id.to_owned()),
            game,
        }],
    );
}

/// On startup, reconnect to servers that kept running while the app was closed.
pub fn reattach_all(app: AppHandle) {
    let rows = app.state::<AppState>().db.lock().unwrap().runtimes().unwrap_or_default();
    for r in rows {
        tracing::info!(topic = "lifecycle", server = %r.server_id, msg_key = "lifecycle.reattach", "reattaching to running server");
        attach(app.clone(), r.server_id, Duration::from_secs(2));
    }
}

#[derive(Serialize)]
pub struct ServerView {
    id: String,
    game_id: String,
    name: String,
    root: String,
    version: Option<String>,
    variant: Option<String>,
    status: ServerStatus,
    pid: Option<u32>,
    installing: bool,
    /// The installation was interrupted: offer "continue" or "delete".
    incomplete: bool,
    /// Set when the instance folder or manifest is missing or unreadable.
    problem: Option<String>,
}

#[tauri::command]
pub fn list_servers(state: State<'_, AppState>) -> CmdResult<Vec<ServerView>> {
    let rows = state.db.lock().unwrap().servers()?;
    let live = state.live.lock();
    let installs = state.installs.lock().unwrap();
    Ok(rows
        .into_iter()
        .map(|r| {
            let manifest = InstanceManifest::load(std::path::Path::new(&r.root_path));
            let (version, variant, problem) = match &manifest {
                Ok(m) => (
                    m.version.game.clone(),
                    m.extra
                        .get("minecraft")
                        .and_then(|v| v.get("flavor"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    None,
                ),
                Err(e) => (None, None, Some(e.code().to_string())),
            };
            let l = live.get(&r.id);
            ServerView {
                status: l.map_or(ServerStatus::Stopped, |l| l.status),
                pid: l.map(|l| l.pid),
                installing: installs.contains_key(&r.id),
                incomplete: !installs.contains_key(&r.id)
                    && ugsm_core::servers::is_incomplete(std::path::Path::new(&r.root_path)),
                id: r.id,
                game_id: r.game_id,
                name: r.name,
                root: r.root_path,
                version,
                variant,
                problem,
            }
        })
        .collect())
}

#[derive(Serialize)]
pub struct VersionsView {
    variants: Vec<Variant>,
    versions: Vec<GameVersion>,
}

#[tauri::command]
pub async fn game_versions(state: State<'_, AppState>, game_id: String, variant: Option<String>) -> CmdResult<VersionsView> {
    let adapter = state.manager.registry.get(&game_id)?.clone();
    let Some(catalog) = adapter.versions() else {
        return Ok(VersionsView {
            variants: vec![],
            versions: vec![],
        });
    };
    let versions = catalog.list(variant.as_deref(), state.manager.fetcher.as_ref()).await?;
    Ok(VersionsView {
        variants: catalog.variants(),
        versions,
    })
}

#[derive(Serialize)]
pub struct InstallPreview {
    root: String,
    steps: usize,
    download_bytes: Option<u64>,
    disk_bytes: Option<u64>,
    agreements: Vec<ugsm_core::adapter::install::Agreement>,
    free_disk_bytes: Option<u64>,
    fields: Vec<ConfigField>,
}

fn free_space(path: &std::path::Path) -> Option<u64> {
    // Walk up to an existing ancestor and find its disk.
    let existing = path.ancestors().find(|p| p.exists())?;
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    disks
        .iter()
        .filter(|d| existing.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| d.available_space())
}

#[tauri::command]
pub async fn install_preview(state: State<'_, AppState>, request: CreateRequest) -> CmdResult<InstallPreview> {
    let paths = state.paths.lock().unwrap().clone();
    let prepared = state.manager.prepare(&paths, &request).await?;
    let fields = match state.manager.registry.get(&request.game_id)?.config() {
        Some(c) => c.fields(&prepared.instance)?,
        None => vec![],
    };
    Ok(InstallPreview {
        free_disk_bytes: free_space(&prepared.root),
        root: prepared.root.display().to_string(),
        steps: prepared.plan.steps.len(),
        download_bytes: prepared.plan.download_bytes,
        disk_bytes: prepared.plan.disk_bytes,
        agreements: prepared.plan.agreements,
        fields,
    })
}

/// Start creating a server. Returns its id at once; progress arrives as
/// `install-event`.
#[tauri::command]
pub async fn create_server(app: AppHandle, state: State<'_, AppState>, request: CreateRequest) -> CmdResult<String> {
    let paths = state.paths.lock().unwrap().clone();
    let prepared = state.manager.prepare(&paths, &request).await?;
    let missing: Vec<_> = prepared
        .plan
        .agreements
        .iter()
        .filter(|a| !request.accepted_agreements.contains(&a.label_key))
        .map(|a| a.label_key.clone())
        .collect();
    if !missing.is_empty() {
        return Err(err("agreement_required", missing.join(", ")));
    }
    // The server is in the database (and the list) before the id is returned.
    state.manager.register(&state.db, &prepared, &request)?;
    let id = prepared.instance.id.clone();
    spawn_install(app, id.clone(), paths, prepared, request);
    Ok(id)
}

/// Run the installation in the background and report it with `install-event`.
fn spawn_install(
    app: AppHandle,
    id: String,
    paths: ugsm_core::paths::AppPaths,
    prepared: ugsm_core::servers::Prepared,
    request: CreateRequest,
) {
    let state = app.state::<AppState>();
    let cancel = Arc::new(AtomicBool::new(false));
    state.installs.lock().unwrap().insert(id.clone(), cancel.clone());
    let task_id = id;
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let emit_app = app.clone();
        let sid = task_id.clone();
        let report = move |p: InstallProgress| {
            let _ = emit_app.emit(
                "install-event",
                InstallEventPayload {
                    server_id: sid.clone(),
                    progress: Some(p),
                    finished: None,
                },
            );
        };
        let result = state
            .manager
            .install(&state.db, &paths, &prepared, &request.config, &cancel, &report)
            .await;
        state.installs.lock().unwrap().remove(&task_id);
        let finished = match result {
            Ok(()) => InstallResult {
                ok: true,
                code: None,
                message: None,
            },
            Err(e) => InstallResult {
                ok: false,
                code: Some(e.code().into()),
                message: Some(e.to_string()),
            },
        };
        let _ = app.emit(
            "install-event",
            InstallEventPayload {
                server_id: task_id,
                progress: None,
                finished: Some(finished),
            },
        );
    });
}

/// Continue an interrupted (cancelled, failed or killed) installation.
#[tauri::command]
pub async fn resume_install(app: AppHandle, state: State<'_, AppState>, server_id: String) -> CmdResult<()> {
    if state.installs.lock().unwrap().contains_key(&server_id) {
        return Err(err("installing", &server_id));
    }
    let row = state
        .db
        .lock()
        .unwrap()
        .server(&server_id)?
        .ok_or_else(|| err("unknown_server", &server_id))?;
    let root = std::path::PathBuf::from(&row.root_path);
    let request = ugsm_core::servers::pending_install(&root).ok_or_else(|| err("nothing_to_resume", &server_id))?;
    let paths = state.paths.lock().unwrap().clone();
    let prepared = state.manager.prepare_resume(&paths, &request, &server_id, &root).await?;
    spawn_install(app, server_id, paths, prepared, request);
    Ok(())
}

/// Remove a server from the list, optionally with its folder. Backups are kept.
#[tauri::command]
pub fn delete_server(state: State<'_, AppState>, server_id: String, delete_files: bool) -> CmdResult<()> {
    if state.live.lock().contains_key(&server_id) {
        return Err(err("server_running", &server_id));
    }
    if state.installs.lock().unwrap().contains_key(&server_id) {
        return Err(err("installing", &server_id));
    }
    let row = state
        .db
        .lock()
        .unwrap()
        .server(&server_id)?
        .ok_or_else(|| err("unknown_server", &server_id))?;
    let root = std::path::PathBuf::from(&row.root_path);
    if delete_files && root.exists() {
        // Only a folder that is this server's own: the manifest must carry its id.
        match InstanceManifest::load(&root) {
            Ok(m) if m.id == server_id => {}
            _ => return Err(err("not_server_folder", root.display())),
        }
        std::fs::remove_dir_all(&root).map_err(|e| err("delete_failed", format!("{}: {e}", root.display())))?;
    }
    state.db.lock().unwrap().delete_server(&server_id)?;
    tracing::info!(topic = "lifecycle", server = %server_id, msg_key = "lifecycle.deleted", files = delete_files, "server deleted");
    Ok(())
}

#[tauri::command]
pub fn cancel_install(state: State<'_, AppState>, server_id: String) {
    if let Some(flag) = state.installs.lock().unwrap().get(&server_id) {
        flag.store(true, Ordering::SeqCst);
    }
}

#[tauri::command]
pub async fn start_server(app: AppHandle, state: State<'_, AppState>, server_id: String) -> CmdResult<()> {
    // «Перезапустить»: хост уже сообщил `stopped`, но запись `live` убирается
    // только после закрытия пайпа. Ждём этого, а не отвечаем `already_running`.
    for _ in 0..150 {
        let status = state.live.lock().get(&server_id).map(|l| l.status);
        match status {
            Some(ServerStatus::Stopped | ServerStatus::Crashed) => tokio::time::sleep(Duration::from_millis(100)).await,
            _ => break,
        }
    }
    if state.live.lock().contains_key(&server_id) {
        return Err(err("already_running", &server_id));
    }
    if state.installs.lock().unwrap().contains_key(&server_id) {
        return Err(err("installing", &server_id));
    }
    if let Ok(Some(row)) = state.db.lock().unwrap().server(&server_id)
        && ugsm_core::servers::is_incomplete(std::path::Path::new(&row.root_path))
    {
        return Err(err("install_incomplete", &server_id));
    }
    let paths = state.paths.lock().unwrap().clone();
    if !state.host_exe.is_file() {
        return Err(err("host_missing", state.host_exe.display()));
    }
    state.manager.start(&state.db, &paths, &state.host_exe, &server_id)?;
    attach(app, server_id, Duration::from_secs(10));
    Ok(())
}

async fn send(state: &State<'_, AppState>, server_id: &str, req: Request) -> CmdResult<()> {
    let tx = state
        .live
        .lock()
        .get(server_id)
        .map(|l| l.tx.clone())
        .ok_or_else(|| err("not_running", server_id))?;
    tx.send(req).await.map_err(|_| err("not_running", server_id))
}

#[tauri::command]
pub async fn stop_server(state: State<'_, AppState>, server_id: String) -> CmdResult<()> {
    tracing::info!(topic = "lifecycle", server = %server_id, msg_key = "lifecycle.stop", "graceful stop requested");
    send(&state, &server_id, Request::Stop).await
}

#[tauri::command]
pub async fn kill_server(state: State<'_, AppState>, server_id: String) -> CmdResult<()> {
    tracing::warn!(topic = "lifecycle", server = %server_id, msg_key = "lifecycle.kill", "force stop requested by user");
    send(&state, &server_id, Request::Kill).await
}

#[tauri::command]
pub async fn send_console(state: State<'_, AppState>, server_id: String, line: String) -> CmdResult<()> {
    if line.contains(['\n', '\r']) {
        return Err(err("invalid_input", "one line at a time"));
    }
    send(&state, &server_id, Request::Stdin { line }).await
}

/// Last lines of the console log, for opening the console of a server that
/// was started before the window was opened.
#[tauri::command]
pub fn console_backlog(state: State<'_, AppState>, server_id: String, lines: usize) -> CmdResult<Vec<String>> {
    let path = state
        .paths
        .lock()
        .unwrap()
        .logs_dir
        .join("servers")
        .join(&server_id)
        .join("console.log");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    Ok(all[all.len().saturating_sub(lines.min(5000))..]
        .iter()
        .map(|s| s.to_string())
        .collect())
}

#[tauri::command]
pub fn console_commands(
    state: State<'_, AppState>,
    server_id: String,
) -> CmdResult<Vec<ugsm_core::adapter::console::SuggestedCommand>> {
    let row = state
        .db
        .lock()
        .unwrap()
        .server(&server_id)?
        .ok_or_else(|| err("unknown_server", &server_id))?;
    let adapter = state.manager.registry.get(&row.game_id)?;
    Ok(adapter.console().map(|c| c.suggested_commands()).unwrap_or_default())
}

fn system_info() -> ugsm_core::adapter::advisor::SystemInfo {
    use sysinfo::{MemoryRefreshKind, RefreshKind, System};
    let total = System::new_with_specifics(RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram()))
        .map_or(0, |sys| sys.total_memory());
    ugsm_core::adapter::advisor::SystemInfo {
        total_ram_mb: total / (1024 * 1024),
        logical_cpus: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
        physical_cpus: System::physical_core_count().ok().map(|n| n as u32),
    }
}

/// Suggestions for the given settings. Nothing is changed here: the UI shows
/// them and the user applies what they agree with.
#[tauri::command]
pub fn config_advice(
    state: State<'_, AppState>,
    game_id: String,
    variant: Option<String>,
    values: BTreeMap<String, Value>,
) -> CmdResult<Vec<ugsm_core::adapter::advisor::Recommendation>> {
    let adapter = state.manager.registry.get(&game_id)?;
    Ok(adapter
        .advisor()
        .map(|a| a.advise(variant.as_deref(), &values, &system_info()))
        .unwrap_or_default())
}

#[derive(Serialize)]
pub struct ConfigView {
    fields: Vec<ConfigField>,
    values: BTreeMap<String, Value>,
}

fn load_instance(state: &State<'_, AppState>, server_id: &str) -> CmdResult<(InstanceManifest, PathBuf)> {
    let row = state
        .db
        .lock()
        .unwrap()
        .server(server_id)?
        .ok_or_else(|| err("unknown_server", server_id))?;
    let root = PathBuf::from(row.root_path);
    Ok((InstanceManifest::load(&root)?, root))
}

#[tauri::command]
pub fn server_config(state: State<'_, AppState>, server_id: String) -> CmdResult<ConfigView> {
    let (m, root) = load_instance(&state, &server_id)?;
    let adapter = state.manager.registry.get(&m.game_id)?;
    let schema = adapter.config().ok_or_else(|| err("not_supported", "config"))?;
    Ok(ConfigView {
        fields: schema.fields(&m)?,
        values: schema.read(&m, &root)?,
    })
}

#[tauri::command]
pub async fn save_server_config(app: AppHandle, server_id: String, values: BTreeMap<String, Value>) -> CmdResult<()> {
    // Off the main thread: a copy of a running server talks to its host.
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (m, root) = {
            let row = state
                .db
                .lock()
                .unwrap()
                .server(&server_id)?
                .ok_or_else(|| err("unknown_server", &server_id))?;
            let root = PathBuf::from(row.root_path);
            (InstanceManifest::load(&root)?, root)
        };
        // A change that swaps the loaded world (level-name, seed) gets a copy first.
        let adapter = state.manager.registry.get(&m.game_id)?;
        if let Some(schema) = adapter.config()
            && schema.plan_write(&m, &root, &values)?.requires_backup
        {
            crate::maintenance::backup_before_change(&state, &server_id, "config")?;
        }
        state.manager.apply_config(&m, &root, &values)?;
        tracing::info!(topic = "app", server = %server_id, msg_key = "config.saved", "server settings saved");
        Ok(())
    })
    .await
    .map_err(|e| err("generic", e))?
}
