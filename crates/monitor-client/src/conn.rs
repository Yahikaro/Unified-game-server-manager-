//! Blocking JSON-RPC client for protocol v1.
//!
//! One reader thread per connection parses incoming lines: responses are
//! routed to the waiting caller by id, `metrics` notifications go to the
//! event channel (see [`Client::take_events`]).

use crate::{Error, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;
use ugsm_monitor_proto::{
    HelloParams, HelloResult, HistoryQuery, HistoryResult, Message, ModuleConfig, PROTOCOL_VERSION, Request, Response, Snapshot,
    SubscribeParams, SubscribeResult, UnwatchParams, WatchParams, WatchResult, WatchedProcess, code, is_compatible, method,
};

/// How long a call waits for its response.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// A single incoming line larger than this means a broken peer.
const MAX_LINE: usize = 16 * 1024 * 1024;

/// Something the module sent without being asked.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Metrics(Box<Snapshot>),
    /// The connection is gone (the module exited or broke the protocol).
    /// Not sent when the client itself closed the connection.
    Disconnected(String),
}

#[derive(Default)]
struct Pending {
    waiters: HashMap<u64, Sender<Response>>,
    /// Set once the reader has stopped; the reason.
    closed: Option<String>,
}

pub struct Client {
    transport: Arc<transport::Transport>,
    pending: Arc<Mutex<Pending>>,
    writer: Mutex<()>,
    next_id: AtomicU64,
    timeout: Duration,
    hello: OnceLock<HelloResult>,
    events: Mutex<Option<Receiver<Event>>>,
    closing: Arc<AtomicBool>,
    reader: Mutex<Option<JoinHandle<()>>>,
}

impl Client {
    /// Opens the endpoint. Call [`Client::hello`] next.
    pub fn connect(endpoint: &str) -> Result<Self> {
        let transport = Arc::new(transport::Transport::connect(endpoint)?);
        let pending = Arc::new(Mutex::new(Pending::default()));
        let closing = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let reader = {
            let transport = transport.clone();
            let pending = pending.clone();
            let closing = closing.clone();
            std::thread::Builder::new()
                .name("ugsm-monitor-reader".into())
                .spawn(move || read_loop(&transport, &pending, &closing, tx))?
        };
        Ok(Self {
            transport,
            pending,
            writer: Mutex::new(()),
            next_id: AtomicU64::new(1),
            timeout: CALL_TIMEOUT,
            hello: OnceLock::new(),
            events: Mutex::new(Some(rx)),
            closing,
            reader: Mutex::new(Some(reader)),
        })
    }

    /// [`Client::connect`] followed by [`Client::hello`].
    pub fn connect_and_hello(endpoint: &str, client_name: &str) -> Result<Self> {
        let c = Self::connect(endpoint)?;
        c.hello(client_name)?;
        Ok(c)
    }

    /// Notifications and the disconnect event. Can be taken once; until then
    /// they are buffered.
    pub fn take_events(&self) -> Option<Receiver<Event>> {
        self.events.lock().unwrap().take()
    }

    /// Handshake. Fails with [`Error::Incompatible`] if the module does not
    /// speak our major version.
    pub fn hello(&self, client_name: &str) -> Result<HelloResult> {
        let params = HelloParams {
            client: client_name.to_owned(),
            protocol: vec![PROTOCOL_VERSION.to_owned()],
        };
        let r: HelloResult = match self.call(method::HELLO, Some(params)) {
            Err(Error::Rpc { code, message }) if code == code::UNSUPPORTED_PROTOCOL => return Err(Error::Incompatible(message)),
            other => other?,
        };
        if !is_compatible(&r.protocol) {
            return Err(Error::Incompatible(r.protocol));
        }
        let _ = self.hello.set(r.clone());
        Ok(r)
    }

    /// Result of the successful handshake, if any.
    pub fn hello_result(&self) -> Option<&HelloResult> {
        self.hello.get()
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.call(method::SYSTEM_SNAPSHOT, None::<()>)
    }

    pub fn watch(&self, processes: &[WatchedProcess]) -> Result<WatchResult> {
        let p = WatchParams {
            processes: processes.to_vec(),
        };
        self.call(method::PROCESS_WATCH, Some(p))
    }

    pub fn unwatch(&self, pids: &[u32]) -> Result<WatchResult> {
        self.call(method::PROCESS_UNWATCH, Some(UnwatchParams { pids: pids.to_vec() }))
    }

    pub fn history(&self, query: &HistoryQuery) -> Result<HistoryResult> {
        self.call(method::HISTORY_QUERY, Some(query))
    }

    pub fn subscribe(&self, interval_ms: u32) -> Result<SubscribeResult> {
        self.call(method::SUBSCRIBE, Some(SubscribeParams { interval_ms }))
    }

