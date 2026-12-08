use super::store::{INCOMING, INTERMEDIATE, PRIMARY, VERIFIED};
use super::util::{format_rfc3339, parse_rfc3339};
use super::*;
use crate::Error;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use tempfile::TempDir;

fn instance() -> InstanceManifest {
    serde_json::from_value(serde_json::json!({
        "schema_version": 1, "id": "srv1", "game_id": "test-game", "name": "My Server",
        "created_at": "2026-01-01T00:00:00Z", "version": {"game": "1.2.3", "loader": null}
    }))
    .unwrap()
}

fn target() -> BackupTargetSpec {
    BackupTargetSpec {
        id: "server".into(),
        title_key: "backups.target.server".into(),
        include: vec![".".into()],
        exclude: vec!["logs".into()],
        default_interval_minutes: Some(60),
        before_changes: true,
    }
}

/// Pseudo-random bytes (incompressible), deterministic.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

struct Fx {
    _tmp: TempDir,
    root: PathBuf,
    store: PathBuf,
    inst: InstanceManifest,
    target: BackupTargetSpec,
}

impl Fx {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("server");
        let store = store_dir(&tmp.path().join("backups"), "srv1", "server");
        let fx = Self {
            root,
            store,
            inst: instance(),
            target: target(),
            _tmp: tmp,
        };
        fx.write("server.properties", b"port=27000\n");
        fx.write("world/level.dat", &noise(70_000, 1));
        fx.write("world/region/r.0.0.mca", b"region data");
        fx.write("logs/latest.log", b"log line\n");
        fx.write(".ugsm/instance.json", b"{}");
        fx
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.root.join(rel)).unwrap()
    }

    fn ctx(&self) -> BackupContext<'_> {
        BackupContext {
            server_id: "srv1",
            root: &self.root,
            instance: &self.inst,
            target: &self.target,
            store_dir: self.store.clone(),
            running: false,
            live: None,
            save_control: None,
        }
    }

    fn store_names(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.store)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }
}

fn code(e: Error) -> &'static str {
    e.code()
}

/// Make mtimes differ from earlier writes even on coarse filesystems.
fn bump_mtime(path: &Path, secs_ahead: u64) {
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() + Duration::from_secs(secs_ahead))
        .unwrap();
}

fn flip_byte(path: &Path, at_fraction: (u64, u64)) {
    let mut bytes = std::fs::read(path).unwrap();
    let i = (bytes.len() as u64 * at_fraction.0 / at_fraction.1) as usize;
    bytes[i] ^= 0xff;
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn roundtrip_create_verify_restore() {
    let fx = Fx::new();
    let info = create(&fx.ctx(), Reason::Manual).unwrap();
    assert_eq!(info.slot, Slot::Primary);
    assert_eq!(info.strategy, Strategy::Offline);
    assert!(info.consistent);
    assert_eq!(info.file_count, 3);
    assert!(info.verified_at.is_some());
    assert_eq!(info.game_version.as_deref(), Some("1.2.3"));

    let report = verify(&fx.store, Slot::Primary).unwrap();
    assert!(report.ok, "{:?}", report.problems);
    assert_eq!(report.checked_files, 3);

    let original_level = fx.read("world/level.dat");
    fx.write("world/level.dat", b"broken");
    fx.write("world/new-file.txt", b"created after the backup");
    std::fs::remove_file(fx.root.join("server.properties")).unwrap();
    fx.write("logs/latest.log", b"newer log\n");

    let r = restore(&fx.ctx(), Slot::Primary).unwrap();
    assert_eq!(r.restored_files, 3);
    assert!(r.undo_available);
    assert_eq!(fx.read("world/level.dat"), original_level);
    assert_eq!(fx.read("server.properties"), b"port=27000\n");
    assert!(!fx.root.join("world/new-file.txt").exists());
    // Excluded and internal files are left alone.
    assert_eq!(fx.read("logs/latest.log"), b"newer log\n");
    assert_eq!(fx.read(".ugsm/instance.json"), b"{}");

    let st = status(&fx.store, &fx.target, &fx.root).unwrap();
    assert_eq!(st.restore_undo.as_ref().map(|u| u.slot), Some(Slot::Primary));
    finalize_restore(&fx.root, "server").unwrap();
    assert!(status(&fx.store, &fx.target, &fx.root).unwrap().restore_undo.is_none());
    assert_eq!(code(undo_restore(&fx.root, "server").unwrap_err()), "restore_no_undo");
}

#[test]
fn archive_is_deflate_zip_with_manifest() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Scheduled).unwrap();
    let mut zip = archive::open(&fx.store.join(PRIMARY)).unwrap();
    let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
    assert!(names.contains(&MANIFEST_ENTRY.to_string()));
    assert!(names.contains(&"world/region/r.0.0.mca".to_string()), "{names:?}");
    for i in 0..zip.len() {
        assert_eq!(zip.by_index(i).unwrap().compression(), zip::CompressionMethod::Deflated);
    }
    let m = archive::read_manifest(&fx.store.join(PRIMARY)).unwrap();
    assert_eq!(m.format_version, 1);
    assert_eq!(m.server_id, "srv1");
    assert_eq!(m.server_name, "My Server");
    assert_eq!(m.game_id, "test-game");
    assert_eq!(m.reason, Reason::Scheduled);
    assert!(parse_rfc3339(&m.created_at).is_some());
    let entry = m.files.iter().find(|f| f.path == "server.properties").unwrap();
    assert_eq!(entry.size, 11);
    assert_eq!(entry.sha256.len(), 64);
}

