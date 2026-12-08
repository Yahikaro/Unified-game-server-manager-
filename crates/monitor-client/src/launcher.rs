//! Starting the installed module on demand and connecting to it.

use crate::{Client, Error, Result, Store};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a freshly started module gets to open its endpoint.
const START_TIMEOUT: Duration = Duration::from_secs(4);
/// How long a module gets to go away after `module.shutdown`.
const STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// Connects to a module that is already running. `Ok(None)` if nothing
/// listens on `endpoint`. Never starts anything.
pub fn connect_existing(endpoint: &str, client_name: &str) -> Result<Option<Client>> {
    match Client::connect(endpoint) {
        Ok(c) => {
            c.hello(client_name)?;
            Ok(Some(c))
        }
        Err(_) => Ok(None),
    }
}

/// Connects to the running module, or starts the installed one first.
pub fn ensure_running(store: &Store, endpoint: &str, client_name: &str) -> Result<Client> {
    if let Some(c) = connect_existing(endpoint, client_name)? {
        return Ok(c);
    }
    let installed = store.current()?.ok_or(Error::NotInstalled)?;
    start_and_connect(&installed.exe, &store.data_dir(), endpoint, client_name)
}

/// Starts `exe` detached and connects once its endpoint is up.
pub fn start_and_connect(exe: &Path, data_dir: &Path, endpoint: &str, client_name: &str) -> Result<Client> {
    let mut cmd = Command::new(exe);
    cmd.arg("--data-dir")
        .arg(data_dir)
        .arg("--endpoint")
        .arg(endpoint)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| Error::StartFailed(format!("{}: {e}", exe.display())))?;

    let deadline = Instant::now() + START_TIMEOUT;
    let mut delay = Duration::from_millis(25);
    let mut exited = None;
    let result = loop {
        match Client::connect(endpoint) {
            Ok(c) => break c.hello(client_name).map(|_| c),
            Err(e) => {
                // A second instance exits 0 when another one owns the
                // endpoint, so an exit alone is not a failure: keep trying.
                if exited.is_none()
                    && let Ok(Some(status)) = child.try_wait()
                {
                    exited = Some(status);
                }
                if Instant::now() >= deadline {
                    let why = match exited {
                        Some(s) => format!("the module exited ({s}); last connect error: {e}"),
                        None => format!("no endpoint after {} s: {e}", START_TIMEOUT.as_secs()),
                    };
                    break Err(Error::StartFailed(why));
                }
            }
        }
        std::thread::sleep(delay);
        delay = (delay * 2).min(Duration::from_millis(400));
    };
    release_child(child);
    result
}

/// Asks the running module (if any) to exit and waits until its endpoint is
/// gone. Uses `existing` if given, else connects. A module that cannot be
/// handshaken with (wrong major) is still asked to shut down.
pub fn stop_running(endpoint: &str, client_name: &str, existing: Option<&Client>) -> Result<()> {
    let own;
    let client = match existing {
        Some(c) => c,
        None => match Client::connect(endpoint) {
            Ok(c) => {
                own = c;
                // `module.shutdown` needs a hello first; ignore an incompatible answer.
                let _ = own.hello(client_name);
                &own
            }
            Err(_) => return Ok(()),
        },
    };
    let _ = client.shutdown();
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        match Client::connect(endpoint) {
            Err(_) => return Ok(()),
            Ok(probe) => drop(probe),
        }
        if Instant::now() >= deadline {
            return Err(Error::Busy("the monitoring module did not stop".into()));
        }
    }
}

#[cfg(windows)]
fn detach(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Own process group: Ctrl+C in a dev terminal does not reach it.
    cmd.process_group(0);
}

/// Lets the module outlive our handle. Dropping a `Child` never kills it;
/// on Unix a thread reaps it so it does not linger as a zombie.
fn release_child(child: std::process::Child) {
    #[cfg(unix)]
    {
        let mut child = child;
        let _ = std::thread::Builder::new()
            .name("ugsm-monitor-reaper".into())
            .spawn(move || child.wait());
    }
    #[cfg(not(unix))]
    drop(child);
}