    pub fn unsubscribe(&self) -> Result<()> {
        self.call::<_, Value>(method::UNSUBSCRIBE, None::<()>).map(drop)
    }

    /// Changes the given settings; returns the effective set. An all-`None`
    /// config just reads the settings.
    pub fn configure(&self, config: &ModuleConfig) -> Result<ModuleConfig> {
        self.call(method::MODULE_CONFIGURE, Some(config))
    }

    /// Asks the module to exit now.
    pub fn shutdown(&self) -> Result<()> {
        self.call::<_, Value>(method::MODULE_SHUTDOWN, None::<()>).map(drop)
    }

    /// `None` while connected, otherwise why the connection ended.
    pub fn disconnect_reason(&self) -> Option<String> {
        self.pending.lock().unwrap().closed.clone()
    }

    pub fn is_connected(&self) -> bool {
        self.disconnect_reason().is_none()
    }

    /// Generic call. `R = Value` accepts any result.
    pub fn call<P: Serialize, R: DeserializeOwned>(&self, method: &str, params: Option<P>) -> Result<R> {
        let params = params
            .map(|p| serde_json::to_value(p).map_err(|e| Error::Protocol(e.to_string())))
            .transpose()?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        {
            let mut p = self.pending.lock().unwrap();
            if let Some(reason) = &p.closed {
                return Err(Error::Disconnected(reason.clone()));
            }
            p.waiters.insert(id, tx);
        }
        let mut line = serde_json::to_vec(&Request::new(id, method, params)).map_err(|e| Error::Protocol(e.to_string()))?;
        line.push(b'\n');
        let written = {
            let _guard = self.writer.lock().unwrap();
            self.transport.write_all(&line)
        };
        if let Err(e) = written {
            self.pending.lock().unwrap().waiters.remove(&id);
            return Err(Error::Disconnected(e.to_string()));
        }
        let resp = match rx.recv_timeout(self.timeout) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => {
                self.pending.lock().unwrap().waiters.remove(&id);
                return Err(Error::Timeout(self.timeout.as_secs()));
            }
            Err(RecvTimeoutError::Disconnected) => {
                let reason = self.disconnect_reason().unwrap_or_else(|| "closed".into());
                return Err(Error::Disconnected(reason));
            }
        };
        if let Some(e) = resp.error {
            return Err(Error::Rpc {
                code: e.code,
                message: e.message,
            });
        }
        serde_json::from_value(resp.result.unwrap_or(Value::Null)).map_err(|e| Error::Protocol(format!("{method}: {e}")))
    }

    /// Closes the connection and waits (briefly) for the reader thread.
    pub fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        let Some(reader) = self.reader.lock().unwrap().take() else {
            return;
        };
        // The reader may be about to block; repeat until it notices.
        for _ in 0..100 {
            self.transport.close(&reader);
            if reader.is_finished() {
                let _ = reader.join();
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("hello", &self.hello.get())
            .field("disconnected", &self.disconnect_reason())
            .finish_non_exhaustive()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.close();
    }
}

fn read_loop(transport: &transport::Transport, pending: &Mutex<Pending>, closing: &AtomicBool, events: Sender<Event>) {
    let mut reader = BufReader::new(transport.reader());
    let mut line = Vec::new();
    let reason = loop {
        line.clear();
        if closing.load(Ordering::SeqCst) {
            break "closed by client".to_owned();
        }
        match (&mut reader).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
            Ok(0) => break "the module closed the connection".to_owned(),
            Ok(_) if line.len() > MAX_LINE => break "message too large".to_owned(),
            Ok(_) => {}
            Err(e) => break e.to_string(),
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        if text.is_empty() {
            continue;
        }
        match serde_json::from_slice::<Message>(text) {
            Ok(Message::Response(r)) => {
                let Some(id) = r.id else { continue };
                let waiter = pending.lock().unwrap().waiters.remove(&id);
                if let Some(w) = waiter {
                    let _ = w.send(r);
                }
            }
            Ok(Message::Request(r)) if r.id.is_none() && r.method == method::METRICS => {
                // A notification we cannot parse is skipped, not fatal.
                if let Some(s) = r.params.and_then(|p| serde_json::from_value::<Snapshot>(p).ok()) {
                    let _ = events.send(Event::Metrics(Box::new(s)));
                }
            }
            // Unknown notifications are ignored (a minor bump may add some).
            Ok(Message::Request(_)) => {}
            Err(e) => break format!("invalid message from the module: {e}"),
        }
    };
    {
        let mut p = pending.lock().unwrap();
        p.closed = Some(reason.clone());
        // Dropping the senders wakes every waiting caller.
        p.waiters.clear();
    }
    if !closing.load(Ordering::SeqCst) {
        let _ = events.send(Event::Disconnected(reason));
    }
}

