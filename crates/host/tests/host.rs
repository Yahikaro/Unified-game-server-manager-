//! End-to-end tests: real ugsm-host process + fake game server.

use std::path::{Path, PathBuf};
use std::time::Duration;
use ugsm_core::adapter::lifecycle::{LaunchSpec, Readiness, ServerStatus, StopStrategy};
use ugsm_core::host_client::{HostConnection, spawn_host};
use ugsm_core::host_protocol::{Event, HostSpec, Request};
use ugsm_core::instance::ProcessPriority;

const T: Duration = Duration::from_secs(15);

fn spec(dir: &Path, id: &str, args: &[&str], stop: StopStrategy) -> HostSpec {
    HostSpec {
        server_id: id.into(),
        launch: LaunchSpec {
            program: PathBuf::from(env!("CARGO_BIN_EXE_fake-server")),
            args: args.iter().map(|s| s.to_string()).collect(),
            working_dir: dir.into(),
            env: Default::default(),
        },
        stop,
        readiness: Readiness::OutputContains { text: "READY".into() },
        priority: ProcessPriority::BelowNormal,
        affinity: None,
        console_log_dir: dir.join("logs"),
        backlog_lines: 100,
    }
}

fn unique_id(name: &str) -> String {
    format!("test-{name}-{}", std::process::id())
}

async fn start(dir: &Path, id: &str, args: &[&str], stop: StopStrategy) -> HostConnection {
    let s = spec(dir, id, args, stop);
    spawn_host(Path::new(env!("CARGO_BIN_EXE_ugsm-host")), &s, &dir.join("spec.json")).unwrap();
    let (conn, hello) = HostConnection::connect(id, T).await.unwrap();
    assert!(matches!(hello, Event::Hello { protocol: 1, .. }), "{hello:?}");
    conn
}

fn is_status(s: ServerStatus) -> impl FnMut(&Event) -> bool {
    move |e| matches!(e, Event::Status { status } if *status == s)
}

#[tokio::test]
async fn start_console_and_graceful_stop_via_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let id = unique_id("stdin");
    let mut c = start(
        dir.path(),
        &id,
        &[],
        StopStrategy::StdinCommand {
            command: "stop".into(),
            timeout: T,
        },
    )
    .await;

    c.wait_for(T, is_status(ServerStatus::Running)).await.unwrap();
    c.send(&Request::Stdin {
        line: "echo привет".into(),
    })
    .await
    .unwrap();
    c.wait_for(T, |e| matches!(e, Event::Output { line, .. } if line == "привет"))
        .await
        .unwrap();

    c.send(&Request::Stop).await.unwrap();
    c.wait_for(T, is_status(ServerStatus::Stopping)).await.unwrap();
    let exited = c.wait_for(T, |e| matches!(e, Event::Exited { .. })).await.unwrap();
    assert_eq!(
        exited,
        Event::Exited {
            code: Some(0),
            expected: true
        }
    );

    let log = std::fs::read_to_string(dir.path().join("logs/console.log")).unwrap();
    assert!(
        log.contains("READY") && log.contains("SAVING") && log.contains("warn: this is stderr"),
        "{log}"
    );
}

#[tokio::test]
async fn ctrl_c_stop_lets_server_save() {
    let dir = tempfile::tempdir().unwrap();
    let id = unique_id("ctrlc");
    let mut c = start(dir.path(), &id, &[], StopStrategy::CtrlC { timeout: T }).await;
    c.wait_for(T, is_status(ServerStatus::Running)).await.unwrap();
    c.send(&Request::Stop).await.unwrap();
    c.wait_for(T, |e| matches!(e, Event::Output { line, .. } if line == "SAVING"))
        .await
        .unwrap();
    let exited = c.wait_for(T, |e| matches!(e, Event::Exited { .. })).await.unwrap();
    assert!(matches!(exited, Event::Exited { expected: true, .. }), "{exited:?}");
}

#[tokio::test]
async fn unexpected_exit_is_reported_as_crash() {
    let dir = tempfile::tempdir().unwrap();
    let id = unique_id("crash");
    let mut c = start(
        dir.path(),
        &id,
        &[],
        StopStrategy::StdinCommand {
            command: "stop".into(),
            timeout: T,
        },
    )
    .await;
    c.wait_for(T, is_status(ServerStatus::Running)).await.unwrap();
    c.send(&Request::Stdin { line: "crash".into() }).await.unwrap();
    c.wait_for(T, is_status(ServerStatus::Crashed)).await.unwrap();
    let exited = c.wait_for(T, |e| matches!(e, Event::Exited { .. })).await.unwrap();
    assert_eq!(
        exited,
        Event::Exited {
            code: Some(3),
            expected: false
        }
    );
}

