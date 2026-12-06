//! Starting `ugsm-host` and talking to it.

use crate::host_protocol::{Event, HOST_PROTOCOL_VERSION, HostSpec, Request, socket_path};
use std::io;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf};

/// Start a host for `spec`. The host is detached: it keeps running (and keeps
/// the server running) if the app exits. Returns the host's PID.
pub fn spawn_host(host_exe: &Path, spec: &HostSpec, spec_file: &Path) -> io::Result<u32> {
    let json = serde_json::to_vec_pretty(spec).map_err(io::Error::other)?;
    crate::fsutil::write_atomic(spec_file, &json).map_err(io::Error::other)?;
    let mut cmd = std::process::Command::new(host_exe);
    cmd.arg("--spec")
        .arg(spec_file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: the host gets its own hidden console, which the
        // server shares; Ctrl+C sent there never reaches the app.
        // CREATE_BREAKAWAY_FROM_JOB is not used: the app's job (if any) is fine.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    Ok(cmd.spawn()?.id())
}

#[cfg(windows)]
type Stream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type Stream = tokio::net::UnixStream;

pub struct HostConnection {
    lines: Lines<BufReader<ReadHalf<Stream>>>,
    writer: WriteHalf<Stream>,
}

async fn open(server_id: &str) -> io::Result<Stream> {
    let path = socket_path(server_id);
    #[cfg(windows)]
    {
        tokio::net::windows::named_pipe::ClientOptions::new().open(&path)
    }
    #[cfg(unix)]
    {
        tokio::net::UnixStream::connect(&path).await
    }
}

impl HostConnection {
    /// Connect, retrying while the host starts up, and perform the handshake.
    /// Returns the connection and the host's `Hello` event.
    pub async fn connect(server_id: &str, wait: Duration) -> io::Result<(Self, Event)> {
        let deadline = tokio::time::Instant::now() + wait;
        let stream = loop {
            match open(server_id).await {
                Ok(s) => break s,
                Err(e) if tokio::time::Instant::now() >= deadline => return Err(e),
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
        let (rd, writer) = tokio::io::split(stream);
        let mut conn = Self {
            lines: BufReader::new(rd).lines(),
            writer,
        };
        conn.send(&Request::Hello {
            protocol: HOST_PROTOCOL_VERSION,
        })
        .await?;
        match conn.next_event().await? {
            Some(hello @ Event::Hello { .. }) => Ok((conn, hello)),
            Some(Event::Error { code, message }) => Err(io::Error::other(format!("{code}: {message}"))),
            other => Err(io::Error::other(format!("unexpected handshake reply: {other:?}"))),
        }
    }

    pub async fn send(&mut self, req: &Request) -> io::Result<()> {
        let mut line = serde_json::to_vec(req).map_err(io::Error::other)?;
        line.push(b'\n');
        self.writer.write_all(&line).await?;
        self.writer.flush().await
    }

    /// Next event, or `None` when the host closed the connection (it exited).
    pub async fn next_event(&mut self) -> io::Result<Option<Event>> {
        loop {
            match self.lines.next_line().await? {
                None => return Ok(None),
                Some(l) if l.trim().is_empty() => continue,
                Some(l) => return serde_json::from_str(&l).map(Some).map_err(io::Error::other),
            }
        }
    }

    /// Wait for the first event matching `pred`, with a timeout.
    pub async fn wait_for(&mut self, timeout: Duration, mut pred: impl FnMut(&Event) -> bool) -> io::Result<Event> {
        tokio::time::timeout(timeout, async {
            loop {
                match self.next_event().await? {
                    Some(ev) if pred(&ev) => return Ok(ev),
                    Some(_) => continue,
                    None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "host closed the connection")),
                }
            }
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "timed out waiting for host event"))?
    }
}