#[cfg(unix)]
mod transport {
    use std::io::{self, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use std::thread::JoinHandle;

    pub struct Transport {
        stream: UnixStream,
    }

    impl Transport {
        pub fn connect(endpoint: &str) -> io::Result<Self> {
            Ok(Self {
                stream: UnixStream::connect(endpoint)?,
            })
        }

        pub fn reader(&self) -> impl io::Read + use<> {
            // A failed clone yields a reader that reports the error at once.
            Reader(self.stream.try_clone())
        }

        pub fn write_all(&self, buf: &[u8]) -> io::Result<()> {
            (&self.stream).write_all(buf)
        }

        pub fn close(&self, _reader: &JoinHandle<()>) {
            let _ = self.stream.shutdown(Shutdown::Both);
        }
    }

    struct Reader(io::Result<UnixStream>);

    impl io::Read for Reader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match &mut self.0 {
                Ok(s) => s.read(buf),
                Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
            }
        }
    }
}

#[cfg(windows)]
mod transport {
    //! Byte-mode named pipe opened for overlapped I/O, so a blocked read in
    //! the reader thread does not block writes and can be cancelled.

    use std::fs::OpenOptions;
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, OwnedHandle};
    use std::sync::Arc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED,
        GetLastError, HANDLE,
    };
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, WriteFile};
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
    use windows_sys::Win32::System::Threading::CreateEventW;

    pub struct Transport {
        pipe: Arc<OwnedHandle>,
    }

    impl Transport {
        pub fn connect(endpoint: &str) -> io::Result<Self> {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .custom_flags(FILE_FLAG_OVERLAPPED)
                    .open(endpoint)
                {
                    Ok(f) => {
                        return Ok(Self {
                            pipe: Arc::new(OwnedHandle::from(f)),
                        });
                    }
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < deadline => {
                        let wide: Vec<u16> = endpoint.encode_utf16().chain(Some(0)).collect();
                        // SAFETY: NUL-terminated wide string that outlives the call.
                        unsafe { WaitNamedPipeW(wide.as_ptr(), 500) };
                    }
                    Err(e) => return Err(e),
                }
            }
        }

        pub fn reader(&self) -> impl io::Read + use<> {
            Reader(self.pipe.clone())
        }

        pub fn write_all(&self, mut buf: &[u8]) -> io::Result<()> {
            while !buf.is_empty() {
                let n = overlapped_io(handle(&self.pipe), buf.as_ptr().cast_mut(), buf.len(), false)?;
                if n == 0 {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                buf = &buf[n..];
            }
            Ok(())
        }

        pub fn close(&self, _reader: &JoinHandle<()>) {
            // SAFETY: valid handle; cancels pending I/O of every thread on it.
            unsafe { CancelIoEx(handle(&self.pipe), std::ptr::null()) };
        }
    }

    fn handle(h: &OwnedHandle) -> HANDLE {
        h.as_raw_handle() as HANDLE
    }

    struct Reader(Arc<OwnedHandle>);

    impl io::Read for Reader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            match overlapped_io(handle(&self.0), buf.as_mut_ptr(), buf.len(), true) {
                Err(e)
                    if [ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED, ERROR_OPERATION_ABORTED]
                        .iter()
                        .any(|c| e.raw_os_error() == Some(*c as i32)) =>
                {
                    Ok(0)
                }
                r => r,
            }
        }
    }

    /// One overlapped ReadFile/WriteFile, waited for synchronously.
    fn overlapped_io(h: HANDLE, buf: *mut u8, len: usize, read: bool) -> io::Result<usize> {
        let len = u32::try_from(len).unwrap_or(u32::MAX);
        // SAFETY: the event and OVERLAPPED live until GetOverlappedResult
        // returns (bWait = TRUE), so the kernel never sees freed memory.
        unsafe {
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if event.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut ov: OVERLAPPED = std::mem::zeroed();
            ov.hEvent = event;
            let ok = if read {
                ReadFile(h, buf, len, std::ptr::null_mut(), &mut ov)
            } else {
                WriteFile(h, buf, len, std::ptr::null_mut(), &mut ov)
            };
            let mut result = Ok(());
            if ok == 0 {
                let e = GetLastError();
                if e != ERROR_IO_PENDING {
                    result = Err(io::Error::from_raw_os_error(e as i32));
                }
            }
            let mut n = 0u32;
            if result.is_ok() && GetOverlappedResult(h, &ov, &mut n, 1) == 0 {
                result = Err(io::Error::last_os_error());
            }
            CloseHandle(event);
            result.map(|()| n as usize)
        }
    }
}