#[test]
fn excludes_and_ugsm_dir_are_skipped() {
    let fx = Fx::new();
    fx.write("logs/deep/x.log", b"x");
    fx.write("logsuffix/kept.txt", b"kept");
    create(&fx.ctx(), Reason::Manual).unwrap();
    let m = archive::read_manifest(&fx.store.join(PRIMARY)).unwrap();
    let paths: Vec<&str> = m.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "logsuffix/kept.txt",
            "server.properties",
            "world/level.dat",
            "world/region/r.0.0.mca"
        ]
    );
}

#[test]
fn rotation_keeps_exactly_two() {
    let fx = Fx::new();
    let mut created = Vec::new();
    for i in 0..3 {
        fx.write("server.properties", format!("port={}\n", 27000 + i).as_bytes());
        created.push(create(&fx.ctx(), Reason::Manual).unwrap().created_at);
    }
    let names = fx.store_names();
    let zips: Vec<&String> = names.iter().filter(|n| n.ends_with(".zip") || n.ends_with(".tmp")).collect();
    assert_eq!(zips, [INTERMEDIATE, PRIMARY]);
    let st = status(&fx.store, &fx.target, &fx.root).unwrap();
    assert_eq!(st.primary.as_ref().unwrap().created_at, created[2]);
    assert_eq!(st.intermediate.as_ref().unwrap().created_at, created[1]);
    // verified_at survives rotation.
    assert!(st.primary.unwrap().verified_at.is_some());
    assert!(st.intermediate.unwrap().verified_at.is_some());
    // The index only keeps live archives.
    let index: BTreeMap<String, String> =
        serde_json::from_slice(&std::fs::read(fx.store.join(store::VERIFIED_INDEX)).unwrap()).unwrap();
    assert_eq!(index.len(), 2);
}

#[test]
fn corrupted_archive_is_detected() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    // level.dat is incompressible and the largest entry, so the middle of the
    // archive is its compressed data.
    flip_byte(&fx.store.join(PRIMARY), (1, 3));
    let report = verify(&fx.store, Slot::Primary).unwrap();
    assert!(!report.ok);
    assert!(
        report.problems.iter().any(|p| p.contains("world/level.dat")),
        "{:?}",
        report.problems
    );
    assert_eq!(code(verify(&fx.store, Slot::Intermediate).unwrap_err()), "backup_slot_empty");
}

