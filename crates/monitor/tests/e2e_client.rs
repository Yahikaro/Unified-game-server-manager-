//! End to end: the app-side client (`ugsm-monitor-client`) against the real
//! module binary. Runs on every OS, so on Windows CI it exercises both ends
//! of the named pipe together.

use std::path::Path;
use std::time::{Duration, Instant};
use ugsm_monitor_client::{Event, launcher};
use ugsm_monitor_proto::{Capability, HistoryQuery, ModuleConfig, WatchedProcess, series};

fn endpoint(dir: &Path) -> String {
    let tag = format!("e2e-{}-{}", std::process::id(), dir.file_name().unwrap().to_string_lossy());
    if cfg!(windows) {
        format!(r"\\.\pipe\ugsm-monitor-test-{tag}")
    } else {
        dir.join(format!("{tag}.sock")).to_string_lossy().into_owned()
    }
}

#[test]
fn client_drives_real_module() {
    let dir = tempfile::tempdir().unwrap();
    let ep = endpoint(dir.path());
    let exe = Path::new(env!("CARGO_BIN_EXE_ugsm-monitor"));
    let data = dir.path().join("data");

    let c = launcher::start_and_connect(exe, &data, &ep, "ugsm/e2e").expect("start module");
    let hello = c.hello_result().unwrap().clone();
    assert_eq!(hello.protocol, "1.0");
    assert!(hello.module.starts_with("ugsm-monitor/"));
    assert!(hello.capabilities.contains(&Capability::System));
    assert!(!hello.capabilities.contains(&Capability::ProcessNetwork));

    let snap = c.snapshot().unwrap();
    assert!(snap.system.mem_total_bytes > 0);
    assert!((0.0..=100.0).contains(&snap.system.cpu_percent));

    let me = std::process::id();
    let w = c
        .watch(&[WatchedProcess {
            pid: me,
            label: "e2e".into(),
            server_id: Some("srv-1".into()),
            game: Some("test-game".into()),
        }])
        .unwrap();
    assert_eq!(w.watched, vec![me]);

    let events = c.take_events().expect("event channel");
    c.subscribe(1000).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = 0;
    while got < 2 && Instant::now() < deadline {
        if let Ok(Event::Metrics(s)) = events.recv_timeout(Duration::from_secs(3)) {
            let p = s.processes.iter().find(|p| p.pid == me).expect("watched process in metrics");
            assert!(p.alive && p.mem_bytes > 0);
            assert_eq!(p.server_id.as_deref(), Some("srv-1"));
            got += 1;
        }
    }
    assert_eq!(got, 2, "expected two metrics notifications");

    let now = snap.ts_ms + 10_000;
    let h = c
        .history(&HistoryQuery {
            series: vec![series::SYSTEM_CPU.into(), series::SERVERS_MEM.into()],
            from_ms: snap.ts_ms.saturating_sub(60_000),
            to_ms: now,
            step_ms: Some(1000),
        })
        .unwrap();
    assert_eq!(h.series.len(), 2);
    assert!(h.series[0].values.iter().any(Option::is_some), "history has samples");

    let cfg = c
        .configure(&ModuleConfig {
            history_max_mb: Some(64),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(cfg.history_max_mb, Some(64));
    assert_eq!(cfg.background_history, Some(false));

    c.unsubscribe().unwrap();
    launcher::stop_running(&ep, "ugsm/e2e", Some(&c)).expect("module stops");
    assert!(launcher::connect_existing(&ep, "ugsm/e2e").unwrap().is_none());
    assert!(data.join("config.json").exists());
}
