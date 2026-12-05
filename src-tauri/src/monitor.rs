//! Optional monitoring module: Tauri commands and the live connection.
//!
//! The module (`ugsm-monitor.exe`) is a separate process started on demand;
//! everything here is a thin layer over `ugsm-monitor-client`. Commands are
//! async and run the blocking client in `spawn_blocking`.
//!
//! Events: `monitor://metrics` (Snapshot), `monitor://disconnected`
//! (`{ reason }`), `monitor://install-progress` (install `Progress`).

use crate::state::AppState;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};
use ugsm_monitor_client::http::HttpFetcher;
use ugsm_monitor_client::install::{self, Progress};
use ugsm_monitor_client::{Client, Error, Event, Store, launcher, releases};
use ugsm_monitor_proto::{Capability, HistoryQuery, HistoryResult, ModuleConfig, WatchedProcess};

const EV_METRICS: &str = "monitor://metrics";
const EV_DISCONNECTED: &str = "monitor://disconnected";
const EV_PROGRESS: &str = "monitor://install-progress";

#[derive(Debug, Serialize)]
pub struct MonitorError {
    code: String,
    message: String,
}

impl MonitorError {
    fn new(code: &str, message: impl ToString) -> Self {
        Self {
            code: code.into(),
            message: message.to_string(),
        }
    }
}

impl From<Error> for MonitorError {
    fn from(e: Error) -> Self {
        Self::new(e.code(), &e)
    }
}

impl From<std::io::Error> for MonitorError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", e)
    }
}

type CmdResult<T> = Result<T, MonitorError>;

struct Live {
    client: Arc<Client>,
    generation: u64,
    /// Cleared on stop so no event is emitted afterwards.
    active: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct MonitorState {
    live: Mutex<Option<Live>>,
    /// Serializes starting live monitoring.
    start_lock: Mutex<()>,
    /// Install or uninstall in progress.
    busy: AtomicBool,
    /// The last handshake failed on the major version.
    incompatible: AtomicBool,
    generation: AtomicU64,
    /// Servers registered by the server host; sent to every new connection.
    watched: Mutex<BTreeMap<u32, WatchedProcess>>,
}

impl MonitorState {
    fn live_client(&self) -> Option<Arc<Client>> {
        let mut live = self.live.lock().unwrap();
        if live.as_ref().is_some_and(|l| !l.client.is_connected()) {
            *live = None;
        }
        live.as_ref().map(|l| l.client.clone())
    }

    fn note<T>(&self, r: &Result<T, Error>) {
        match r {
            Ok(_) => self.incompatible.store(false, Ordering::Relaxed),
            Err(Error::Incompatible(_)) => self.incompatible.store(true, Ordering::Relaxed),
            Err(_) => {}
        }
    }
}

/// Holds `MonitorState::busy` for an install/uninstall.
struct BusyGuard<'a>(&'a AtomicBool);

impl<'a> BusyGuard<'a> {
    fn take(flag: &'a AtomicBool) -> CmdResult<Self> {
        if flag.swap(true, Ordering::SeqCst) {
            return Err(Error::Busy("the monitoring module is being installed or removed".into()).into());
        }
        Ok(Self(flag))
    }
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Serialize)]
pub struct InstalledInfo {
    version: String,
    path: String,
}

#[derive(Serialize)]
pub struct MonitorStatus {
    installed: Option<InstalledInfo>,
    running: bool,
    protocol: Option<String>,
    capabilities: Vec<Capability>,
    incompatible: bool,
    config: Option<ModuleConfig>,
}

#[derive(Serialize)]
pub struct LatestRelease {
    version: String,
    size_bytes: u64,
    published_at: String,
    release_url: String,
}

#[derive(Serialize)]
pub struct UpdateCheck {
    latest: Option<LatestRelease>,
    /// True only if a module is installed and the release is newer.
    update_available: bool,
}

#[derive(Clone, Serialize)]
struct Disconnected {
    reason: String,
}

fn client_name() -> String {
    concat!("ugsm/", env!("CARGO_PKG_VERSION")).to_owned()
}

fn store(app: &AppHandle) -> Store {
    Store::new(&app.state::<AppState>().paths.lock().unwrap().modules_dir)
}

fn endpoint() -> CmdResult<String> {
    Ok(ugsm_monitor_proto::endpoint::default_endpoint()?)
}

async fn blocking<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&AppHandle) -> CmdResult<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(move || f(&app))
        .await
        .map_err(|e| MonitorError::new("io", e))?
}

