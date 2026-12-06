//! Windows implementation.
//!
//! - The host puts itself into a Job Object with KILL_ON_JOB_CLOSE before
//!   spawning the server, so the server and all its children inherit the job.
//!   If the host dies for any reason, Windows kills the whole tree: no orphans.
//! - The host is a console program started with CREATE_NO_WINDOW, so it owns a
//!   hidden console that the server shares. Ctrl+C is sent to that console;
//!   the host's own handler swallows it, the server receives it and saves.
//! - The IPC pipe is restricted to the owner and SYSTEM.

use super::Conn;
use std::io;
use std::ptr::null_mut;
use std::sync::OnceLock;
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use ugsm_core::instance::ProcessPriority;
use windows_sys::Win32::Foundation::{CloseHandle, FALSE, HANDLE, LocalFree, TRUE};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Console::{CTRL_C_EVENT, GenerateConsoleCtrlEvent, SetConsoleCtrlHandler};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_SET_INFORMATION, SetPriorityClass, SetProcessAffinityMask,
};

/// The job containing the host and the server tree. Lives for the whole host process.
struct Job(HANDLE);
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

static JOB: OnceLock<Job> = OnceLock::new();

pub struct Tree;

unsafe extern "system" fn swallow_ctrl(_ctrl_type: u32) -> i32 {
    // Handled: the host keeps running and reports the server's exit itself.
    TRUE
}

pub fn prepare_host() -> io::Result<()> {
    unsafe {
        // A handler (not NULL) so the "ignore Ctrl+C" flag is not inherited by the server.
        if SetConsoleCtrlHandler(Some(swallow_ctrl), TRUE) == FALSE {
            return Err(io::Error::last_os_error());
        }
        let job = CreateJobObjectW(null_mut(), null_mut());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == FALSE
        {
            let e = io::Error::last_os_error();
            CloseHandle(job);
            return Err(e);
        }
        if AssignProcessToJobObject(job, GetCurrentProcess()) == FALSE {
            let e = io::Error::last_os_error();
            CloseHandle(job);
            return Err(e);
        }
        let _ = JOB.set(Job(job));
    }
    Ok(())
}

pub fn configure_command(_cmd: &mut tokio::process::Command) {
    // Inherit the host's hidden console and job. No CREATE_NEW_PROCESS_GROUP:
    // that would disable Ctrl+C in the server.
}

pub fn contain(_child_pid: u32) -> io::Result<Tree> {
    Ok(Tree)
}

pub fn send_ctrl_c(_tree: &Tree) -> io::Result<()> {
    // Group 0 = every process attached to our console: the server tree and the
    // host, whose handler ignores it.
    if unsafe { GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Kills the server tree. The host is in the same job and dies with it, so the
/// caller must flush any final messages first.
pub fn kill_tree(_tree: &Tree) -> io::Result<()> {
    let job = JOB.get().ok_or_else(|| io::Error::other("job not initialised"))?;
    if unsafe { TerminateJobObject(job.0, 1) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn apply_priority(child_pid: u32, priority: ProcessPriority, affinity: Option<&[u16]>) -> io::Result<()> {
    let class = match priority {
        ProcessPriority::Idle => IDLE_PRIORITY_CLASS,
        ProcessPriority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
        ProcessPriority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        ProcessPriority::High => HIGH_PRIORITY_CLASS,
    };
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, FALSE, child_pid);
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut ok = SetPriorityClass(h, class) != FALSE;
        if let Some(cpus) = affinity {
            // Processor-group aware CPU Sets are a later improvement; masks cover up to 64 CPUs.
            let mask = cpus.iter().filter(|c| **c < 64).fold(0usize, |m, c| m | (1usize << c));
            if mask != 0 {
                ok &= SetProcessAffinityMask(h, mask) != FALSE;
            }
        }
        let e = io::Error::last_os_error();
        CloseHandle(h);
        if ok { Ok(()) } else { Err(e) }
    }
}

/// Security descriptor: full access for the pipe's owner and SYSTEM only.
const PIPE_SDDL: &str = "D:P(A;;GA;;;OW)(A;;GA;;;SY)";

pub struct Listener {
    path: String,
    next: NamedPipeServer,
}

fn create_pipe(path: &str, first: bool) -> io::Result<NamedPipeServer> {
    let sddl: Vec<u16> = PIPE_SDDL.encode_utf16().chain(Some(0)).collect();
    let mut sd = null_mut();
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) == FALSE {
            return Err(io::Error::last_os_error());
        }
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: FALSE,
        };
        let r = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(path, &mut sa as *mut _ as *mut _);
        LocalFree(sd as _);
        r
    }
}

impl Listener {
    pub fn bind(path: &str) -> io::Result<Self> {
        Ok(Self {
            path: path.to_owned(),
            next: create_pipe(path, true)?,
        })
    }

    pub async fn accept(&mut self) -> io::Result<Box<dyn Conn>> {
        self.next.connect().await?;
        let connected = std::mem::replace(&mut self.next, create_pipe(&self.path, false)?);
        Ok(Box::new(connected))
    }
}
