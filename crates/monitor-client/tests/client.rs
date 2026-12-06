//! Client against an in-test fake module speaking protocol v1, on a Unix
//! socket or (on Windows) a named pipe, so the real transport is exercised.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;
use ugsm_monitor_client::{Client, Error, Event, Store, launcher};
use ugsm_monitor_proto::{Capability, HistoryQuery, ModuleConfig, WatchedProcess};

const CLIENT: &str = "ugsm/0.0.0-test";

fn sample_snapshot() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/protocol/examples/notify-metrics.Snapshot.json");
    let msg: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    msg["params"].clone()
}

struct Fake {
    _dir: tempfile::TempDir,
    endpoint: String,
}

/// Serves connections one at a time until `module.shutdown`, then stops
/// listening. `protocol` is what `hello` answers.
#[cfg(unix)]
fn fake_module(protocol: &'static str) -> Fake {
    use std::os::unix::net::UnixListener;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let endpoint = path.to_string_lossy().into_owned();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(conn) = conn else { break };
            let out = conn.try_clone().unwrap();
            if serve(conn, out, protocol) {
                let _ = std::fs::remove_file(&path);
                break;
            }
        }
    });
    Fake { _dir: dir, endpoint }
}

#[cfg(windows)]
fn fake_module(protocol: &'static str) -> Fake {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    static N: AtomicU32 = AtomicU32::new(0);
    let endpoint = format!(
        r"\\.\pipe\ugsm-monitor-client-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    );
    let wide: Vec<u16> = endpoint.encode_utf16().chain(Some(0)).collect();
    let create = move || -> OwnedHandle {
        // SAFETY: NUL-terminated name; the handle is checked and owned.
        unsafe {
            let h = CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                std::ptr::null(),
            );
            assert!(h != INVALID_HANDLE_VALUE, "CreateNamedPipeW failed");
            OwnedHandle::from_raw_handle(h as _)
        }
    };
    let mut next = create();
    std::thread::spawn(move || {
        loop {
            let current = next;
            // SAFETY: valid pipe handle; synchronous wait for a client.
            let ok = unsafe {
                ConnectNamedPipe(
                    std::os::windows::io::AsRawHandle::as_raw_handle(&current) as _,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
                break;
            }
            // Keep an instance ready while serving, so reconnects never miss.
            next = create();
            let file = std::fs::File::from(current);
            let out = file.try_clone().unwrap();
            if serve(file, out, protocol) {
                // Dropping `next` removes the last instance: the endpoint is gone.
                break;
            }
        }
    });
    Fake {
        _dir: tempfile::tempdir().unwrap(),
        endpoint,
    }
}

/// Returns true if asked to shut down.
fn serve(conn: impl Read, mut out: impl Write, protocol: &str) -> bool {
    let mut send = |v: Value| {
        let mut line = serde_json::to_vec(&v).unwrap();
        line.push(b'\n');
        out.write_all(&line).is_ok()
    };
    for line in BufReader::new(conn).lines() {
        let Ok(line) = line else { return false };
        let req: Value = serde_json::from_str(&line).unwrap();
        let id = req["id"].clone();
        let ok = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        let err = |code: i32, msg: &str| json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}});
        match req["method"].as_str().unwrap() {
            "hello" => {
                assert_eq!(req["params"]["client"], CLIENT);
                assert_eq!(req["params"]["protocol"], json!(["1.0"]));
                send(ok(
                    json!({"module": "ugsm-monitor/9.9.9", "protocol": protocol, "capabilities": ["system", "history"]}),
                ));
            }
            "system.snapshot" => {
                send(ok(sample_snapshot()));
            }
            "subscribe" => {
                let interval = req["params"]["interval_ms"].as_u64().unwrap().max(1000);
                send(ok(json!({"interval_ms": interval})));
                for _ in 0..2 {
                    send(json!({"jsonrpc": "2.0", "method": "metrics", "params": sample_snapshot()}));
                }
                // Unknown notifications must be ignored.
                send(json!({"jsonrpc": "2.0", "method": "something.new", "params": {}}));
            }
            "unsubscribe" => {
                send(ok(Value::Null));
            }
            "process.watch" => {
                let pids: Vec<Value> = req["params"]["processes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p["pid"].clone())
                    .collect();
                send(ok(json!({"watched": pids})));
            }
            "module.configure" => {
                let mut c = json!({"background_history": false, "history_max_mb": 50});
                if let Some(b) = req["params"].get("background_history") {
                    c["background_history"] = b.clone();
                }
                send(ok(c));
            }
            "history.query" => {
                send(err(3, "history is not available"));
            }
            "module.shutdown" => {
                send(ok(Value::Null));
                return true;
            }
            "test.drop" => return false,
            _ => {
                send(err(-32601, "method not found"));
            }
        }
    }
    false
}

