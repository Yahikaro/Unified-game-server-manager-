//! Mod operations on a configured server: the glue between the adapter's
//! [`ModPlatform`], the core checks ([`resolve`]), the journaled
//! [`transaction`], [`history`] and [`collection`]s. The Tauri commands are thin
//! wrappers around these functions.
//!
//! What UGSM installed is tracked in `<server>/.ugsm/mods.json` (key + files +
//! SHA-256). That is how `Origin::Ugsm` is known, how manual edits of such files
//! are detected, and why mods found on disk are never removed by a collection.

use super::collection::{CollectionDiff, ModCollection};
use super::history::{self, HistoryAction, NewHistoryEntry, Outcome};
use super::model::*;
use super::transaction::{self, ApplyError, TxOptions};
use super::{resolve, version};
use crate::adapter::{GameAdapter, ModContext, ModPlatform, Registry};
use crate::fsutil::write_atomic;
use crate::instance::{InstanceManifest, MANIFEST_DIR};
use crate::{Error, Result};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Mod-change backups kept per server. Like the backup module's two slots,
/// they stay bounded; older changes cannot be undone from history.
pub const MOD_BACKUPS_KEPT: usize = 2;
const TRACK_FILE: &str = "mods.json";
/// Copy of the tracking file stored next to a transaction's backup, so undo
/// restores what UGSM knew before the change.
const TRACK_SNAPSHOT: &str = "ugsm-mods-state.json";

