//! Where the module listens. Both sides compute the same address.

use std::io;

/// Identifier of the current OS user that goes into the endpoint name.
/// Windows: the string SID (`S-1-5-21-…`). Unix: the numeric uid.
pub fn current_user_id() -> io::Result<String> {
    imp::current_user_id()
}

/// Full address of the module endpoint for the current user.
/// Windows: `\\.\pipe\ugsm-monitor-v1-<SID>`. Unix: a socket in
/// `$XDG_RUNTIME_DIR` (or the temp dir).
pub fn default_endpoint() -> io::Result<String> {
    let name = crate::endpoint_name(&current_user_id()?);
    if cfg!(windows) {
        Ok(name)
    } else {
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        Ok(dir.join(name).to_string_lossy().into_owned())
    }
}

#[cfg(unix)]
mod imp {
    use std::io;
    use std::os::unix::fs::MetadataExt;

    pub fn current_user_id() -> io::Result<String> {
        // The owner of a file we just created is the effective user.
        let probe = std::env::temp_dir().join(format!("ugsm-uid-probe-{}", std::process::id()));
        std::fs::write(&probe, b"")?;
        let uid = std::fs::metadata(&probe)?.uid();
        let _ = std::fs::remove_file(&probe);
        Ok(uid.to_string())
    }
}

#[cfg(windows)]
mod imp {
    use std::io;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    pub fn current_user_id() -> io::Result<String> {
        // SAFETY: plain Win32 calls with buffers we own; handles closed below.
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut len = 0u32;
            GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
            let mut buf = vec![0u8; len as usize];
            let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
            CloseHandle(token);
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut wide: *mut u16 = null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut wide) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut n = 0;
            while *wide.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(wide, n));
            LocalFree(wide.cast());
            Ok(s)
        }
    }
}
