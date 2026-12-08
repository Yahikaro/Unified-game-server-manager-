//! Keeps helper processes (SteamCMD) from outliving UGSM.
//!
//! Windows: children are put into one Job Object with KILL_ON_JOB_CLOSE that
//! lives as long as UGSM, so they die when UGSM exits, crashes or is killed.
//! (Game servers are NOT put there: they run under their own `ugsm-host` and
//! must survive UGSM.) Other systems: no-op, `kill_on_drop` still applies.

#[cfg(windows)]
mod imp {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    struct Job(HANDLE);
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}
    static JOB: OnceLock<Option<Job>> = OnceLock::new();

    fn job() -> Option<&'static Job> {
        JOB.get_or_init(|| unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            (ok != 0).then_some(Job(job))
        })
        .as_ref()
    }

    pub fn contain(child: &tokio::process::Child) {
        if let (Some(job), Some(h)) = (job(), child.raw_handle()) {
            unsafe {
                AssignProcessToJobObject(job.0, h as HANDLE);
            }
        }
    }

    pub fn kill_tree(pid: Option<u32>) {
        use std::os::windows::process::CommandExt;
        if let Some(pid) = pid {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(0x0800_0000)
                .output();
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn contain(_child: &tokio::process::Child) {}
    pub fn kill_tree(_pid: Option<u32>) {}
}

pub use imp::{contain, kill_tree};