/// Status; connection details come from `client` (if connected).
fn status_with(app: &AppHandle, client: Option<&Client>) -> CmdResult<MonitorStatus> {
    let state = app.state::<MonitorState>();
    let installed = store(app).current()?.map(|i| InstalledInfo {
        version: i.version.to_string(),
        path: i.exe.to_string_lossy().into_owned(),
    });
    let mut s = MonitorStatus {
        installed,
        running: false,
        protocol: None,
        capabilities: Vec::new(),
        incompatible: state.incompatible.load(Ordering::Relaxed),
        config: None,
    };
    if let Some(c) = client.filter(|c| c.is_connected())
        && let Some(h) = c.hello_result()
    {
        s.running = true;
        s.protocol = Some(h.protocol.clone());
        s.capabilities = h.capabilities.clone();
        // An all-`None` configure only reads the effective settings.
        s.config = c.configure(&ModuleConfig::default()).ok();
    }
    Ok(s)
}

/// The live connection, or a short-lived one (starting the module if needed).
fn some_client(app: &AppHandle) -> CmdResult<Arc<Client>> {
    let state = app.state::<MonitorState>();
    if let Some(c) = state.live_client() {
        return Ok(c);
    }
    let r = launcher::ensure_running(&store(app), &endpoint()?, &client_name());
    state.note(&r);
    Ok(Arc::new(r?))
}