#[test]
fn verify_failure_during_create_leaves_slots_untouched() {
    let fx = Fx::new();
    let first = create(&fx.ctx(), Reason::Manual).unwrap();
    let corrupt = |p: &Path| flip_byte(p, (1, 3));
    let env = BackupEnv {
        before_verify: Some(&corrupt),
        ..BackupEnv::default()
    };
    let err = create_with(&fx.ctx(), Reason::Manual, &env).unwrap_err();
    assert_eq!(err.code(), "backup_verify_failed");
    assert!(!fx.store.join(INCOMING).exists());
    let st = status(&fx.store, &fx.target, &fx.root).unwrap();
    assert_eq!(st.primary.unwrap().created_at, first.created_at);
    assert!(st.intermediate.is_none());
}

#[test]
fn recovers_leftover_incoming_and_verified() {
    let fx = Fx::new();
    let a = create(&fx.ctx(), Reason::Manual).unwrap();
    fx.write("server.properties", b"port=1\n");
    let b = create(&fx.ctx(), Reason::Manual).unwrap();

    // Crash right after `.verified.zip` was written: primary=b, intermediate=a, verified=c.
    std::fs::copy(fx.store.join(PRIMARY), fx.store.join(VERIFIED)).unwrap();
    std::fs::rename(fx.store.join(INTERMEDIATE), fx.store.join("old-a.zip")).unwrap();
    std::fs::copy(fx.store.join("old-a.zip"), fx.store.join(PRIMARY)).unwrap();
    // Now primary=a, verified=b; plus a half-written incoming file.
    std::fs::write(fx.store.join(INCOMING), b"half written").unwrap();
    recover_interrupted(&fx.store).unwrap();
    assert!(!fx.store.join(INCOMING).exists());
    assert!(!fx.store.join(VERIFIED).exists());
    let st = status(&fx.store, &fx.target, &fx.root).unwrap();
    assert_eq!(st.primary.unwrap().created_at, b.created_at);
    assert_eq!(st.intermediate.unwrap().created_at, a.created_at);

    // Crash between "primary → intermediate" and "verified → primary".
    std::fs::rename(fx.store.join(PRIMARY), fx.store.join(VERIFIED)).unwrap();
    recover_interrupted(&fx.store).unwrap();
    let st = status(&fx.store, &fx.target, &fx.root).unwrap();
    assert_eq!(st.primary.unwrap().created_at, b.created_at);
    assert_eq!(st.intermediate.unwrap().created_at, a.created_at);

    // Missing store is fine.
    recover_interrupted(&fx.store.join("nope")).unwrap();
}

#[test]
fn concurrent_backup_is_refused() {
    let fx = Fx::new();
    let _held = store::lock_store(&fx.store).unwrap();
    assert_eq!(code(create(&fx.ctx(), Reason::Manual).unwrap_err()), "backup_in_progress");
    // Recovery quietly skips a busy store instead of deleting its files.
    std::fs::write(fx.store.join(INCOMING), b"being written").unwrap();
    recover_interrupted(&fx.store).unwrap();
    assert!(fx.store.join(INCOMING).exists());
}

#[test]
fn no_space_and_missing_source() {
    let fx = Fx::new();
    let tiny = |_: &Path| Ok(1000);
    let env = BackupEnv {
        available_space: &tiny,
        ..BackupEnv::default()
    };
    assert_eq!(
        code(create_with(&fx.ctx(), Reason::Manual, &env).unwrap_err()),
        "backup_no_space"
    );
    assert!(!fx.store.join(PRIMARY).exists());

    let mut fx2 = Fx::new();
    fx2.target.include = vec!["does-not-exist".into()];
    assert_eq!(code(create(&fx2.ctx(), Reason::Manual).unwrap_err()), "backup_source_missing");
    std::fs::remove_dir_all(&fx2.root).unwrap();
    fx2.target = target();
    assert_eq!(code(create(&fx2.ctx(), Reason::Manual).unwrap_err()), "backup_source_missing");
}