#[tokio::test]
async fn stop_timeout_then_kill() {
    let dir = tempfile::tempdir().unwrap();
    let id = unique_id("kill");
    let mut c = start(
        dir.path(),
        &id,
        &["ignore-stop"],
        StopStrategy::StdinCommand {
            command: "stop".into(),
            timeout: Duration::from_millis(500),
        },
    )
    .await;
    c.wait_for(T, is_status(ServerStatus::Running)).await.unwrap();
    c.send(&Request::Stop).await.unwrap();
    c.wait_for(T, |e| matches!(e, Event::StopTimeout { .. })).await.unwrap();
    c.send(&Request::Kill).await.unwrap();
    // The host reports the exit (Unix) or disappears with the job (Windows).
    let r = c.wait_for(T, |e| matches!(e, Event::Exited { .. })).await;
    match r {
        Ok(ev) => assert!(matches!(ev, Event::Exited { expected: true, .. }), "{ev:?}"),
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof, "{e}"),
    }
}

#[tokio::test]
async fn late_client_gets_backlog_and_current_status() {
    let dir = tempfile::tempdir().unwrap();
    let id = unique_id("late");
    let mut first = start(
        dir.path(),
        &id,
        &[],
        StopStrategy::StdinCommand {
            command: "stop".into(),
            timeout: T,
        },
    )
    .await;
    first.wait_for(T, is_status(ServerStatus::Running)).await.unwrap();
    drop(first); // like the app closing

    let (mut second, hello) = HostConnection::connect(&id, T).await.unwrap();
    assert!(
        matches!(
            hello,
            Event::Hello {
                status: ServerStatus::Running,
                ..
            }
        ),
        "{hello:?}"
    );
    second
        .wait_for(T, |e| matches!(e, Event::Output { line, .. } if line == "READY"))
        .await
        .unwrap();
    second.send(&Request::Stop).await.unwrap();
    second.wait_for(T, |e| matches!(e, Event::Exited { .. })).await.unwrap();
}

#[tokio::test]
async fn wrong_protocol_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let id = unique_id("proto");
    let mut c = start(
        dir.path(),
        &id,
        &[],
        StopStrategy::StdinCommand {
            command: "stop".into(),
            timeout: T,
        },
    )
    .await;
    c.wait_for(T, is_status(ServerStatus::Running)).await.unwrap();
    // A raw client speaking another protocol version gets an error, the server keeps running.
    #[cfg(unix)]
    {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let mut s = tokio::net::UnixStream::connect(ugsm_core::host_protocol::socket_path(&id))
            .await
            .unwrap();
        s.write_all(b"{\"op\":\"hello\",\"protocol\":99}\n").await.unwrap();
        let mut line = String::new();
        BufReader::new(&mut s).read_line(&mut line).await.unwrap();
        assert!(line.contains("\"protocol\""), "{line}");
    }
    c.send(&Request::Stop).await.unwrap();
    c.wait_for(T, |e| matches!(e, Event::Exited { .. })).await.unwrap();
}

/// The Valheim adapter's real launch spec and Ctrl+C stop, run through the
/// host with the fake server standing in for `valheim_server`.
#[tokio::test]
async fn valheim_launch_spec_runs_and_stops_with_ctrl_c() {
    use ugsm_core::adapter::GameAdapter;
    use ugsm_core::adapter::lifecycle::LaunchContext;
    use ugsm_core::adapters::valheim::{Valheim, layout};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Мой сервер");
    let exe = root.join(layout::SERVER_DIR).join(layout::server_exe(cfg!(windows)));
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_fake-server"), &exe).unwrap();

    let manifest: ugsm_core::instance::InstanceManifest = serde_json::from_value(serde_json::json!({
        "schema_version": 1, "id": "vh", "game_id": "valheim", "name": "Vikings",
        "created_at": "2026-12-05T00:00:00Z",
        "config": {"basic": {"password": "hunter22", "world": "Midgard"}}
    }))
    .unwrap();
    let v = Valheim::new();
    let lc = v.lifecycle();
    let ctx = LaunchContext {
        instance_root: root.clone(),
        runtimes_dir: dir.path().join("rt"),
    };
    let launch = lc.launch_spec(&manifest, &ctx).unwrap();
    assert!(root.join(layout::SAVE_DIR).is_dir());

    let id = unique_id("valheim");
    let mut s = spec(dir.path(), &id, &[], lc.stop_strategy(&manifest));
    s.launch = launch;
    spawn_host(Path::new(env!("CARGO_BIN_EXE_ugsm-host")), &s, &dir.path().join("spec.json")).unwrap();
    let (mut c, _) = HostConnection::connect(&id, T).await.unwrap();
    c.wait_for(T, is_status(ServerStatus::Running)).await.unwrap();
    c.send(&Request::Stop).await.unwrap();
    c.wait_for(T, |e| matches!(e, Event::Output { line, .. } if line == "SAVING"))
        .await
        .unwrap();
    let exited = c.wait_for(T, |e| matches!(e, Event::Exited { .. })).await.unwrap();
    assert!(matches!(exited, Event::Exited { expected: true, .. }), "{exited:?}");
}
