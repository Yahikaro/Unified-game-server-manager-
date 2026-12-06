//! Commands and background work for backups and diagnostics. The logic lives
//! in `ugsm_core::backup` / `ugsm_core::diagnostics`; this module finds the
//! server, builds contexts and runs blocking work off the UI thread.

use crate::commands::{CmdResult, CommandError};
use crate::state::AppState;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt as _;
use ugsm_core::adapter::{GameAdapter, ServerStatus};
use ugsm_core::backup::{self, BackupContext, BeforeChange, Reason, Slot};
use ugsm_core::diagnostics::{self, DiagContext, Fix, FixRecord, Report, ServerCtx, SystemProbes};
use ugsm_core::instance::{InstanceManifest, MANIFEST_DIR};

/// How long a "before restore" copy is kept if the user never decides.
const RESTORE_UNDO_MAX_AGE: Duration = Duration::from_secs(24 * 3600);
const SCHEDULER_TICK: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize)]
pub struct ServerRef {
    id: String,
    name: String,
    game_id: String,
    status: ServerStatus,
    root: String,
}

/// A server as found in the index, with what the commands need.
struct Server {
    reference: ServerRef,
    root: PathBuf,
    adapter: Arc<dyn GameAdapter>,
}

impl Server {
    fn running(&self) -> bool {
        self.reference.status.is_active()
    }
    fn manifest(&self) -> CmdResult<InstanceManifest> {
        Ok(InstanceManifest::load(&self.root)?)
    }
}

fn parse_status(s: &str) -> ServerStatus {
    serde_json::from_value(serde_json::Value::String(s.to_owned())).unwrap_or(ServerStatus::Stopped)
}

fn all_servers(state: &AppState) -> CmdResult<Vec<Server>> {
    let rows: Vec<(String, String, String, String, String)> = {
        let db = state.db.lock().unwrap();
        let mut stmt = db
            .conn()
            .prepare("SELECT id, name, game_id, root_path, last_seen_status FROM servers ORDER BY name")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        rows.collect::<Result<_, _>>()?
    };
    Ok(rows
        .into_iter()
        // A server of a game this build doesn't know is skipped, not an error.
        .filter_map(|(id, name, game_id, root, status)| {
            let adapter = state.manager.registry.get(&game_id).ok()?.clone();
            Some(Server {
                root: PathBuf::from(&root),
                adapter,
                reference: ServerRef {
                    id,
                    name,
                    game_id,
                    status: parse_status(&status),
                    root,
                },
            })
        })
        .collect())
}

fn server(state: &AppState, id: &str) -> CmdResult<Server> {
    all_servers(state)?
        .into_iter()
        .find(|s| s.reference.id == id)
        .ok_or_else(|| CommandError::new("server_not_found", id))
}

fn backups_dir(state: &AppState) -> PathBuf {
    state.paths.lock().unwrap().backups_dir.clone()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> CmdResult<T> + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| CommandError::new("generic", e))?
}

fn with_target<T>(
    state: &AppState,
    server_id: &str,
    target_id: &str,
    f: impl FnOnce(&BackupContext) -> CmdResult<T>,
) -> CmdResult<T> {
    let server = server(state, server_id)?;
    let manifest = server.manifest()?;
    let target = backup::targets_for(server.adapter.as_ref(), &manifest)
        .into_iter()
        .find(|t| t.id == target_id)
        .ok_or_else(|| CommandError::new("backup_slot_empty", target_id))?;
    let ctx = BackupContext {
        server_id,
        root: &server.root,
        instance: &manifest,
        target: &target,
        store_dir: backup::store_dir(&backups_dir(state), server_id, target_id),
        running: server.running(),
        // The process host (Phase 3) provides a console link; until then a
        // running server is backed up with the stable-snapshot strategy.
        live: None,
        save_control: server.adapter.save_control(),
    };
    f(&ctx)
}

// ---------------------------------------------------------------------------
// Servers and backups
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn maintenance_servers(state: State<'_, AppState>) -> CmdResult<Vec<ServerRef>> {
    Ok(all_servers(&state)?.into_iter().map(|s| s.reference).collect())
}

#[tauri::command]
pub async fn list_backups(app: AppHandle, server_id: String) -> CmdResult<Vec<backup::TargetStatus>> {
    blocking(move || {
        let state = app.state::<AppState>();
        let server = server(&state, &server_id)?;
        let manifest = server.manifest()?;
        let dir = backups_dir(&state);
        backup::targets_for(server.adapter.as_ref(), &manifest)
            .iter()
            .map(|t| Ok(backup::status(&backup::store_dir(&dir, &server_id, &t.id), t, &server.root)?))
            .collect()
    })
    .await
}

#[tauri::command]
pub async fn create_backup(app: AppHandle, server_id: String, target_id: String) -> CmdResult<backup::SlotInfo> {
    blocking(move || {
        let state = app.state::<AppState>();
        with_target(&state, &server_id, &target_id, |ctx| {
            backup::recover_interrupted(&ctx.store_dir)?;
            let info = backup::create(ctx, Reason::Manual)?;
            tracing::info!(topic = "backup", msg_key = "backup.created", server = %server_id, target = %target_id, "backup created");
            Ok(info)
        })
    })
    .await
}