#[tauri::command]
pub async fn monitor_status(app: AppHandle) -> CmdResult<MonitorStatus> {
    blocking(app, |app| {
        let client = app.state::<MonitorState>().live_client();
        status_with(app, client.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn monitor_check_update(app: AppHandle) -> CmdResult<UpdateCheck> {
    blocking(app, |app| {
        let latest = releases::latest_release(&HttpFetcher::new(&client_name()))?;
        let installed = store(app).current()?;
        let update_available = matches!((&latest, &installed), (Some(l), Some(i)) if l.version > i.version);
        Ok(UpdateCheck {
            latest: latest.map(|r| LatestRelease {
                version: r.version.to_string(),
                size_bytes: r.zip.size,
                published_at: r.published_at,
                release_url: r.html_url,
            }),
            update_available,
        })
    })
    .await
}

#[tauri::command]
pub async fn monitor_install(app: AppHandle) -> CmdResult<MonitorStatus> {
    blocking(app, |app| {
        let state = app.state::<MonitorState>();
        let _busy = BusyGuard::take(&state.busy)?;
        if state.live_client().is_some() {
            return Err(Error::Busy("stop live monitoring before updating the module".into()).into());
        }
        let fetcher = HttpFetcher::new(&client_name());
        let release = releases::latest_release(&fetcher)?.ok_or(Error::NoRelease)?;
        let mut progress = |p: Progress| {
            let _ = app.emit(EV_PROGRESS, p);
        };
        let r = install::install(
            &store(app),
            &fetcher,
            &release,
            ugsm_monitor_client::PUBLIC_KEY,
            &endpoint()?,
            &client_name(),
            None,
            &mut progress,
            &AtomicBool::new(false),
        );
        state.note(&r);
        let client = r?;
        tracing::info!(topic = "app", msg_key = "monitor.installed", version = %release.version, "monitoring module installed");
        // Report the fresh handshake; the module idles out once we drop it.
        status_with(app, Some(&client))
    })
    .await
}

#[tauri::command]
pub async fn monitor_uninstall(app: AppHandle, remove_history: bool) -> CmdResult<MonitorStatus> {
    blocking(app, move |app| {
        let state = app.state::<MonitorState>();
        let _busy = BusyGuard::take(&state.busy)?;
        stop_live_now(app);
        launcher::stop_running(&endpoint()?, &client_name(), None)?;
        store(app).uninstall(!remove_history)?;
        state.incompatible.store(false, Ordering::Relaxed);
        tracing::info!(
            topic = "app",
            msg_key = "monitor.uninstalled",
            remove_history,
            "monitoring module removed"
        );
        status_with(app, None)
    })
    .await
}

#[tauri::command]
pub async fn monitor_start_live(app: AppHandle, interval_ms: u32) -> CmdResult<MonitorStatus> {
    blocking(app, move |app| {
        let state = app.state::<MonitorState>();
        if state.busy.load(Ordering::SeqCst) {
            return Err(Error::Busy("the monitoring module is being installed or removed".into()).into());
        }
        let _start = state.start_lock.lock().unwrap();
        if let Some(c) = state.live_client() {
            c.subscribe(interval_ms)?;
            return status_with(app, Some(&c));
        }
        let r = launcher::ensure_running(&store(app), &endpoint()?, &client_name());
        state.note(&r);
        let client = Arc::new(r?);
        let events = client
            .take_events()
            .ok_or_else(|| MonitorError::new("io", "event channel already taken"))?;
        let watched: Vec<WatchedProcess> = state.watched.lock().unwrap().values().cloned().collect();
        if !watched.is_empty() {
            client.watch(&watched)?;
        }
        client.subscribe(interval_ms)?;

        let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let active = Arc::new(AtomicBool::new(true));
        {
            let app = app.clone();
            let active = active.clone();
            std::thread::Builder::new()
                .name("ugsm-monitor-events".into())
                .spawn(move || forward_events(&app, &events, generation, &active))?;
        }
        *state.live.lock().unwrap() = Some(Live {
            client: client.clone(),
            generation,
            active,
        });
        status_with(app, Some(&client))
    })
    .await
}

#[tauri::command]
pub async fn monitor_stop_live(app: AppHandle) -> CmdResult<()> {
    blocking(app, |app| {
        stop_live_now(app);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn monitor_history(app: AppHandle, query: HistoryQuery) -> CmdResult<HistoryResult> {
    blocking(app, move |app| Ok(some_client(app)?.history(&query)?)).await
}

#[tauri::command]
pub async fn monitor_configure(app: AppHandle, config: ModuleConfig) -> CmdResult<ModuleConfig> {
    blocking(app, move |app| Ok(some_client(app)?.configure(&config)?)).await
}

/// Runs until the connection's reader stops (the channel then closes).
fn forward_events(app: &AppHandle, events: &Receiver<Event>, generation: u64, active: &AtomicBool) {
    for ev in events {
        if !active.load(Ordering::SeqCst) {
            continue;
        }
        match ev {
            Event::Metrics(s) => {
                let _ = app.emit(EV_METRICS, &*s);
            }
            Event::Disconnected(reason) => {
                let state = app.state::<MonitorState>();
                let mut live = state.live.lock().unwrap();
                if live.as_ref().is_some_and(|l| l.generation == generation) {
                    *live = None;
                }
                drop(live);
                tracing::warn!(topic = "app", msg_key = "monitor.disconnected", reason = %reason, "monitoring module went away");
                let _ = app.emit(EV_DISCONNECTED, Disconnected { reason });
            }
        }
    }
}

fn take_live(app: &AppHandle) -> Option<Live> {
    let live = app.state::<MonitorState>().live.lock().unwrap().take()?;
    live.active.store(false, Ordering::SeqCst);
    Some(live)
}

/// Unsubscribes and closes the live connection (blocking, up to the call timeout).
fn stop_live_now(app: &AppHandle) {
    if let Some(live) = take_live(app) {
        let _ = live.client.unsubscribe();
    }
}

/// Stops live monitoring without blocking the caller. Used when the main
/// window is destroyed (going to tray): no metrics flow while hidden.
pub fn stop_live(app: &AppHandle) {
    if let Some(live) = take_live(app) {
        std::thread::spawn(move || {
            let _ = live.client.unsubscribe();
        });
    }
}

/// App exit: just close the connection; the module idles out by itself.
pub fn on_exit(app: &AppHandle) {
    drop(take_live(app));
}

/// Integration point for the server host: registers (adds or updates by pid)
/// server processes with the module. Kept in memory and sent to every new
/// live connection; forwarded right away if one exists. Never blocks.
#[allow(dead_code)] // Called by the server host (not wired yet).
pub fn watch_servers(app: &AppHandle, processes: &[WatchedProcess]) {
    let state = app.state::<MonitorState>();
    {
        let mut w = state.watched.lock().unwrap();
        for p in processes {
            w.insert(p.pid, p.clone());
        }
    }
    if let Some(c) = state.live_client() {
        let processes = processes.to_vec();
        std::thread::spawn(move || {
            let _ = c.watch(&processes);
        });
    }
}

/// Counterpart of [`watch_servers`] for stopped servers.
#[allow(dead_code)] // Called by the server host (not wired yet).
pub fn unwatch_servers(app: &AppHandle, pids: &[u32]) {
    let state = app.state::<MonitorState>();
    {
        let mut w = state.watched.lock().unwrap();
        for pid in pids {
            w.remove(pid);
        }
    }
    if let Some(c) = state.live_client() {
        let pids = pids.to_vec();
        std::thread::spawn(move || {
            let _ = c.unwatch(&pids);
        });
    }
}