#[test]
fn hello_snapshot_and_calls() {
    let fake = fake_module("1.0");
    let c = Client::connect_and_hello(&fake.endpoint, CLIENT).unwrap();
    let h = c.hello_result().unwrap();
    assert_eq!(h.module, "ugsm-monitor/9.9.9");
    assert_eq!(h.capabilities, vec![Capability::System, Capability::History]);

    let s = c.snapshot().unwrap();
    assert_eq!(s.system.cpu_logical_cores, 16);
    assert_eq!(s.processes.len(), 2);

    let w = c
        .watch(&[WatchedProcess {
            pid: 42,
            label: "srv".into(),
            server_id: Some("s1".into()),
            game: None,
        }])
        .unwrap();
    assert_eq!(w.watched, vec![42]);

    let cfg = c.configure(&ModuleConfig::default()).unwrap();
    assert_eq!(cfg.history_max_mb, Some(50));
    let cfg = c
        .configure(&ModuleConfig {
            background_history: Some(true),
            history_max_mb: None,
        })
        .unwrap();
    assert_eq!(cfg.background_history, Some(true));

    let q = HistoryQuery {
        series: vec!["system.cpu".into()],
        from_ms: 0,
        to_ms: 1,
        step_ms: None,
    };
    let e = c.history(&q).unwrap_err();
    assert!(matches!(e, Error::Rpc { code: 3, .. }), "{e:?}");
    assert_eq!(e.code(), "monitor_rpc");
    assert!(c.is_connected());
}

#[test]
fn subscribe_delivers_notifications() {
    let fake = fake_module("1.3");
    let c = Client::connect_and_hello(&fake.endpoint, CLIENT).unwrap();
    let events = c.take_events().unwrap();
    assert!(c.take_events().is_none());
    assert_eq!(c.subscribe(500).unwrap().interval_ms, 1000);
    for _ in 0..2 {
        match events.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Metrics(s) => assert_eq!(s.ts_ms, 1764910802000),
            other => panic!("unexpected {other:?}"),
        }
    }
    c.unsubscribe().unwrap();
    // Closing ourselves ends the stream without a Disconnected event.
    c.close();
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Err(RecvTimeoutError::Disconnected)
    );
}

#[test]
fn major_mismatch_is_incompatible() {
    let fake = fake_module("2.0");
    let c = Client::connect(&fake.endpoint).unwrap();
    let e = c.hello(CLIENT).unwrap_err();
    assert!(matches!(&e, Error::Incompatible(p) if p == "2.0"), "{e:?}");
    assert_eq!(e.code(), "monitor_incompatible");
    assert!(c.hello_result().is_none());
}

#[test]
fn disconnect_is_reported() {
    let fake = fake_module("1.0");
    let c = Client::connect_and_hello(&fake.endpoint, CLIENT).unwrap();
    let events = c.take_events().unwrap();
    // The fake drops the connection without answering.
    let e = c.call::<(), Value>("test.drop", None).unwrap_err();
    assert!(matches!(e, Error::Disconnected(_)), "{e:?}");
    match events.recv_timeout(Duration::from_secs(5)).unwrap() {
        Event::Disconnected(reason) => assert!(reason.contains("closed"), "{reason}"),
        other => panic!("unexpected {other:?}"),
    }
    assert!(!c.is_connected());
    assert!(matches!(c.snapshot(), Err(Error::Disconnected(_))));
}

#[test]
fn launcher_reuses_running_module_and_stops_it() {
    let fake = fake_module("1.0");
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path());
    // Not installed, but already running: just connect.
    let c = launcher::ensure_running(&store, &fake.endpoint, CLIENT).unwrap();
    assert!(c.hello_result().is_some());
    drop(c);
    launcher::stop_running(&fake.endpoint, CLIENT, None).unwrap();
    assert!(launcher::connect_existing(&fake.endpoint, CLIENT).unwrap().is_none());
    // Nothing running and nothing installed.
    let e = launcher::ensure_running(&store, &fake.endpoint, CLIENT).unwrap_err();
    assert_eq!(e.code(), "monitor_not_installed");
    // Stopping when nothing runs is fine.
    launcher::stop_running(&fake.endpoint, CLIENT, None).unwrap();
}

#[cfg(unix)]
#[test]
fn launcher_reports_start_failure() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::new(tmp.path());
    let v = ugsm_monitor_client::Version::new(0, 1, 0);
    std::fs::create_dir_all(store.version_dir(v)).unwrap();
    let exe = store.exe_path(v);
    std::fs::write(&exe, "#!/bin/sh\nexit 3\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    store.set_current(v).unwrap();
    let endpoint = tmp.path().join("none.sock").to_string_lossy().into_owned();
    let e = launcher::ensure_running(&store, &endpoint, CLIENT).unwrap_err();
    assert_eq!(e.code(), "monitor_start_failed");
    assert!(e.to_string().contains("exited"), "{e}");
}