#[test]
fn ensure_before_change_skips_when_current() {
    let fx = Fx::new();
    let first = ensure_before_change(&fx.ctx(), "mods").unwrap();
    let BeforeChange::Created(info) = first else {
        panic!("expected a new backup")
    };
    assert_eq!(info.reason, Reason::BeforeChange { change: "mods".into() });

    assert_eq!(ensure_before_change(&fx.ctx(), "mods").unwrap(), BeforeChange::AlreadyCurrent);
    // Excluded files do not matter.
    fx.write("logs/latest.log", b"more logging");
    assert_eq!(
        ensure_before_change(&fx.ctx(), "config").unwrap(),
        BeforeChange::AlreadyCurrent
    );

    fx.write("server.properties", b"port=27001\n");
    bump_mtime(&fx.root.join("server.properties"), 5);
    assert!(matches!(
        ensure_before_change(&fx.ctx(), "update").unwrap(),
        BeforeChange::Created(_)
    ));
    let st = status(&fx.store, &fx.target, &fx.root).unwrap();
    assert!(st.intermediate.is_some());
}

#[test]
fn ensure_before_change_is_current_after_restore() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    fx.write("server.properties", b"changed");
    bump_mtime(&fx.root.join("server.properties"), 5);
    restore(&fx.ctx(), Slot::Primary).unwrap();
    // Restored files carry their original mtimes.
    assert_eq!(
        ensure_before_change(&fx.ctx(), "restore").unwrap(),
        BeforeChange::AlreadyCurrent
    );
}

#[test]
fn undo_restore_returns_original_files() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    fx.write("world/level.dat", b"current world");
    fx.write("world/extra.dat", b"only in current");
    std::fs::remove_file(fx.root.join("world/region/r.0.0.mca")).unwrap();

    restore(&fx.ctx(), Slot::Primary).unwrap();
    assert!(fx.root.join("world/region/r.0.0.mca").exists());
    assert!(!fx.root.join("world/extra.dat").exists());

    undo_restore(&fx.root, "server").unwrap();
    assert_eq!(fx.read("world/level.dat"), b"current world");
    assert_eq!(fx.read("world/extra.dat"), b"only in current");
    assert!(!fx.root.join("world/region/r.0.0.mca").exists());
    assert_eq!(fx.read("server.properties"), b"port=27000\n");
    assert!(!fx.root.join(".ugsm/restore-undo/server").exists());
}

#[test]
fn restore_rolls_back_on_failure() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    fx.write("world/level.dat", b"current world");
    fx.write("world/extra.dat", b"only in current");

    let count = AtomicU32::new(0);
    let fail_second = |_: &str| {
        if count.fetch_add(1, Ordering::SeqCst) == 1 {
            Err(Error::op("test", "disk exploded"))
        } else {
            Ok(())
        }
    };
    let env = BackupEnv {
        after_extract: Some(&fail_second),
        ..BackupEnv::default()
    };
    let err = restore_with(&fx.ctx(), Slot::Primary, &env).unwrap_err();
    assert_eq!(err.code(), "restore_failed_rolled_back");
    assert_eq!(fx.read("world/level.dat"), b"current world");
    assert_eq!(fx.read("world/extra.dat"), b"only in current");
    assert_eq!(fx.read("server.properties"), b"port=27000\n");
    assert!(fx.root.join("world/region/r.0.0.mca").exists());
    assert!(!fx.root.join(".ugsm/restore-undo/server").exists());
    assert!(status(&fx.store, &fx.target, &fx.root).unwrap().restore_undo.is_none());
}

#[test]
fn restore_of_corrupt_slot_changes_nothing() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    fx.write("world/level.dat", b"current world");
    flip_byte(&fx.store.join(PRIMARY), (1, 3));
    let err = restore(&fx.ctx(), Slot::Primary).unwrap_err();
    assert_eq!(err.code(), "restore_failed_rolled_back");
    assert_eq!(fx.read("world/level.dat"), b"current world");
    assert!(!fx.root.join(".ugsm/restore-undo/server").exists());
    assert_eq!(code(restore(&fx.ctx(), Slot::Intermediate).unwrap_err()), "backup_slot_empty");
}

