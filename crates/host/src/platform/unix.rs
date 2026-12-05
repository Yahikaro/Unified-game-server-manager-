//! Unix implementation, used for development and tests. Windows is the product
//! target; see windows.rs for the real containment model.

use super::Conn;
use std::io;
use tokio::net::UnixListener;
use ugsm_core::instance::ProcessPriority;

/// Process tree handle: the child's process group.
pub struct Tree {
    pgid: i32,
}

/// Called before spawning. Children get their own process group so signals
/// reach the whole tree and never the host.
pub fn configure_command(cmd: &mut tokio::process::Command) {
    cmd.process_group(0);
}

pub fn contain(child_pid: u32) -> io::Result<Tree> {
    Ok(Tree { pgid: child_pid as i32 })
}

pub fn send_ctrl_c(tree: &Tree) -> io::Result<()> {
    if unsafe { libc::kill(-tree.pgid, libc::SIGINT) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn kill_tree(tree: &Tree) -> io::Result<()> {
    if unsafe { libc::kill(-tree.pgid, libc::SIGKILL) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn apply_priority(child_pid: u32, priority: ProcessPriority, _affinity: Option<&[u16]>) -> io::Result<()> {
    let nice = match priority {
        ProcessPriority::Idle => 19,
        ProcessPriority::BelowNormal => 5,
        ProcessPriority::Normal => return Ok(()),
        // Raising priority needs privileges on Unix; ignore quietly in dev.
        ProcessPriority::AboveNormal | ProcessPriority::High => return Ok(()),
    };
    unsafe { libc::setpriority(libc::PRIO_PROCESS, child_pid as libc::id_t, nice) };
    Ok(())
}

pub struct Listener {
    inner: UnixListener,
    path: String,
}

impl Listener {
    pub fn bind(path: &str) -> io::Result<Self> {
        let _ = std::fs::remove_file(path);
        let inner = UnixListener::bind(path)?;
        // Owner-only access, matching the Windows pipe ACL.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            inner,
            path: path.to_owned(),
        })
    }

    pub async fn accept(&mut self) -> io::Result<Box<dyn Conn>> {
        let (s, _) = self.inner.accept().await?;
        Ok(Box::new(s))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Nothing to do on Unix: signals go to the child's process group.
pub fn prepare_host() -> io::Result<()> {
    Ok(())
}