/// Where things live; filled from `AppPaths` by the caller.
pub struct ModEnv<'a> {
    pub registry: &'a Registry,
    pub conn: &'a Connection,
    /// `AppPaths::backups_dir`; mod backups go to `<it>/<server-id>/mods`.
    pub backups_dir: &'a Path,
    /// Shared download cache for mod files.
    pub cache_dir: &'a Path,
    /// Test hook passed to the transaction.
    #[doc(hidden)]
    pub fail_after_ops: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModServer {
    pub id: String,
    pub name: String,
    pub game_id: String,
    pub mods_supported: bool,
    pub load_order_supported: bool,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledView {
    pub mods: Vec<InstalledMod>,
    pub issues: Vec<ModIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ApplyOutcome {
    Applied { backup_dir: String, ops_applied: usize },
    RolledBack { backup_dir: String, error_code: String },
    RollbackFailed { backup_dir: String, error_code: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CollectionApplyPlan {
    pub plan: ApplyPlan,
    pub target_issues: Vec<ModIssue>,
    pub kept_manual: Vec<ModKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
struct Tracked {
    mods: Vec<TrackedMod>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TrackedMod {
    key: ModKey,
    files: Vec<InstalledFile>,
}

fn mods_err(code: &'static str, message: impl Into<String>) -> Error {
    Error::Mods {
        code,
        message: message.into(),
    }
}

struct Server {
    id: String,
    name: String,
    game_id: String,
    root: PathBuf,
}

fn servers_rows(conn: &Connection) -> Result<Vec<Server>> {
    let mut stmt = conn.prepare("SELECT id, name, game_id, root_path FROM servers ORDER BY name, id")?;
    let rows = stmt.query_map([], |r| {
        Ok(Server {
            id: r.get(0)?,
            name: r.get(1)?,
            game_id: r.get(2)?,
            root: PathBuf::from(r.get::<_, String>(3)?),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn server(conn: &Connection, id: &str) -> Result<Server> {
    conn.query_row("SELECT id, name, game_id, root_path FROM servers WHERE id = ?1", [id], |r| {
        Ok(Server {
            id: r.get(0)?,
            name: r.get(1)?,
            game_id: r.get(2)?,
            root: PathBuf::from(r.get::<_, String>(3)?),
        })
    })
    .optional()?
    .ok_or_else(|| mods_err("mods_server_not_found", id))
}

/// A server with a mod-capable adapter, ready for operations.
struct Bound {
    server: Server,
    adapter: Arc<dyn GameAdapter>,
    ctx: ModContext,
}

impl Bound {
    fn platform(&self) -> &dyn ModPlatform {
        self.adapter.mods().expect("checked in bind()")
    }
    fn backup_root(&self, env: &ModEnv) -> PathBuf {
        env.backups_dir.join(&self.server.id).join("mods")
    }
}

fn bind(env: &ModEnv, server_id: &str) -> Result<Bound> {
    let server = server(env.conn, server_id)?;
    let adapter = env.registry.get(&server.game_id)?.clone();
    if adapter.mods().is_none() {
        return Err(Error::Unsupported("mods"));
    }
    let manifest = InstanceManifest::load(&server.root)?;
    let ctx = ModContext {
        instance_root: server.root.clone(),
        manifest,
        cache_dir: env.cache_dir.join("mods"),
    };
    Ok(Bound { server, adapter, ctx })
}

fn track_path(root: &Path) -> PathBuf {
    root.join(MANIFEST_DIR).join(TRACK_FILE)
}

fn load_tracked(root: &Path) -> Tracked {
    // A damaged tracking file only loses the "installed by UGSM" marks; mods
    // then show as found on disk, which is the safe direction.
    std::fs::read(track_path(root))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_tracked(path: &Path, t: &Tracked) -> Result<()> {
    let json = serde_json::to_vec_pretty(t).map_err(|e| Error::Json {
        path: path.to_path_buf(),
        source: e,
    })?;
    write_atomic(path, &json)
}

fn hash_files(root: &Path, m: &InstalledMod) -> Vec<InstalledFile> {
    m.files
        .iter()
        .filter_map(|f| {
            let p = root.join(&f.path);
            let size = std::fs::metadata(&p).ok()?.len();
            let sha256 = transaction::sha256_file(&p).ok()?;
            Some(InstalledFile {
                path: f.path.clone(),
                sha256,
                size,
            })
        })
        .collect()
}

/// Scan through the adapter and overlay what UGSM tracks.
fn scan(b: &Bound) -> Result<(Vec<InstalledMod>, Vec<ModIssue>)> {
    let mut mods = b.platform().installed(&b.ctx)?;
    let tracked = load_tracked(&b.server.root);
    let mut issues = Vec::new();
    for m in &mut mods {
        let Some(t) = tracked.mods.iter().find(|t| t.key == m.r#ref.key()) else {
            continue;
        };
        m.origin = Origin::Ugsm;
        let now = hash_files(&b.server.root, m);
        let changed = t.files.len() != now.len()
            || t.files
                .iter()
                .any(|f| !now.iter().any(|n| n.path == f.path && n.sha256 == f.sha256));
        if changed {
            issues.push(ModIssue::new(WarningLevel::Warning, "file_modified").with("mod", m.display_name.clone()));
        }
        m.files = t.files.clone();
    }
    Ok((mods, issues))
}

fn push_unique(into: &mut Vec<ModIssue>, more: Vec<ModIssue>) {
    for i in more {
        if !into.contains(&i) {
            into.push(i);
        }
    }
}

fn check_plan(b: &Bound, plan: &mut ApplyPlan) {
    let mut extra = resolve::check(&plan.result);
    if b.platform().supports_load_order() {
        let order: Vec<ModKey> = plan.result.iter().filter(|m| m.enabled).map(|m| m.r#ref.key()).collect();
        extra.extend(resolve::validate_order(&plan.result, &order));
        if let Err(cycle) = resolve::solve_load_order(&plan.result, &order) {
            extra.push(cycle);
        }
    }
    push_unique(&mut plan.issues, extra);
}

pub fn servers(env: &ModEnv) -> Result<Vec<ModServer>> {
    let mut out = Vec::new();
    for s in servers_rows(env.conn)? {
        let platform = env.registry.get(&s.game_id).ok().and_then(|a| a.mods().map(|_| a.clone()));
        let (sources, lo) = match platform.as_ref().and_then(|a| a.mods()) {
            Some(p) => (p.sources().into_iter().map(|s| s.0).collect(), p.supports_load_order()),
            None => (Vec::new(), false),
        };
        out.push(ModServer {
            mods_supported: platform.is_some(),
            load_order_supported: lo,
            sources,
            id: s.id,
            name: s.name,
            game_id: s.game_id,
        });
    }
    Ok(out)
}

pub fn installed(env: &ModEnv, server_id: &str) -> Result<InstalledView> {
    let b = bind(env, server_id)?;
    let (mods, mut issues) = scan(&b)?;
    push_unique(&mut issues, resolve::check(&mods));
    Ok(InstalledView { mods, issues })
}

/// Search the server's mod source; hits already on the server are marked.
pub fn search(env: &ModEnv, server_id: &str, query: &ModSearch) -> Result<ModSearchPage> {
    let b = bind(env, server_id)?;
    let mut page = b.platform().search(&b.ctx, query)?;
    let mods = b.platform().installed(&b.ctx)?;
    for h in &mut page.hits {
        h.installed = mods.iter().any(|m| m.r#ref.key() == h.r#ref.key());
    }
    Ok(page)
}

pub fn plan(env: &ModEnv, server_id: &str, changes: &[ModChange]) -> Result<ApplyPlan> {
    let b = bind(env, server_id)?;
    let (mods, _) = scan(&b)?;
    let mut p = b.platform().plan(&b.ctx, &mods, changes)?;
    check_plan(&b, &mut p);
    Ok(p)
}

pub fn plan_load_order(env: &ModEnv, server_id: &str, order: &[ModKey]) -> Result<ApplyPlan> {
    let b = bind(env, server_id)?;
    if !b.platform().supports_load_order() {
        return Err(Error::Unsupported("mods.load_order"));
    }
    let (mods, _) = scan(&b)?;
    let mut p = b.platform().plan_load_order(&b.ctx, &mods, order)?;
    check_plan(&b, &mut p);
    Ok(p)
}

/// Why a batch is applied; decides the extra history row.
enum Reason<'a> {
    Changes,
    LoadOrder,
    Collection(&'a ModCollection),
}

fn execute(env: &ModEnv, b: &Bound, before: &[InstalledMod], plan: ApplyPlan, reason: Reason) -> Result<ApplyOutcome> {
    if plan.is_blocked() {
        return Err(mods_err("mods_plan_blocked", "the plan has errors"));
    }
    if plan.ops.is_empty() {
        return Err(mods_err("mods_nothing_to_do", "no file changes"));
    }
    let tracked_before = load_tracked(&b.server.root);
    let opts = TxOptions {
        backup_root: b.backup_root(env),
        fail_after_ops: env.fail_after_ops,
    };
    let extra_row = |outcome: Outcome, backup: Option<&str>, code: Option<&str>| -> Option<NewHistoryEntry> {
        let (action, name) = match &reason {
            Reason::Changes => return None,
            Reason::LoadOrder => (HistoryAction::LoadOrder, None),
            Reason::Collection(c) => (HistoryAction::ApplyCollection, Some(c.name.clone())),
        };
        Some(NewHistoryEntry {
            action,
            source: None,
            project: None,
            display_name: name,
            from_version: None,
            to_version: None,
            outcome,
            backup_path: backup.map(str::to_owned),
            error_code: code.map(str::to_owned),
        })
    };
    match transaction::apply(&b.server.root, &plan.ops, &opts) {
        Ok(report) => {
            let backup = report.backup_dir.to_string_lossy().into_owned();
            // Remember what UGSM knew before, for undo.
            save_tracked(&report.backup_dir.join(TRACK_SNAPSHOT), &tracked_before)?;
            let after = b.platform().installed(&b.ctx)?;
            update_tracking(b, &tracked_before, before, &plan.result, &after)?;
            let mut rows: Vec<NewHistoryEntry> = extra_row(Outcome::Applied, Some(&backup), None).into_iter().collect();
            rows.extend(history::entries_for_changes(
                before,
                &after,
                Outcome::Applied,
                Some(&backup),
                None,
            ));
            history::record_batch(env.conn, &b.server.id, &rows)?;
            if let Err(e) = transaction::prune_backups(&opts.backup_root, MOD_BACKUPS_KEPT) {
                tracing::warn!(topic = "mods", msg_key = "mods.prune_failed", error = %e, "could not prune mod backups");
            }
            Ok(ApplyOutcome::Applied {
                backup_dir: backup,
                ops_applied: report.ops_applied,
            })
        }
        Err(ApplyError::Preflight(e)) => Err(e),
        Err(failure) => {
            let code = failure.code();
            let (backup_dir, outcome) = match &failure {
                ApplyError::RolledBack { backup_dir, .. } => (backup_dir.clone(), Outcome::RolledBack),
                ApplyError::RollbackFailed { backup_dir, .. } => (backup_dir.clone(), Outcome::Failed),
                ApplyError::Preflight(_) => unreachable!(),
            };
            let backup = backup_dir.to_string_lossy().into_owned();
            tracing::error!(topic = "mods", msg_key = "mods.apply_failed", server = %b.server.id, error = %failure, "mod change failed");
            let mut rows: Vec<NewHistoryEntry> = extra_row(outcome, Some(&backup), Some(code)).into_iter().collect();
            rows.extend(history::entries_for_changes(
                before,
                &plan.result,
                outcome,
                Some(&backup),
                Some(code),
            ));
            history::record_batch(env.conn, &b.server.id, &rows)?;
            Ok(match outcome {
                Outcome::RolledBack => ApplyOutcome::RolledBack {
                    backup_dir: backup,
                    error_code: code.into(),
                },
                _ => ApplyOutcome::RollbackFailed {
                    backup_dir: backup,
                    error_code: code.into(),
                },
            })
        }
    }
}

/// Track mods that were tracked before, plus those this batch added or
/// changed the version of (compared with the state before; adapters may key a
/// mod differently in an install request than once installed), if still
/// present. Hashes are taken from disk now.
fn update_tracking(
    b: &Bound,
    before_tracked: &Tracked,
    before: &[InstalledMod],
    planned: &[InstalledMod],
    after: &[InstalledMod],
) -> Result<()> {
    let mut keys: BTreeSet<ModKey> = before_tracked.mods.iter().map(|t| t.key.clone()).collect();
    for m in planned {
        let key = m.r#ref.key();
        let changed = match before.iter().find(|o| o.r#ref.key() == key) {
            None => true,
            Some(o) => o.r#ref.version != m.r#ref.version,
        };
        if changed {
            keys.insert(key);
        }
    }
    let mods = after
        .iter()
        .filter(|m| keys.contains(&m.r#ref.key()))
        .map(|m| TrackedMod {
            key: m.r#ref.key(),
            files: hash_files(&b.server.root, m),
        })
        .collect();
    save_tracked(&track_path(&b.server.root), &Tracked { mods })
}

pub fn apply(env: &ModEnv, server_id: &str, changes: &[ModChange]) -> Result<ApplyOutcome> {
    let b = bind(env, server_id)?;
    let (before, _) = scan(&b)?;
    let mut p = b.platform().plan(&b.ctx, &before, changes)?;
    check_plan(&b, &mut p);
    execute(env, &b, &before, p, Reason::Changes)
}

pub fn set_load_order(env: &ModEnv, server_id: &str, order: &[ModKey]) -> Result<ApplyOutcome> {
    let p = plan_load_order(env, server_id, order)?;
    let b = bind(env, server_id)?;
    let (before, _) = scan(&b)?;
    execute(env, &b, &before, p, Reason::LoadOrder)
}

pub fn updates(env: &ModEnv, server_id: &str, allow_unstable: bool) -> Result<Vec<version::UpdateInfo>> {
    let b = bind(env, server_id)?;
    let (mods, _) = scan(&b)?;
    let target = b.ctx.target();
    let mut out = Vec::new();
    for m in &mods {
        let versions = b.platform().versions(&b.ctx, &m.r#ref.key())?;
        if let Some(u) = version::update_for(m, &versions, &target, allow_unstable) {
            out.push(u);
        }
    }
    Ok(out)
}

/// History, with `backup_path` cleared where the backup no longer exists
/// (pruned), so the UI only offers undo that can really happen.
pub fn history(env: &ModEnv, server_id: &str, limit: u32) -> Result<Vec<history::HistoryEntry>> {
    let mut rows = history::list(env.conn, Some(server_id), limit)?;
    for r in &mut rows {
        if r.outcome != Outcome::Applied || r.backup_path.as_deref().is_some_and(|p| !Path::new(p).is_dir()) {
            r.backup_path = None;
        }
    }
    Ok(rows)
}

/// Undo a committed change by restoring its pre-change backup.
pub fn undo(env: &ModEnv, server_id: &str, backup_dir: &Path) -> Result<()> {
    let b = bind(env, server_id)?;
    let root = b.backup_root(env);
    let inside = match (backup_dir.canonicalize(), root.canonicalize()) {
        (Ok(d), Ok(r)) => d.starts_with(&r) && d != r,
        _ => false,
    };
    if !inside {
        return Err(mods_err("mods_backup_gone", backup_dir.to_string_lossy()));
    }
    let (before, _) = scan(&b)?;
    transaction::restore_backup(&b.server.root, backup_dir)?;
    let snapshot = backup_dir.join(TRACK_SNAPSHOT);
    if snapshot.is_file() {
        let t: Tracked = std::fs::read(&snapshot)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        save_tracked(&track_path(&b.server.root), &t)?;
    }
    let after = b.platform().installed(&b.ctx)?;
    let rows = history::entries_for_changes(&before, &after, Outcome::Applied, None, None);
    history::record_batch(env.conn, &b.server.id, &rows)?;
    Ok(())
}

/// Roll back transactions interrupted by a crash, for every server. Call at start.
pub fn recover_all(env: &ModEnv) -> Vec<(String, Result<Vec<PathBuf>>)> {
    let Ok(rows) = servers_rows(env.conn) else {
        return Vec::new();
    };
    rows.into_iter()
        .filter_map(|s| {
            let backup_root = env.backups_dir.join(&s.id).join("mods");
            backup_root
                .is_dir()
                .then(|| (s.id.clone(), transaction::recover_interrupted(&s.root, &backup_root)))
        })
        .collect()
}

// ---- collections ----

fn load_collection(env: &ModEnv, id: &str) -> Result<ModCollection> {
    history::load_collection(env.conn, id)?.ok_or_else(|| mods_err("collection_not_found", id))
}

pub fn collection_get(env: &ModEnv, id: &str) -> Result<ModCollection> {
    load_collection(env, id)
}

pub fn collection_from_server(env: &ModEnv, server_id: &str, name: &str) -> Result<ModCollection> {
    if name.trim().is_empty() {
        return Err(mods_err("collection_invalid", "empty name"));
    }
    let b = bind(env, server_id)?;
    let (mods, _) = scan(&b)?;
    let c = ModCollection::from_installed(name.trim(), &b.ctx.target(), &mods, b.platform().supports_load_order());
    history::save_collection(env.conn, &c)?;
    Ok(c)
}

pub fn collection_clone(env: &ModEnv, id: &str, name: &str) -> Result<ModCollection> {
    if name.trim().is_empty() {
        return Err(mods_err("collection_invalid", "empty name"));
    }
    let c = load_collection(env, id)?.clone_as(name.trim());
    history::save_collection(env.conn, &c)?;
    Ok(c)
}

pub fn collection_rename(env: &ModEnv, id: &str, name: &str) -> Result<ModCollection> {
    let mut c = load_collection(env, id)?;
    c.rename(name.trim())?;
    history::save_collection(env.conn, &c)?;
    Ok(c)
}

pub fn collection_import(env: &ModEnv, bytes: &[u8]) -> Result<ModCollection> {
    let c = ModCollection::import_json(bytes)?;
    history::save_collection(env.conn, &c)?;
    Ok(c)
}

pub fn collection_export(env: &ModEnv, id: &str, path: &Path) -> Result<()> {
    load_collection(env, id)?.export_to(path)
}

fn collection_plan_inner(
    env: &ModEnv,
    id: &str,
    server_id: &str,
) -> Result<(Bound, Vec<InstalledMod>, ModCollection, CollectionApplyPlan)> {
    let c = load_collection(env, id)?;
    let b = bind(env, server_id)?;
    let (mods, _) = scan(&b)?;
    let target_issues = c.check_target(&b.ctx.target());
    let CollectionDiff { changes, kept_manual } = c.diff_against(&mods);
    let mut plan = b.platform().plan(&b.ctx, &mods, &changes)?;
    if let Some(order) = &c.load_order
        && b.platform().supports_load_order()
        && !plan.ops.is_empty()
    {
        // Apply the collection's order on top of the planned result.
        let lo = b.platform().plan_load_order(&b.ctx, &plan.result, order)?;
        plan.result = lo.result;
        plan.ops.retain(|op| !lo.ops.iter().any(|o| same_target(o, op)));
        plan.ops.extend(lo.ops);
    }
    check_plan(&b, &mut plan);
    Ok((
        b,
        mods,
        c,
        CollectionApplyPlan {
            plan,
            target_issues,
            kept_manual,
        },
    ))
}

fn same_target(a: &FileOp, b: &FileOp) -> bool {
    matches!((a, b), (FileOp::WriteText { path: x, .. }, FileOp::WriteText { path: y, .. }) if x == y)
}

pub fn collection_plan_apply(env: &ModEnv, id: &str, server_id: &str) -> Result<CollectionApplyPlan> {
    Ok(collection_plan_inner(env, id, server_id)?.3)
}

pub fn collection_apply(env: &ModEnv, id: &str, server_id: &str) -> Result<ApplyOutcome> {
    let (b, before, c, mut p) = collection_plan_inner(env, id, server_id)?;
    // Target errors (wrong game, wrong loader) block applying too.
    push_unique(&mut p.plan.issues, p.target_issues);
    execute(env, &b, &before, p.plan, Reason::Collection(&c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::test_game::TestGame;
    use crate::storage::Database;
    use serde_json::json;

    struct Fx {
        _dir: tempfile::TempDir,
        db: Database,
        reg: Registry,
        root: PathBuf,
        catalog: PathBuf,
        backups: PathBuf,
        cache: PathBuf,
    }

    impl Fx {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("srv");
            std::fs::create_dir_all(root.join(".ugsm")).unwrap();
            std::fs::write(
                root.join(".ugsm/instance.json"),
                json!({"schema_version":1,"id":"s1","game_id":"test-game","name":"S","created_at":"now"}).to_string(),
            )
            .unwrap();
            let db = Database::open_in_memory().unwrap();
            db.conn()
                .execute(
                    "INSERT INTO servers(id, game_id, name, root_path, created_at) VALUES ('s1','test-game','S',?1,'now')",
                    [root.to_string_lossy()],
                )
                .unwrap();
            let mut reg = Registry::new();
            reg.register(Arc::new(TestGame::new()));
            Self {
                catalog: dir.path().join("catalog"),
                backups: dir.path().join("backups"),
                cache: dir.path().join("cache"),
                root,
                db,
                reg,
                _dir: dir,
            }
        }
        fn env(&self) -> ModEnv<'_> {
            ModEnv {
                registry: &self.reg,
                conn: self.db.conn(),
                backups_dir: &self.backups,
                cache_dir: &self.cache,
                fail_after_ops: None,
            }
        }
        fn catalog_mod(&self, id: &str, extra: serde_json::Value) -> ModRef {
            let mut v = json!({"id": id, "name": format!("Mod {id}"), "version": "1.0.0"});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            std::fs::create_dir_all(&self.catalog).unwrap();
            let p = self.catalog.join(format!("{id}.mod.json"));
            std::fs::write(&p, v.to_string()).unwrap();
            ModRef {
                source: ModSourceId::new("local"),
                project: p.to_string_lossy().into_owned(),
                version: None,
            }
        }
        fn key(id: &str) -> ModKey {
            ModKey {
                source: ModSourceId::new("local"),
                project: id.into(),
            }
        }
    }

    #[test]
    fn install_records_history_and_tracks_origin() {
        let fx = Fx::new();
        let r = fx.catalog_mod("a", json!({"client": "required", "server": "required"}));
        let out = apply(&fx.env(), "s1", &[ModChange::Install { r#ref: r }]).unwrap();
        assert!(matches!(out, ApplyOutcome::Applied { .. }));
        let v = installed(&fx.env(), "s1").unwrap();
        assert_eq!(v.mods.len(), 1);
        assert_eq!(v.mods[0].origin, Origin::Ugsm);
        assert_eq!(v.mods[0].side, Side::Both);
        let h = history(&fx.env(), "s1", 10).unwrap();
        assert_eq!(h[0].action, HistoryAction::Install);
        assert!(h[0].backup_path.is_some());
    }

    #[test]
    fn missing_dependency_blocks_apply() {
        let fx = Fx::new();
        let r = fx.catalog_mod("a", json!({"requires": ["lib"]}));
        let changes = [ModChange::Install { r#ref: r }];
        let p = plan(&fx.env(), "s1", &changes).unwrap();
        assert!(p.issues.iter().any(|i| i.code == "missing_dependency"));
        let e = apply(&fx.env(), "s1", &changes).unwrap_err();
        assert_eq!(e.code(), "mods_plan_blocked");
        assert!(!fx.root.join("mods").exists(), "server untouched");
    }

    #[test]
    fn failure_rolls_back_and_is_recorded() {
        let fx = Fx::new();
        let a = fx.catalog_mod("a", json!({}));
        let b = fx.catalog_mod("b", json!({}));
        let mut env = fx.env();
        env.fail_after_ops = Some(1);
        let out = apply(
            &env,
            "s1",
            &[ModChange::Install { r#ref: a }, ModChange::Install { r#ref: b }],
        )
        .unwrap();
        assert!(matches!(out, ApplyOutcome::RolledBack { .. }), "{out:?}");
        assert!(installed(&fx.env(), "s1").unwrap().mods.is_empty());
        let h = history(&fx.env(), "s1", 10).unwrap();
        assert!(h.iter().all(|e| e.outcome == Outcome::RolledBack));
        assert!(h.iter().all(|e| e.backup_path.is_none()), "no undo offered for rolled back");
    }

    #[test]
    fn undo_restores_files_and_origin() {
        let fx = Fx::new();
        let a = fx.catalog_mod("a", json!({}));
        apply(&fx.env(), "s1", &[ModChange::Install { r#ref: a }]).unwrap();
        let out = apply(&fx.env(), "s1", &[ModChange::Remove { key: Fx::key("a") }]).unwrap();
        let ApplyOutcome::Applied { backup_dir, .. } = out else {
            panic!()
        };
        assert!(installed(&fx.env(), "s1").unwrap().mods.is_empty());
        undo(&fx.env(), "s1", Path::new(&backup_dir)).unwrap();
        let v = installed(&fx.env(), "s1").unwrap();
        assert_eq!(v.mods.len(), 1);
        assert_eq!(v.mods[0].origin, Origin::Ugsm);
        // Undo of something outside this server's backups is refused.
        assert_eq!(undo(&fx.env(), "s1", &fx.catalog).unwrap_err().code(), "mods_backup_gone");
    }

    #[test]
    fn manual_edit_is_detected() {
        let fx = Fx::new();
        let a = fx.catalog_mod("a", json!({}));
        apply(&fx.env(), "s1", &[ModChange::Install { r#ref: a }]).unwrap();
        let p = fx.root.join("mods/a.mod.json");
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        v["version"] = json!("1.0.1");
        std::fs::write(&p, v.to_string()).unwrap();
        let issues = installed(&fx.env(), "s1").unwrap().issues;
        assert!(issues.iter().any(|i| i.code == "file_modified"));
    }

    #[test]
    fn load_order_and_collections_roundtrip() {
        let fx = Fx::new();
        let a = fx.catalog_mod("a", json!({}));
        let b = fx.catalog_mod("b", json!({"load_after": ["a"]}));
        apply(
            &fx.env(),
            "s1",
            &[ModChange::Install { r#ref: a }, ModChange::Install { r#ref: b }],
        )
        .unwrap();
        // b must load after a: the reverse order is flagged.
        let p = plan_load_order(&fx.env(), "s1", &[Fx::key("b"), Fx::key("a")]).unwrap();
        assert!(p.issues.iter().any(|i| i.code == "load_order_violation"));

        let c = collection_from_server(&fx.env(), "s1", "Мой набор").unwrap();
        assert_eq!(c.mods.len(), 2);
        // Disable `b`, then apply the collection: `b` is enabled again.
        apply(
            &fx.env(),
            "s1",
            &[ModChange::SetEnabled {
                key: Fx::key("b"),
                enabled: false,
            }],
        )
        .unwrap();
        let cp = collection_plan_apply(&fx.env(), &c.id, "s1").unwrap();
        assert!(cp.target_issues.is_empty());
        assert!(cp.plan.ops.iter().any(|o| matches!(o, FileOp::Rename { .. })));
        let out = collection_apply(&fx.env(), &c.id, "s1").unwrap();
        assert!(matches!(out, ApplyOutcome::Applied { .. }));
        assert!(installed(&fx.env(), "s1").unwrap().mods.iter().all(|m| m.enabled));
        // A removed local mod cannot be fetched again: the file is gone, so the
        // plan fails honestly instead of pretending.
        apply(&fx.env(), "s1", &[ModChange::Remove { key: Fx::key("b") }]).unwrap();
        assert_eq!(
            collection_plan_apply(&fx.env(), &c.id, "s1").unwrap_err().code(),
            "mods_source_missing"
        );
        let h = history(&fx.env(), "s1", 50).unwrap();
        assert!(
            h.iter()
                .any(|e| e.action == HistoryAction::ApplyCollection && e.display_name.as_deref() == Some("Мой набор"))
        );
        // Clone, rename, export, import.
        let cl = collection_clone(&fx.env(), &c.id, "Копия").unwrap();
        assert_ne!(cl.id, c.id);
        let rn = collection_rename(&fx.env(), &cl.id, "Новое имя").unwrap();
        assert_eq!(rn.name, "Новое имя");
        let path = fx.catalog.join("export.json");
        collection_export(&fx.env(), &c.id, &path).unwrap();
        let im = collection_import(&fx.env(), &std::fs::read(&path).unwrap()).unwrap();
        assert_ne!(im.id, c.id);
        assert_eq!(history::list_collections(fx.db.conn()).unwrap().len(), 3);
    }

    #[test]
    fn collection_for_another_game_is_blocked() {
        let fx = Fx::new();
        let c = ModCollection::new("x", "minecraft-java", Default::default());
        history::save_collection(fx.db.conn(), &c).unwrap();
        let p = collection_plan_apply(&fx.env(), &c.id, "s1").unwrap();
        assert!(p.target_issues.iter().any(|i| i.code == "collection_wrong_game"));
        // Nothing to change, and the wrong game blocks it anyway.
        assert!(collection_apply(&fx.env(), &c.id, "s1").is_err());
    }

    #[test]
    fn servers_list_reports_capabilities() {
        let fx = Fx::new();
        let s = servers(&fx.env()).unwrap();
        assert_eq!(s.len(), 1);
        assert!(s[0].mods_supported && s[0].load_order_supported);
        assert_eq!(s[0].sources, vec!["local".to_string()]);
    }
}
