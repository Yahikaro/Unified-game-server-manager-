use crate::platform::{self, Conn, Listener, Tree};
use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc};
use ugsm_core::adapter::lifecycle::{LifecycleEvent, Readiness, ServerStatus, StopStrategy};
use ugsm_core::host_protocol::{Event, HOST_PROTOCOL_VERSION, HostSpec, Request, Stream, socket_path};
use ugsm_core::logging::{LogConfig, Severity, TopicLogs};

struct Shared {
    status: ServerStatus,
    stopping: bool,
    backlog: VecDeque<Event>,
    backlog_cap: usize,
    pid: u32,
}

#[derive(Clone)]
struct Ctx {
    spec: Arc<HostSpec>,
    shared: Arc<Mutex<Shared>>,
    events: broadcast::Sender<Event>,
    console_log: Arc<TopicLogs>,
    stdin: mpsc::Sender<String>,
    tree: Arc<Tree>,
}

impl Ctx {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Record and broadcast an event. Output lines go to the backlog and the
    /// console log file.
    fn emit(&self, ev: Event) {
        let mut sh = self.lock();
        if let Event::Output { line, .. } = &ev {
            let _ = self.console_log.write_line("console", line);
            if sh.backlog.len() >= sh.backlog_cap {
                sh.backlog.pop_front();
            }
            sh.backlog.push_back(ev.clone());
        }
        // No receivers is fine: nobody is connected.
        let _ = self.events.send(ev);
    }

    fn transition(&self, event: LifecycleEvent) -> bool {
        let next = {
            let mut sh = self.lock();
            match sh.status.apply(event) {
                Some(next) if next != sh.status => {
                    sh.status = next;
                    next
                }
                _ => return false,
            }
        };
        self.emit(Event::Status { status: next });
        true
    }

    fn error(&self, code: &str, message: impl ToString) {
        self.emit(Event::Error {
            code: code.into(),
            message: message.to_string(),
        });
    }
}

pub async fn run(spec: HostSpec) -> Result<(), String> {
    platform::prepare_host().map_err(|e| format!("prepare: {e}"))?;
    let console_log = TopicLogs::new(LogConfig {
        dir: spec.console_log_dir.clone(),
        retention: 2,
        max_bytes: 20 * 1024 * 1024,
        min_severity: Severity::Debug,
    })
    .map_err(|e| format!("console log: {e}"))?;

    let mut listener = Listener::bind(&socket_path(&spec.server_id)).map_err(|e| format!("socket: {e}"))?;

    let mut cmd = tokio::process::Command::new(&spec.launch.program);
    cmd.args(&spec.launch.args)
        .current_dir(&spec.launch.working_dir)
        .envs(&spec.launch.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false);
    platform::configure_command(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", spec.launch.program.display()))?;
    let pid = child.id().unwrap_or(0);
    let tree = Arc::new(platform::contain(pid).map_err(|e| format!("contain: {e}"))?);

    let (stdin_tx, mut stdin_rx) = mpsc::channel::<String>(64);
    let (events, _) = broadcast::channel(1024);
    let ctx = Ctx {
        spec: Arc::new(spec),
        shared: Arc::new(Mutex::new(Shared {
            status: ServerStatus::Stopped,
            stopping: false,
            backlog: VecDeque::new(),
            backlog_cap: 1,
            pid,
        })),
        events,
        console_log,
        stdin: stdin_tx,
        tree,
    };
    ctx.lock().backlog_cap = ctx.spec.backlog_lines.max(1);
    ctx.transition(LifecycleEvent::StartRequested);

    if let Err(e) = platform::apply_priority(pid, ctx.spec.priority, ctx.spec.affinity.as_deref()) {
        ctx.error("priority", e);
    }

    // stdin writer
    if let Some(mut stdin) = child.stdin.take() {
        tokio::spawn(async move {
            while let Some(line) = stdin_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });
    }
    let readers = [
        child
            .stdout
            .take()
            .map(|s| tokio::spawn(read_output(ctx.clone(), s, Stream::Stdout))),
        child
            .stderr
            .take()
            .map(|s| tokio::spawn(read_output(ctx.clone(), s, Stream::Stderr))),
    ];

    match ctx.spec.readiness.clone() {
        Readiness::ProcessStarted => {
            ctx.transition(LifecycleEvent::Ready);
        }
        Readiness::PortOpen { port, udp } => {
            let c = ctx.clone();
            tokio::spawn(async move { wait_port(c, port, udp).await });
        }
        Readiness::OutputContains { .. } => {}
    }

    // Accept clients until the server exits.
    let accept_ctx = ctx.clone();
    let acceptor = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok(conn) => {
                    tokio::spawn(serve_client(accept_ctx.clone(), conn));
                }
                Err(e) => {
                    accept_ctx.error("ipc_accept", e);
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    });

    let status = child.wait().await.map_err(|e| format!("wait: {e}"))?;
    // Drain remaining output before reporting the exit.
    for r in readers.into_iter().flatten() {
        let _ = tokio::time::timeout(Duration::from_secs(2), r).await;
    }
    let expected = ctx.lock().stopping;
    ctx.transition(LifecycleEvent::Exited { expected });
    ctx.emit(Event::Exited {
        code: status.code(),
        expected,
    });
    // Give connected clients a moment to read the final events.
    tokio::time::sleep(Duration::from_millis(300)).await;
    acceptor.abort();
    Ok(())
}

