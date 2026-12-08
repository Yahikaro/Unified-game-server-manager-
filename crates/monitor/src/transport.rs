//! Line-delimited stream server: a Unix socket (dev/CI) or a named pipe (Windows).

use std::io::{self, Read, Write};

pub type Reader = Box<dyn Read + Send>;
pub type Writer = Box<dyn Write + Send>;

pub enum Bound {
    Listening(Listener),
    /// Another live instance owns the endpoint.
    AlreadyRunning,
}

pub use imp::Listener;

pub fn bind(endpoint: &str) -> io::Result<Bound> {
    imp::bind(endpoint)
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    pub struct Listener {
        inner: UnixListener,
        path: PathBuf,
        ino: u64,
    }

    pub fn bind(endpoint: &str) -> io::Result<Bound> {
        let path = PathBuf::from(endpoint);
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return Ok(Bound::AlreadyRunning);
            }
            // Stale socket from a crashed instance.
            std::fs::remove_file(&path)?;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Bind under a temporary name, restrict, then move into place so the
        // socket is never reachable with wider permissions.
        let mut tmp = path.clone().into_os_string();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let tmp = PathBuf::from(tmp);
        let _ = std::fs::remove_file(&tmp);
        let inner = UnixListener::bind(&tmp)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&tmp, &path)?;
        let ino = std::fs::metadata(&path)?.ino();
        Ok(Bound::Listening(Listener { inner, path, ino }))
    }

    impl Listener {
        pub fn accept(&self) -> io::Result<(Reader, Writer)> {
            let (s, _) = self.inner.accept()?;
            let w = s.try_clone()?;
            Ok((Box::new(s), Box::new(w)))
        }

        /// Remove the socket file if it is still ours.
        pub fn cleanup(&self) {
            if std::fs::metadata(&self.path).is_ok_and(|m| m.ino() == self.ino) {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ptr::{null, null_mut};
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
        INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
        PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::CreateEventW;

    const BUF: u32 = 64 * 1024;

    /// An owned Win32 handle that may move between threads.
    struct Owned(HANDLE);
    // SAFETY: kernel handles are usable from any thread.
    unsafe impl Send for Owned {}
    unsafe impl Sync for Owned {}

    pub struct Listener {
        name: Vec<u16>,
        sa: SECURITY_ATTRIBUTES,
        /// Instance waiting for the next client, so the name always exists.
        pending: Mutex<Option<Owned>>,
    }
    // SAFETY: the security descriptor is immutable and lives for the whole process.
    unsafe impl Send for Listener {}
    unsafe impl Sync for Listener {}

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_error() -> io::Error {
        io::Error::last_os_error()
    }

    pub fn bind(endpoint: &str) -> io::Result<Bound> {
        let sid = ugsm_monitor_proto::endpoint::current_user_id()?;
        let sddl = wide(&format!("D:P(A;;GA;;;{sid})"));
        let mut sd: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: valid NUL-terminated string and out pointer. The descriptor is
        // intentionally never freed: it is needed for every pipe instance.
        if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) }
            == 0
        {
            return Err(last_error());
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let l = Listener {
            name: wide(endpoint),
            sa,
            pending: Mutex::new(None),
        };
        match l.create(true) {
            Ok(h) => {
                *l.pending.lock().expect("pending") = Some(h);
                Ok(Bound::Listening(l))
            }
            Err(e) if matches!(e.raw_os_error(), Some(c) if c as u32 == ERROR_ACCESS_DENIED || c as u32 == ERROR_PIPE_BUSY) => {
                Ok(Bound::AlreadyRunning)
            }
            Err(e) => Err(e),
        }
    }

    impl Listener {
        fn create(&self, first: bool) -> io::Result<Owned> {
            let mut open = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
            if first {
                open |= FILE_FLAG_FIRST_PIPE_INSTANCE;
            }
            // SAFETY: valid name and security attributes.
            let h = unsafe {
                CreateNamedPipeW(
                    self.name.as_ptr(),
                    open,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    BUF,
                    BUF,
                    0,
                    &self.sa,
                )
            };
            if h == INVALID_HANDLE_VALUE {
                return Err(last_error());
            }
            Ok(Owned(h))
        }

        pub fn accept(&self) -> io::Result<(Reader, Writer)> {
            let pending = self.pending.lock().expect("pending").take();
            let h = match pending {
                Some(h) => h,
                None => self.create(false)?,
            };
            let ev = Event::new()?;
            let mut ov = OVERLAPPED {
                hEvent: ev.0,
                ..Default::default()
            };
            // SAFETY: handle and OVERLAPPED stay alive until the operation completes (we wait).
            let ok = unsafe { ConnectNamedPipe(h.0, &mut ov) };
            if ok == 0 {
                let err = last_error();
                match err.raw_os_error().map(|c| c as u32) {
                    Some(ERROR_PIPE_CONNECTED) => {}
                    Some(ERROR_IO_PENDING) => {
                        let mut n = 0u32;
                        // SAFETY: as above; waits for completion.
                        if unsafe { GetOverlappedResult(h.0, &ov, &mut n, 1) } == 0 {
                            let e = last_error();
                            close(h);
                            return Err(e);
                        }
                    }
                    _ => {
                        close(h);
                        return Err(err);
                    }
                }
            }
            // Keep an instance listening before handing this one out.
            if let Ok(next) = self.create(false) {
                *self.pending.lock().expect("pending") = Some(next);
            }
            let pipe = Arc::new(Pipe(h));
            Ok((
                Box::new(PipeIo {
                    pipe: pipe.clone(),
                    ev: Event::new()?,
                }),
                Box::new(PipeIo { pipe, ev: Event::new()? }),
            ))
        }

        pub fn cleanup(&self) {}
    }

    fn close(h: Owned) {
        // SAFETY: we own the handle.
        unsafe { CloseHandle(h.0) };
    }

    struct Event(HANDLE);
    // SAFETY: see `Owned`.
    unsafe impl Send for Event {}

    impl Event {
        fn new() -> io::Result<Self> {
            // SAFETY: manual-reset, unnamed event.
            let h = unsafe { CreateEventW(null(), 1, 0, null()) };
            if h.is_null() { Err(last_error()) } else { Ok(Self(h)) }
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: we own the handle.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// A connected pipe instance. Opened for overlapped I/O so that a pending
    /// read does not block writes from another thread.
    struct Pipe(Owned);

    impl Drop for Pipe {
        fn drop(&mut self) {
            // SAFETY: we own the handle; no I/O is in flight once all `PipeIo` are gone.
            unsafe {
                FlushFileBuffers(self.0.0);
                DisconnectNamedPipe(self.0.0);
                CloseHandle(self.0.0);
            }
        }
    }

    /// Read or write half: each half has its own event so both can run at once.
    struct PipeIo {
        pipe: Arc<Pipe>,
        ev: Event,
    }

    impl PipeIo {
        fn complete(&self, ok: i32, ov: &OVERLAPPED) -> io::Result<usize> {
            if ok == 0 {
                let e = last_error();
                if e.raw_os_error().map(|c| c as u32) != Some(ERROR_IO_PENDING) {
                    return Err(e);
                }
            }
            let mut n = 0u32;
            // SAFETY: `ov` belongs to the operation just started on this handle; wait for it.
            if unsafe { GetOverlappedResult(self.pipe.0.0, ov, &mut n, 1) } == 0 {
                return Err(last_error());
            }
            Ok(n as usize)
        }
    }

    fn broken_is_eof(r: io::Result<usize>) -> io::Result<usize> {
        match r {
            Err(e) if e.raw_os_error().map(|c| c as u32) == Some(ERROR_BROKEN_PIPE) => Ok(0),
            r => r,
        }
    }

    impl Read for PipeIo {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut ov = OVERLAPPED {
                hEvent: self.ev.0,
                ..Default::default()
            };
            let len = buf.len().min(u32::MAX as usize) as u32;
            // SAFETY: buffer and OVERLAPPED outlive the operation (we wait in `complete`).
            let ok = unsafe { ReadFile(self.pipe.0.0, buf.as_mut_ptr(), len, null_mut(), &mut ov) };
            broken_is_eof(self.complete(ok, &ov))
        }
    }

    impl Write for PipeIo {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut ov = OVERLAPPED {
                hEvent: self.ev.0,
                ..Default::default()
            };
            let len = buf.len().min(u32::MAX as usize) as u32;
            // SAFETY: as in `read`.
            let ok = unsafe { WriteFile(self.pipe.0.0, buf.as_ptr(), len, null_mut(), &mut ov) };
            self.complete(ok, &ov)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}