#[tauri::command]
pub async fn verify_backup(app: AppHandle, server_id: String, target_id: String, slot: Slot) -> CmdResult<backup::VerifyReport> {
    blocking(move || {
        let state = app.state::<AppState>();
        let store = backup::store_dir(&backups_dir(&state), &server_id, &target_id);
        let r = backup::verify(&store, slot)?;
        if !r.ok {
            tracing::warn!(topic = "backup", msg_key = "backup.verify_failed", server = %server_id, target = %target_id, "backup failed verification");
        }
        Ok(r)
    })
    .await
}

#[tauri::command]
pub async fn restore_backup(
    app: AppHandle,
    server_id: String,
    target_id: String,
    slot: Slot,
) -> CmdResult<backup::RestoreReport> {
    blocking(move || {
        let state = app.state::<AppState>();
        with_target(&state, &server_id, &target_id, |ctx| {
            let r = backup::restore(ctx, slot)?;
            tracing::info!(topic = "backup", msg_key = "backup.restored", server = %server_id, target = %target_id, "backup restored");
            Ok(r)
        })
    })
    .await
}

#[tauri::command]
pub async fn undo_restore(app: AppHandle, server_id: String, target_id: String) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        let s = server(&state, &server_id)?;
        if s.running() {
            return Err(CommandError::new("restore_server_running", &server_id));
        }
        Ok(backup::undo_restore(&s.root, &target_id)?)
    })
    .await
}

#[tauri::command]
pub async fn finalize_restore(app: AppHandle, server_id: String, target_id: String) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        let s = server(&state, &server_id)?;
        Ok(backup::finalize_restore(&s.root, &target_id)?)
    })
    .await
}

#[tauri::command]
pub fn set_backup_schedule(
    state: State<'_, AppState>,
    server_id: String,
    target_id: String,
    interval_minutes: Option<u32>,
) -> CmdResult<()> {
    server(&state, &server_id)?;
    let store = backup::store_dir(&backups_dir(&state), &server_id, &target_id);
    Ok(backup::set_schedule(&store, interval_minutes)?)
}