#[test]
fn restore_refuses_running_server() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    let mut ctx = fx.ctx();
    ctx.running = true;
    assert_eq!(code(restore(&ctx, Slot::Primary).unwrap_err()), "restore_server_running");
}

#[test]
fn second_restore_replaces_older_undo() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    fx.write("server.properties", b"v2");
    restore(&fx.ctx(), Slot::Primary).unwrap();
    fx.write("server.properties", b"v3");
    restore(&fx.ctx(), Slot::Primary).unwrap();
    undo_restore(&fx.root, "server").unwrap();
    assert_eq!(fx.read("server.properties"), b"v3");
}

#[test]
fn stale_restore_undo_is_cleaned() {
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    restore(&fx.ctx(), Slot::Primary).unwrap();
    assert_eq!(cleanup_stale_restore_undo(&fx.root, Duration::from_secs(3600)).unwrap(), 0);
    assert!(status(&fx.store, &fx.target, &fx.root).unwrap().restore_undo.is_some());
    assert_eq!(cleanup_stale_restore_undo(&fx.root, Duration::ZERO).unwrap(), 1);
    assert!(status(&fx.store, &fx.target, &fx.root).unwrap().restore_undo.is_none());
    assert_eq!(
        cleanup_stale_restore_undo(&fx.root.join("missing"), Duration::ZERO).unwrap(),
        0
    );
}

#[cfg(unix)]
#[test]
fn readonly_files_survive_undo_area() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::new();
    create(&fx.ctx(), Reason::Manual).unwrap();
    let p = fx.root.join("server.properties");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o444)).unwrap();
    restore(&fx.ctx(), Slot::Primary).unwrap();
    finalize_restore(&fx.root, "server").unwrap();
    assert!(!fx.root.join(".ugsm/restore-undo/server").exists());
    // Permissions come from the archive (made while the file was writable).
    assert_ne!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o200, 0);
}

// ---------------------------------------------------------------------------
// Live strategies
// ---------------------------------------------------------------------------

struct FakeLive {
    log: Mutex<Vec<String>>,
    confirms: bool,
    fail_on: Option<&'static str>,
}