async fn read_output(ctx: Ctx, pipe: impl AsyncRead + Unpin, stream: Stream) {
    let ready_text = match &ctx.spec.readiness {
        Readiness::OutputContains { text } => Some(text.clone()),
        _ => None,
    };
    let mut reader = BufReader::new(pipe);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                // Servers do not all print UTF-8 (native Windows programs use the OEM code page).
                let line = crate::decode::line(&buf).trim_end_matches(['\r', '\n']).to_string();
                let ready = ready_text.as_deref().is_some_and(|t| line.contains(t));
                ctx.emit(Event::Output { stream, line });
                if ready {
                    ctx.transition(LifecycleEvent::Ready);
                }
            }
        }
    }
}

async fn wait_port(ctx: Ctx, port: u16, udp: bool) {
    // UDP has no handshake to probe; treat as ready once the process is up.
    if udp {
        ctx.transition(LifecycleEvent::Ready);
        return;
    }
    loop {
        if ctx.lock().status != ServerStatus::Starting {
            return;
        }
        if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            ctx.transition(LifecycleEvent::Ready);
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn send(conn: &mut (impl AsyncWriteExt + Unpin), ev: &Event) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(ev).map_err(std::io::Error::other)?;
    line.push(b'\n');
    conn.write_all(&line).await
}

async fn serve_client(ctx: Ctx, conn: Box<dyn Conn>) {
    let (rd, mut wr) = tokio::io::split(conn);
    let mut lines = BufReader::new(rd).lines();

    // The first message must be a compatible Hello.
    let hello = match lines.next_line().await {
        Ok(Some(l)) => serde_json::from_str::<Request>(&l).ok(),
        _ => None,
    };
    match hello {
        Some(Request::Hello { protocol }) if protocol == HOST_PROTOCOL_VERSION => {}
        _ => {
            let ev = Event::Error {
                code: "protocol".into(),
                message: format!("expected hello with protocol {HOST_PROTOCOL_VERSION}"),
            };
            let _ = send(&mut wr, &ev).await;
            return;
        }
    }

    // Subscribe and snapshot under one lock so no event is missed or duplicated.
    let (mut rx, hello, backlog) = {
        let sh = ctx.lock();
        let rx = ctx.events.subscribe();
        let hello = Event::Hello {
            protocol: HOST_PROTOCOL_VERSION,
            server_id: ctx.spec.server_id.clone(),
            pid: sh.pid,
            status: sh.status,
        };
        (rx, hello, sh.backlog.iter().cloned().collect::<Vec<_>>())
    };

    let writer = tokio::spawn(async move {
        if send(&mut wr, &hello).await.is_err() {
            return;
        }
        for ev in &backlog {
            if send(&mut wr, ev).await.is_err() {
                return;
            }
        }
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if send(&mut wr, &ev).await.is_err() {
                        return;
                    }
                }
                // A slow client skipped some lines; keep going.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });

    while let Ok(Some(line)) = lines.next_line().await {
        match serde_json::from_str::<Request>(&line) {
            Ok(Request::Stdin { line }) => {
                if ctx.stdin.send(line).await.is_err() {
                    ctx.error("stdin_closed", "server stdin is closed");
                }
            }
            Ok(Request::Stop) => stop(&ctx).await,
            Ok(Request::Kill) => kill(&ctx).await,
            Ok(Request::Hello { .. }) => {}
            Err(e) => ctx.error("bad_request", e),
        }
    }
    writer.abort();
}

async fn stop(ctx: &Ctx) {
    {
        let mut sh = ctx.lock();
        if sh.stopping || !sh.status.is_active() {
            return;
        }
        sh.stopping = true;
    }
    ctx.transition(LifecycleEvent::StopRequested);
    let strategy = ctx.spec.stop.clone();
    let result = match &strategy {
        StopStrategy::StdinCommand { command, .. } => ctx.stdin.send(command.clone()).await.map_err(|e| e.to_string()),
        StopStrategy::CtrlC { .. } => platform::send_ctrl_c(&ctx.tree).map_err(|e| e.to_string()),
        StopStrategy::Rcon { .. } => Err("RCON stop is not available yet".into()),
    };
    if let Err(e) = result {
        ctx.error("stop_failed", e);
    }
    let c = ctx.clone();
    let timeout = strategy.timeout();
    tokio::spawn(async move {
        tokio::time::sleep(timeout).await;
        if c.lock().status == ServerStatus::Stopping {
            c.emit(Event::StopTimeout {
                waited_secs: timeout.as_secs(),
            });
        }
    });
}

async fn kill(ctx: &Ctx) {
    {
        let mut sh = ctx.lock();
        if !sh.status.is_active() {
            return;
        }
        sh.stopping = true;
    }
    // On Windows this also ends the host (same job), so let clients see why first.
    ctx.emit(Event::Output {
        stream: Stream::Stderr,
        line: "[UGSM] Server process tree terminated by user".into(),
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    if let Err(e) = platform::kill_tree(&ctx.tree) {
        ctx.error("kill_failed", e);
    }
}