#[tauri::command]
pub fn open_backup_folder(app: AppHandle, state: State<'_, AppState>, server_id: String, target_id: String) -> CmdResult<()> {
    server(&state, &server_id)?;
    let store = backup::store_dir(&backups_dir(&state), &server_id, &target_id);
    std::fs::create_dir_all(&store)?;
    app.opener()
        .open_path(store.to_string_lossy(), None::<&str>)
        .map_err(|e| CommandError::new("open_failed", e))
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct AppliedFix {
    record: FixRecord,
    backup: &'static str,
}

fn run_report(state: &AppState, server_id: Option<&str>) -> CmdResult<Report> {
    let paths = state.paths.lock().unwrap().clone();
    let probes = SystemProbes::default();
    let Some(id) = server_id else {
        return Ok(diagnostics::run(
            &DiagContext {
                paths: &paths,
                server: None,
            },
            &probes.probes(),
        ));
    };
    let servers = all_servers(state)?;
    let s = servers
        .iter()
        .find(|s| s.reference.id == id)
        .ok_or_else(|| CommandError::new("server_not_found", id))?;
    let manifest = InstanceManifest::load(&s.root).ok();
    // Ports used by the other UGSM servers, to catch two servers on one port.
    let mut other_ports = Vec::new();
    for o in servers.iter().filter(|o| o.reference.id != id) {
        let (Some(dp), Ok(m)) = (o.adapter.diagnostics(), InstanceManifest::load(&o.root)) else {
            continue;
        };
        for p in dp.ports(&m, &o.root) {
            other_ports.push((o.reference.name.clone(), p.port, p.udp));
        }
    }
    let ctx = DiagContext {
        paths: &paths,
        server: Some(ServerCtx {
            id,
            name: &s.reference.name,
            root: &s.root,
            instance: manifest.as_ref(),
            adapter: s.adapter.as_ref(),
            running: s.running(),
            other_ports,
        }),
    };
    let report = diagnostics::run(&ctx, &probes.probes());
    tracing::info!(
        topic = "diagnostics",
        msg_key = "diagnostics.ran",
        findings = report.findings.len(),
        "diagnostics ran"
    );
    Ok(report)
}

/// Fixes of a server are journaled inside the server (`.ugsm/fixes`), fixes of
/// app folders next to the settings.
fn journal_root(state: &AppState, server_id: Option<&str>) -> CmdResult<PathBuf> {
    Ok(match server_id {
        Some(id) => server(state, id)?.root.join(MANIFEST_DIR).join("fixes"),
        None => state.paths.lock().unwrap().config_dir.join("fixes"),
    })
}

fn fix_touches_server(fix: &Fix, root: &Path) -> bool {
    match fix {
        Fix::EditKeyValue { file, .. } => file.starts_with(root),
        Fix::ClearReadOnly { paths } => paths.iter().any(|p| p.starts_with(root)),
        // Creating an empty folder destroys nothing.
        Fix::CreateDirectory { .. } => false,
    }
}

#[tauri::command]
pub async fn run_diagnostics(app: AppHandle, server_id: Option<String>) -> CmdResult<Report> {
    blocking(move || run_report(&app.state::<AppState>(), server_id.as_deref())).await
}

#[tauri::command]
pub async fn apply_fix(app: AppHandle, server_id: Option<String>, finding_id: String) -> CmdResult<AppliedFix> {
    blocking(move || {
        let state = app.state::<AppState>();
        // Never trust a fix sent by the UI: re-check and take it from a fresh report.
        let report = run_report(&state, server_id.as_deref())?;
        let fix = diagnostics::find_fix(&report, &finding_id).ok_or_else(|| CommandError::new("fix_not_found", &finding_id))?;

        let mut backup_state = "not_needed";
        if let Some(id) = server_id.as_deref() {
            let s = server(&state, id)?;
            if fix_touches_server(&fix, &s.root) {
                let manifest = s.manifest()?;
                let targets = backup::targets_for(s.adapter.as_ref(), &manifest);
                let target = targets
                    .iter()
                    .find(|t| t.before_changes)
                    .or(targets.first())
                    .cloned()
                    .ok_or_else(|| CommandError::new("backup_source_missing", id))?;
                backup_state = with_target(&state, id, &target.id, |ctx| {
                    backup::recover_interrupted(&ctx.store_dir)?;
                    Ok(match backup::ensure_before_change(ctx, "fix")? {
                        BeforeChange::Created(_) => "created",
                        BeforeChange::AlreadyCurrent => "already_current",
                    })
                })?;
            }
        }
        let record = diagnostics::apply_fix(&fix, &journal_root(&state, server_id.as_deref())?)?;
        tracing::info!(topic = "diagnostics", msg_key = "diagnostics.fix_applied", finding = %finding_id, "fix applied");
        Ok(AppliedFix {
            record,
            backup: backup_state,
        })
    })
    .await
}

#[tauri::command]
pub async fn undo_fix(app: AppHandle, server_id: Option<String>, record_id: String) -> CmdResult<()> {
    blocking(move || {
        let state = app.state::<AppState>();
        diagnostics::undo_fix(&journal_root(&state, server_id.as_deref())?, &record_id)?;
        tracing::info!(topic = "diagnostics", msg_key = "diagnostics.fix_undone", record = %record_id, "fix undone");
        Ok(())
    })
    .await
}

#[tauri::command]
pub fn list_fixes(state: State<'_, AppState>, server_id: Option<String>) -> CmdResult<Vec<FixRecord>> {
    Ok(diagnostics::list_fixes(&journal_root(&state, server_id.as_deref())?))
}

// ---------------------------------------------------------------------------
// Background: crash recovery on start, scheduled backups
// ---------------------------------------------------------------------------

/// One pass over all servers: finish interrupted rotations, drop stale
/// restore-undo copies, and make the backups that are due.
fn maintenance_pass(state: &AppState, startup: bool) {
    let Ok(servers) = all_servers(state) else { return };
    let dir = backups_dir(state);
    let now = time::OffsetDateTime::now_utc();
    for s in servers {
        let Ok(manifest) = s.manifest() else { continue };
        if startup && let Err(e) = backup::cleanup_stale_restore_undo(&s.root, RESTORE_UNDO_MAX_AGE) {
            tracing::warn!(topic = "backup", msg_key = "backup.undo_cleanup_failed", error = %e, "restore undo cleanup failed");
        }
        for target in backup::targets_for(s.adapter.as_ref(), &manifest) {
            let store = backup::store_dir(&dir, &s.reference.id, &target.id);
            if startup
                && store.exists()
                && let Err(e) = backup::recover_interrupted(&store)
            {
                tracing::warn!(topic = "backup", msg_key = "backup.recover_failed", error = %e, "could not finish interrupted backup");
            }
            if backup::schedule(&store, &target).is_none() || !backup::is_due(&store, &target, now) {
                continue;
            }
            let ctx = BackupContext {
                server_id: &s.reference.id,
                root: &s.root,
                instance: &manifest,
                target: &target,
                store_dir: store.clone(),
                running: s.running(),
                live: None,
                save_control: s.adapter.save_control(),
            };
            match backup::create(&ctx, Reason::Scheduled) {
                Ok(_) => {
                    tracing::info!(topic = "backup", msg_key = "backup.scheduled_created", server = %s.reference.id, target = %target.id, "scheduled backup created")
                }
                Err(e) => {
                    tracing::error!(topic = "backup", msg_key = "backup.scheduled_failed", code = e.code(), error = %e, "scheduled backup failed")
                }
            }
        }
    }
}

pub fn start_background(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("ugsm-maintenance".into())
        .spawn(move || {
            maintenance_pass(&app.state::<AppState>(), true);
            loop {
                std::thread::sleep(SCHEDULER_TICK);
                maintenance_pass(&app.state::<AppState>(), false);
            }
        })
        .expect("spawn maintenance thread");
}