impl FakeLive {
    fn new(confirms: bool) -> Self {
        Self {
            log: Mutex::new(Vec::new()),
            confirms,
            fail_on: None,
        }
    }
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl LiveServer for FakeLive {
    fn send_command(&self, command: &str) -> crate::Result<()> {
        self.log.lock().unwrap().push(format!("send:{command}"));
        if self.fail_on == Some(command) {
            return Err(Error::op("test", "stdin closed"));
        }
        Ok(())
    }
    fn wait_for_output(&self, marker: &str, timeout: Duration) -> crate::Result<bool> {
        self.log
            .lock()
            .unwrap()
            .push(format!("wait:{marker}:{}", timeout.as_millis()));
        Ok(self.confirms)
    }
}

struct Freeze;
impl SaveControl for Freeze {
    fn freeze_commands(&self) -> Vec<String> {
        vec!["save-off".into(), "save-all flush".into()]
    }
    fn saved_marker(&self) -> String {
        "Saved the game".into()
    }
    fn thaw_commands(&self) -> Vec<String> {
        vec!["save-on".into()]
    }
}

#[test]
fn save_freeze_orders_commands_and_is_consistent() {
    let fx = Fx::new();
    let live = FakeLive::new(true);
    let mut ctx = fx.ctx();
    ctx.running = true;
    ctx.live = Some(&live);
    ctx.save_control = Some(&Freeze);
    let info = create(&ctx, Reason::Manual).unwrap();
    assert_eq!(info.strategy, Strategy::SaveFreeze);
    assert!(info.consistent);
    assert_eq!(
        live.log(),
        [
            "send:save-off",
            "send:save-all flush",
            "wait:Saved the game:120000",
            "send:save-on"
        ]
    );
}

#[test]
fn save_freeze_thaws_on_error() {
    let fx = Fx::new();
    let live = FakeLive::new(false);
    let mut ctx = fx.ctx();
    ctx.running = true;
    ctx.live = Some(&live);
    ctx.save_control = Some(&Freeze);
    let env = BackupEnv {
        save_timeout: Duration::from_millis(5),
        ..BackupEnv::default()
    };
    assert_eq!(
        code(create_with(&ctx, Reason::Manual, &env).unwrap_err()),
        "backup_save_timeout"
    );
    assert_eq!(live.log().last().map(String::as_str), Some("send:save-on"));
    assert!(!fx.store.join(PRIMARY).exists());
    assert!(!fx.store.join(INCOMING).exists());

    // A failing freeze command still triggers the thaw.
    let live = FakeLive {
        fail_on: Some("save-all flush"),
        ..FakeLive::new(true)
    };
    ctx.live = Some(&live);
    assert_eq!(code(create(&ctx, Reason::Manual).unwrap_err()), "test");
    assert_eq!(live.log(), ["send:save-off", "send:save-all flush", "send:save-on"]);
}

#[test]
fn stable_snapshot_consistent_when_files_are_quiet() {
    let fx = Fx::new();
    let calls = AtomicU32::new(0);
    let hook = |_: u32| {
        calls.fetch_add(1, Ordering::SeqCst);
    };
    let env = BackupEnv {
        between_snapshots: Some(&hook),
        ..BackupEnv::default()
    };
    let mut ctx = fx.ctx();
    ctx.running = true;
    let info = create_with(&ctx, Reason::Manual, &env).unwrap();
    assert_eq!(info.strategy, Strategy::StableSnapshot);
    assert!(info.consistent);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn stable_snapshot_marks_inconsistent_when_files_keep_changing() {
    let fx = Fx::new();
    let attempts = Mutex::new(Vec::new());
    let path = fx.root.join("world/level.dat");
    let hook = |attempt: u32| {
        attempts.lock().unwrap().push(attempt);
        std::fs::write(&path, format!("changed {attempt}")).unwrap();
        bump_mtime(&path, attempt as u64 * 10);
    };
    let env = BackupEnv {
        between_snapshots: Some(&hook),
        ..BackupEnv::default()
    };
    let mut ctx = fx.ctx();
    ctx.running = true;
    let info = create_with(&ctx, Reason::Manual, &env).unwrap();
    assert_eq!(info.strategy, Strategy::StableSnapshot);
    assert!(!info.consistent);
    assert_eq!(*attempts.lock().unwrap(), [1, 2, 3]);
    let m = archive::read_manifest(&fx.store.join(PRIMARY)).unwrap();
    assert!(!m.consistent);
    assert!(verify(&fx.store, Slot::Primary).unwrap().ok);
}

// ---------------------------------------------------------------------------
// Schedule, targets, formats
// ---------------------------------------------------------------------------

#[test]
fn schedule_and_due() {
    let fx = Fx::new();
    std::fs::create_dir_all(&fx.store).unwrap();
    let now = time::OffsetDateTime::now_utc();
    assert_eq!(schedule(&fx.store, &fx.target), Some(60));
    assert!(is_due(&fx.store, &fx.target, now), "no primary → due");

    let info = create(&fx.ctx(), Reason::Scheduled).unwrap();
    let created = parse_rfc3339(&info.created_at).unwrap();
    assert!(!is_due(&fx.store, &fx.target, created + time::Duration::minutes(59)));
    assert!(is_due(&fx.store, &fx.target, created + time::Duration::minutes(60)));
    let st = status(&fx.store, &fx.target, &fx.root).unwrap();
    assert_eq!(st.interval_minutes, Some(60));
    assert_eq!(st.next_due, Some(format_rfc3339(created + time::Duration::minutes(60))));
    assert_eq!(next_due(&fx.store, &fx.target), st.next_due);

    set_schedule(&fx.store, Some(5)).unwrap();
    assert_eq!(schedule(&fx.store, &fx.target), Some(5));
    assert!(is_due(&fx.store, &fx.target, created + time::Duration::minutes(5)));

    set_schedule(&fx.store, None).unwrap();
    assert_eq!(schedule(&fx.store, &fx.target), None);
    assert!(!is_due(&fx.store, &fx.target, created + time::Duration::days(365)));
    assert!(status(&fx.store, &fx.target, &fx.root).unwrap().next_due.is_none());

    assert!(set_schedule(&fx.store, Some(0)).is_err());
}

#[test]
fn targets_from_adapter_or_default() {
    let game = crate::adapter::test_game::TestGame::new();
    let ids: Vec<String> = targets_for(&game, &instance(), Path::new("."))
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(ids, ["world", "server"]);
    let d = default_target();
    assert_eq!(d.id, "server");
    assert_eq!(d.include, [PathBuf::from(".")]);
    assert!(d.exclude.is_empty());
    assert!(d.before_changes);
    assert_eq!(d.title_key, "backups.target.server");
}

#[test]
fn file_and_dir_includes() {
    let mut fx = Fx::new();
    fx.target.include = vec!["world".into(), "server.properties".into(), "./missing".into()];
    create(&fx.ctx(), Reason::Manual).unwrap();
    let m = archive::read_manifest(&fx.store.join(PRIMARY)).unwrap();
    let paths: Vec<&str> = m.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["server.properties", "world/level.dat", "world/region/r.0.0.mca"]);
}

#[test]
fn serde_shapes() {
    assert_eq!(
        serde_json::to_value(Reason::Manual).unwrap(),
        serde_json::json!({"kind": "manual"})
    );
    assert_eq!(
        serde_json::to_value(Reason::BeforeChange { change: "mods".into() }).unwrap(),
        serde_json::json!({"kind": "before_change", "change": "mods"})
    );
    assert_eq!(serde_json::to_value(Slot::Intermediate).unwrap(), "intermediate");
    assert_eq!(serde_json::to_value(Strategy::StableSnapshot).unwrap(), "stable_snapshot");
    assert_eq!(
        serde_json::to_value(BeforeChange::AlreadyCurrent).unwrap(),
        serde_json::json!({"kind": "already_current"})
    );
    let fx = Fx::new();
    let info = create(&fx.ctx(), Reason::Manual).unwrap();
    let v = serde_json::to_value(BeforeChange::Created(info)).unwrap();
    assert_eq!(v["kind"], "created");
    assert_eq!(v["slot"]["slot"], "primary");
    assert_eq!(v["slot"]["strategy"], "offline");
}

#[test]
fn rfc3339_parsing() {
    let t = parse_rfc3339("2026-12-05T10:20:30.250Z").unwrap();
    assert_eq!(t.unix_timestamp(), 1796466030);
    assert_eq!(t.millisecond(), 250);
    assert_eq!(
        parse_rfc3339("2026-12-05T12:20:30+02:00").unwrap().unix_timestamp(),
        1796466030
    );
    assert_eq!(parse_rfc3339("2026-12-05T10:20:30Z").unwrap().unix_timestamp(), 1796466030);
    for bad in [
        "",
        "2026-12-05",
        "2026-13-05T10:20:30Z",
        "2026-12-05T10:20:30",
        "2026-12-05T10:20:30.Z",
        "now",
    ] {
        assert!(parse_rfc3339(bad).is_none(), "{bad}");
    }
    let now = time::OffsetDateTime::now_utc();
    let s = format_rfc3339(now);
    assert!(s.ends_with('Z'), "{s}");
    assert_eq!(parse_rfc3339(&s).unwrap().unix_timestamp(), now.unix_timestamp());
}

#[test]
fn unsafe_archive_paths_are_rejected() {
    use super::util::safe_rel_path;
    assert!(safe_rel_path("world/level.dat").is_some());
    for bad in [
        "",
        "/etc/passwd",
        "../x",
        "a/../b",
        "a//b",
        "C:/x",
        "a\\b",
        ".ugsm/instance.json",
        "./a",
    ] {
        assert!(safe_rel_path(bad).is_none(), "{bad}");
    }
}
