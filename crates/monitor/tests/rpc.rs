//! End-to-end protocol test against the real binary over a Unix socket.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use ugsm_monitor_proto::*;

const BIN: &str = env!("CARGO_BIN_EXE_ugsm-monitor");

struct Module {
    child: Child,
    endpoint: PathBuf,
    data: PathBuf,
    _dir: tempfile::TempDir,
}

impl Drop for Module {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_at(endpoint: &Path, data: &Path) -> Child {
    Command::new(BIN)
        .arg("--data-dir")
        .arg(data)
        .arg("--endpoint")
        .arg(endpoint)
        .args(["--idle-exit-secs", "2"])
        .stdin(Stdio::null())
        .spawn()
        .expect("spawn module")
}

fn start() -> Module {
    let dir = tempfile::tempdir().unwrap();
    let endpoint = dir.path().join("m.sock");
    let data = dir.path().join("data");
    let child = spawn_at(&endpoint, &data);
    Module {
        child,
        endpoint,
        data,
        _dir: dir,
    }
}

fn wait_exit(child: &mut Child, within: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if let Some(s) = child.try_wait().unwrap() {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

struct Client {
    w: UnixStream,
    r: BufReader<UnixStream>,
    next_id: u64,
    notifications: Vec<Request>,
}

impl Client {
    fn connect(path: &Path) -> Self {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match UnixStream::connect(path) {
                Ok(s) => {
                    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                    return Self {
                        r: BufReader::new(s.try_clone().unwrap()),
                        w: s,
                        next_id: 1,
                        notifications: Vec::new(),
                    };
                }
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => panic!("cannot connect: {e}"),
            }
        }
    }

    fn send_raw(&mut self, line: &str) {
        self.w.write_all(line.as_bytes()).unwrap();
        self.w.write_all(b"\n").unwrap();
    }

    fn read_message(&mut self) -> Message {
        let mut line = String::new();
        let n = self.r.read_line(&mut line).expect("read");
        assert!(n > 0, "connection closed");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad message {line}: {e}"))
    }

    /// Next response; notifications that arrive meanwhile are kept.
    fn response(&mut self) -> Response {
        loop {
            match self.read_message() {
                Message::Response(r) => return r,
                Message::Request(n) => self.notifications.push(n),
            }
        }
    }

    fn call(&mut self, method: &str, params: Option<Value>) -> Response {
        let id = self.next_id;
        self.next_id += 1;
        self.send_raw(&serde_json::to_string(&Request::new(id, method, params)).unwrap());
        let r = self.response();
        assert_eq!(r.id, Some(id));
        r
    }

    fn ok<T: serde::de::DeserializeOwned>(&mut self, method: &str, params: Option<Value>) -> T {
        let r = self.call(method, params);
        assert!(r.error.is_none(), "{method} failed: {:?}", r.error);
        serde_json::from_value(r.result.unwrap_or(Value::Null)).unwrap_or_else(|e| panic!("{method} result: {e}"))
    }

    fn err_code(&mut self, method: &str, params: Option<Value>) -> i32 {
        self.call(method, params).error.expect("error expected").code
    }

    fn hello(&mut self) -> HelloResult {
        self.ok(method::HELLO, Some(json!({"client": "ugsm-test/0", "protocol": ["1.0"]})))
    }
}

/// A process named `java` whose command line looks like a Minecraft client:
/// a copy of `/bin/sh` blocked on `read`. Not `cat`: newer distros ship
/// multicall coreutils that refuse to run under another name.
fn fake_minecraft_client(dir: &Path) -> Child {
    let exe = dir.join("java");
    std::fs::copy(std::fs::canonicalize("/bin/sh").unwrap(), &exe).unwrap();
    // Exec right after writing can fail with ETXTBSY while another test thread forks.
    for _ in 0..50 {
        match Command::new(&exe)
            .args(["-c", "read _", "net.minecraft.client.main.Main"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
        {
            Ok(c) => {
                // Wait until the child has exec'd, so the module sees `java`, not our fork.
                let comm = format!("/proc/{}/comm", c.id());
                for _ in 0..100 {
                    if std::fs::read_to_string(&comm).is_ok_and(|n| n.trim() == "java") {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let mut c = c;
                assert!(c.try_wait().unwrap().is_none(), "fake client exited right away");
                return c;
            }
            Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("spawn fake client: {e}"),
        }
    }
    panic!("spawn fake client: text file busy");
}

#[test]
fn full_session() {
    let fake_dir = tempfile::tempdir().unwrap();
    let mut fake = fake_minecraft_client(fake_dir.path());
    let mut m = start();
    let mut c = Client::connect(&m.endpoint);

    // Hello first.
    assert_eq!(c.err_code(method::SYSTEM_SNAPSHOT, None), code::HELLO_REQUIRED);
    let hello = c.hello();
    assert_eq!(hello.protocol, PROTOCOL_VERSION);
    assert!(hello.module.starts_with("ugsm-monitor/"));
    assert!(hello.capabilities.contains(&Capability::System));
    assert!(hello.capabilities.contains(&Capability::History));
    assert!(!hello.capabilities.contains(&Capability::ProcessNetwork));

    // Snapshot.
    let s: Snapshot = c.ok(method::SYSTEM_SNAPSHOT, None);
    assert!(s.system.mem_total_bytes > 0);
    assert!(s.system.mem_used_bytes <= s.system.mem_total_bytes);
    assert!((0.0..=100.0).contains(&s.system.cpu_percent));
    assert!(s.system.cpu_logical_cores >= 1);
    assert!(s.ts_ms > 1_600_000_000_000);
    let client = s.processes.iter().find(|p| p.pid == fake.id()).expect("fake client detected");
    assert_eq!(
        (client.kind, client.game.as_deref()),
        (ProcessKind::Client, Some("minecraft-java"))
    );
    assert!(client.alive);
    let _ = fake.kill();
    let _ = fake.wait();

    // Watch this test process.
    let me = std::process::id();
    let w: WatchResult = c.ok(
        method::PROCESS_WATCH,
        Some(json!({"processes": [{"pid": me, "label": "test", "server_id": "srv-1", "game": "minecraft-java"}]})),
    );
    assert_eq!(w.watched, vec![me]);
    std::thread::sleep(Duration::from_millis(1100));
    let s: Snapshot = c.ok(method::SYSTEM_SNAPSHOT, None);
    let p = s.processes.iter().find(|p| p.pid == me).expect("watched process in snapshot");
    assert_eq!(p.kind, ProcessKind::Server);
    assert!(p.alive && p.mem_bytes > 0);
    assert_eq!(p.server_id.as_deref(), Some("srv-1"));
    assert_eq!(p.net_rx_bps, None);
    assert!(s.groups.servers.mem_bytes >= p.mem_bytes);

    // Subscribe: at least two notifications.
    let sub: SubscribeResult = c.ok(method::SUBSCRIBE, Some(json!({"interval_ms": 1000})));
    assert_eq!(sub.interval_ms, 1000);
    let deadline = Instant::now() + Duration::from_secs(8);
    while c.notifications.len() < 2 && Instant::now() < deadline {
        match c.read_message() {
            Message::Request(n) => c.notifications.push(n),
            Message::Response(r) => panic!("unexpected response {r:?}"),
        }
    }
    assert!(c.notifications.len() >= 2, "got {} notifications", c.notifications.len());
    for n in &c.notifications {
        assert_eq!(n.method, method::METRICS);
        assert_eq!(n.id, None);
        let snap: Snapshot = serde_json::from_value(n.params.clone().unwrap()).unwrap();
        assert!(snap.system.mem_total_bytes > 0);
    }
    let _: Value = c.ok(method::UNSUBSCRIBE, None);

    // History.
    let now = s.ts_ms + 10_000;
    let h: HistoryResult = c.ok(
        method::HISTORY_QUERY,
        Some(
            serde_json::to_value(HistoryQuery {
                series: vec![series::SYSTEM_CPU.into(), series::SERVERS_MEM.into()],
                from_ms: now - 120_000,
                to_ms: now,
                step_ms: None,
            })
            .unwrap(),
        ),
    );
    assert_eq!(h.series.len(), 2);
    assert!(h.series[0].values.iter().any(Option::is_some), "{h:?}");
    assert!(h.series[1].values.iter().flatten().any(|v| *v > 0.0));
    assert_eq!(
        c.err_code(
            method::HISTORY_QUERY,
            Some(json!({"series": ["bogus"], "from_ms": 0, "to_ms": 1}))
        ),
        code::INVALID_PARAMS
    );

    // Configure: partial updates persist.
    let cfg: ModuleConfig = c.ok(method::MODULE_CONFIGURE, Some(json!({"history_max_mb": 64})));
    assert_eq!(
        cfg,
        ModuleConfig {
            background_history: Some(false),
            history_max_mb: Some(64)
        }
    );
    let cfg: ModuleConfig = c.ok(method::MODULE_CONFIGURE, Some(json!({"background_history": false})));
    assert_eq!(cfg.history_max_mb, Some(64));
    let cfg: ModuleConfig = c.ok(method::MODULE_CONFIGURE, Some(json!({})));
    assert_eq!(cfg.history_max_mb, Some(64));
    let on_disk: ModuleConfig = serde_json::from_str(&std::fs::read_to_string(m.data.join("config.json")).unwrap()).unwrap();
    assert_eq!(on_disk.history_max_mb, Some(64));
    assert_eq!(
        c.err_code(method::MODULE_CONFIGURE, Some(json!({"history_max_mb": 2}))),
        code::INVALID_PARAMS
    );

    // Errors.
    assert_eq!(c.err_code("no.such.method", None), code::METHOD_NOT_FOUND);
    c.send_raw("this is not json");
    let r = c.response();
    assert_eq!((r.id, r.error.unwrap().code), (None, code::PARSE_ERROR));
    // A notification gets no reply: the next response belongs to the next call.
    c.send_raw(r#"{"jsonrpc":"2.0","method":"unsubscribe"}"#);
    let _: Value = c.ok(method::UNSUBSCRIBE, None);

    // A second instance on the same endpoint exits 0 at once.
    let other_data = m.data.with_file_name("data2");
    let mut second = spawn_at(&m.endpoint, &other_data);
    let status = wait_exit(&mut second, Duration::from_secs(5)).expect("second instance should exit");
    assert!(status.success());
    // ...and the first one still answers.
    let _: Snapshot = c.ok(method::SYSTEM_SNAPSHOT, None);

    // After the last client leaves the module exits on its own.
    drop(c);
    let status = wait_exit(&mut m.child, Duration::from_secs(6)).expect("module should idle-exit");
    assert!(status.success());
    assert!(m.data.join("history.bin").exists(), "history flushed on exit");
    assert!(!m.endpoint.exists(), "socket removed on exit");
    assert!(m.data.join("monitor.log").exists());
}

#[test]
fn shutdown_and_restart_keeps_history() {
    let mut m = start();
    let mut c = Client::connect(&m.endpoint);
    c.hello();
    let _: SubscribeResult = c.ok(method::SUBSCRIBE, Some(json!({"interval_ms": 1000})));
    while c.notifications.is_empty() {
        if let Message::Request(n) = c.read_message() {
            c.notifications.push(n);
        }
    }
    let r = c.call(method::MODULE_SHUTDOWN, None);
    // `"result": null` reads back as `None`.
    assert!(r.error.is_none() && r.result.is_none_or(|v| v.is_null()));
    let status = wait_exit(&mut m.child, Duration::from_secs(5)).expect("module should exit after shutdown");
    assert!(status.success());
    assert!(m.data.join("history.bin").exists());

    // Restart on the same data dir: history is still there.
    m.child = spawn_at(&m.endpoint, &m.data);
    let mut c = Client::connect(&m.endpoint);
    c.hello();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let h: HistoryResult = c.ok(
        method::HISTORY_QUERY,
        Some(json!({"series": [series::SYSTEM_MEM], "from_ms": now - 60_000, "to_ms": now + 1000})),
    );
    assert!(h.series[0].values.iter().any(Option::is_some));
    let _: Value = c.ok(method::MODULE_SHUTDOWN, None);
    assert!(wait_exit(&mut m.child, Duration::from_secs(5)).is_some_and(|s| s.success()));
}

#[test]
fn version_flag() {
    let out = Command::new(BIN).arg("--version").output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8(out.stdout).unwrap();
    assert_eq!(s.trim(), format!("ugsm-monitor {} protocol 1.0", env!("CARGO_PKG_VERSION")));
}

#[test]
fn background_history_keeps_module_alive() {
    let mut m = start();
    let mut c = Client::connect(&m.endpoint);
    c.hello();
    let _: ModuleConfig = c.ok(method::MODULE_CONFIGURE, Some(json!({"background_history": true})));
    drop(c);
    std::thread::sleep(Duration::from_millis(3500));
    assert!(
        m.child.try_wait().unwrap().is_none(),
        "module must keep running with background_history"
    );
    let mut c = Client::connect(&m.endpoint);
    c.hello();
    let _: ModuleConfig = c.ok(method::MODULE_CONFIGURE, Some(json!({"background_history": false})));
    drop(c);
    let status = wait_exit(&mut m.child, Duration::from_secs(6)).expect("idle exit after background_history is off");
    assert!(status.success());
}
