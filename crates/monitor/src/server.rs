//! Shared state, JSON-RPC dispatch per connection and the sampling loop.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use ugsm_monitor_proto::{
    Capability, HelloParams, HelloResult, HistoryQuery, MIN_INTERVAL_MS, ModuleConfig, PROTOCOL_VERSION, Request, Response,
    RpcError, Snapshot, SubscribeParams, SubscribeResult, UnwatchParams, WatchParams, WatchResult, WatchedProcess, code,
    is_compatible, method,
};

use crate::config::Config;
use crate::history::{self, History};
use crate::sampler::{self, Sampler};
use crate::transport::{Reader, Writer};

/// Sampling period while only background history is on.
pub const BACKGROUND_INTERVAL: Duration = Duration::from_secs(10);
/// A snapshot younger than this is served as is by `system.snapshot`.
const FRESH: Duration = Duration::from_millis(1000);
/// Longest accepted request line.
const MAX_LINE: usize = 1024 * 1024;
/// Queued outgoing messages per connection; notifications are dropped when full.
const QUEUE: usize = 32;
const MAX_INTERVAL_MS: u32 = 3_600_000;

pub struct Subscriber {
    interval: Duration,
    last_sent: Option<Instant>,
    tx: SyncSender<String>,
}

pub struct State {
    pub watched: BTreeMap<u32, WatchedProcess>,
    pub subscribers: HashMap<u64, Subscriber>,
    pub config: Config,
    pub connections: usize,
    pub idle_since: Instant,
    pub latest: Option<(Instant, Arc<Snapshot>)>,
    /// Incremented after every sample.
    pub sample_gen: u64,
    /// A `system.snapshot` caller wants a sample newer than this generation.
    pub wanted_gen: u64,
    pub shutdown: bool,
}

pub struct Shared {
    pub state: Mutex<State>,
    /// Wakes the sampler (subscriptions, config, snapshot requests, shutdown).
    pub wake_sampler: Condvar,
    /// Signals a new sample (`system.snapshot` waiters).
    pub sampled: Condvar,
    /// Wakes the main thread (shutdown, connection changes).
    pub wake_main: Condvar,
    pub history: Mutex<History>,
    pub capabilities: Vec<Capability>,
    pub data_dir: PathBuf,
    next_conn: AtomicU64,
}

impl Shared {
    pub fn new(data_dir: PathBuf, config: Config, history: History, capabilities: Vec<Capability>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                watched: BTreeMap::new(),
                subscribers: HashMap::new(),
                config,
                connections: 0,
                idle_since: Instant::now(),
                latest: None,
                sample_gen: 0,
                wanted_gen: 0,
                shutdown: false,
            }),
            wake_sampler: Condvar::new(),
            sampled: Condvar::new(),
            wake_main: Condvar::new(),
            history: Mutex::new(history),
            capabilities,
            data_dir,
            next_conn: AtomicU64::new(1),
        })
    }

    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn history_path(&self) -> PathBuf {
        self.data_dir.join("history.bin")
    }

    /// Trim to the configured cap and write `history.bin` if anything changed.
    pub fn save_history(&self) {
        let max_mb = self.lock().config.history_max_mb;
        let data = {
            let mut h = self.history.lock().unwrap_or_else(|e| e.into_inner());
            if !h.dirty {
                return;
            }
            let dropped = h.trim_to(max_mb as usize * 1024 * 1024);
            if dropped > 0 {
                crate::log_info!("history trimmed by {dropped} records to fit {max_mb} MB");
            }
            h.dirty = false;
            h.encode()
        };
        if let Err(e) = history::write_file(&self.history_path(), &data) {
            crate::log_warn!("cannot write history: {e}");
        }
    }

    pub fn request_shutdown(&self) {
        self.lock().shutdown = true;
        self.wake_sampler.notify_all();
        self.wake_main.notify_all();
    }
}

// ---------- sampling loop ----------

/// Interval the sampler should run at, or `None` to stay idle.
fn tick(st: &State) -> Option<Duration> {
    let sub = st.subscribers.values().map(|s| s.interval).min();
    match sub {
        Some(i) => Some(i),
        None if st.config.background_history => Some(BACKGROUND_INTERVAL),
        None => None,
    }
}

pub fn run_sampler(shared: Arc<Shared>, mut sampler: Sampler) {
    let mut last: Option<Instant> = None;
    loop {
        let watched = {
            let mut st = shared.lock();
            loop {
                if st.shutdown {
                    return;
                }
                let requested = st.wanted_gen > st.sample_gen;
                let due = match (tick(&st), last) {
                    (Some(_), None) => Some(Duration::ZERO),
                    (Some(t), Some(l)) => Some(t.saturating_sub(l.elapsed())),
                    (None, _) => None,
                };
                if requested || due == Some(Duration::ZERO) {
                    break;
                }
                st = match due {
                    Some(d) => shared.wake_sampler.wait_timeout(st, d).unwrap_or_else(|e| e.into_inner()).0,
                    None => shared.wake_sampler.wait(st).unwrap_or_else(|e| e.into_inner()),
                };
            }
            st.watched.clone()
        };

        let started = Instant::now();
        let snap = Arc::new(sampler.sample(&watched));
        last = Some(started);
        let values = sampler::history_values(&snap);
        shared
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(snap.ts_ms, &values);

        let line = notification_line(&snap);
        let mut st = shared.lock();
        st.sample_gen += 1;
        st.latest = Some((started, snap));
        shared.sampled.notify_all();
        let now = Instant::now();
        st.subscribers.retain(|_, s| {
            // Small slack so a subscriber at the sampling interval gets every sample.
            let due = s
                .last_sent
                .is_none_or(|t| now.duration_since(t) + Duration::from_millis(250) >= s.interval);
            if !due {
                return true;
            }
            s.last_sent = Some(now);
            match s.tx.try_send(line.clone()) {
                Ok(()) | Err(TrySendError::Full(_)) => true,
                Err(TrySendError::Disconnected(_)) => false,
            }
        });
    }
}

fn notification_line(snap: &Snapshot) -> String {
    let req = Request::notification(method::METRICS, Some(serde_json::to_value(snap).unwrap_or(Value::Null)));
    serde_json::to_string(&req).unwrap_or_default()
}

/// Latest snapshot if fresh, else ask the sampler for a new one and wait.
fn snapshot(shared: &Shared) -> Result<Arc<Snapshot>, RpcError> {
    let mut st = shared.lock();
    if let Some((at, s)) = &st.latest
        && at.elapsed() < FRESH
    {
        return Ok(s.clone());
    }
    let target = st.sample_gen + 1;
    st.wanted_gen = st.wanted_gen.max(target);
    shared.wake_sampler.notify_all();
    let deadline = Instant::now() + Duration::from_secs(10);
    while st.sample_gen < target {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(RpcError::new(code::INTERNAL, "sampler did not respond"));
        }
        st = shared.sampled.wait_timeout(st, left).unwrap_or_else(|e| e.into_inner()).0;
    }
    st.latest
        .as_ref()
        .map(|(_, s)| s.clone())
        .ok_or_else(|| RpcError::new(code::INTERNAL, "no sample"))
}

// ---------- connections ----------

struct Conn {
    id: u64,
    hello: bool,
    tx: SyncSender<String>,
}

pub fn handle_connection(shared: Arc<Shared>, reader: Reader, writer: Writer) {
    let id = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    {
        let mut st = shared.lock();
        st.connections += 1;
    }
    shared.wake_main.notify_all();

    let (tx, rx) = mpsc::sync_channel::<String>(QUEUE);
    let writer_thread = std::thread::Builder::new()
        .name(format!("conn-{id}-writer"))
        .spawn(move || write_loop(writer, rx));

    let mut conn = Conn { id, hello: false, tx };
    let mut reader = BufReader::with_capacity(8 * 1024, reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match (&mut reader).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if buf.len() > MAX_LINE && buf.last() != Some(&b'\n') {
            let _ = conn.tx.send(response_line(&Response::err(
                None,
                RpcError::new(code::INVALID_REQUEST, "line too long"),
            )));
            break;
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (resp, exit) = handle_line(&shared, &mut conn, line);
        if let Some(r) = resp
            && conn.tx.send(response_line(&r)).is_err()
        {
            break;
        }
        if exit {
            // Let the writer flush the reply, then stop the process.
            shared.lock().subscribers.remove(&conn.id);
            drop(conn.tx);
            if let Ok(t) = writer_thread {
                let _ = t.join();
            }
            shared.request_shutdown();
            return;
        }
    }

    {
        let mut st = shared.lock();
        st.subscribers.remove(&conn.id);
        st.connections -= 1;
        st.idle_since = Instant::now();
    }
    drop(conn.tx);
    shared.wake_sampler.notify_all();
    shared.wake_main.notify_all();
    if let Ok(t) = writer_thread {
        let _ = t.join();
    }
}

fn write_loop(mut w: Writer, rx: Receiver<String>) {
    for mut line in rx {
        line.push('\n');
        if w.write_all(line.as_bytes()).and_then(|_| w.flush()).is_err() {
            break;
        }
    }
}

fn response_line(r: &Response) -> String {
    serde_json::to_string(r).unwrap_or_default()
}

/// Returns the response (none for notifications) and whether the process should exit.
fn handle_line(shared: &Shared, conn: &mut Conn, line: &str) -> (Option<Response>, bool) {
    let value: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return (
                Some(Response::err(
                    None,
                    RpcError::new(code::PARSE_ERROR, format!("parse error: {e}")),
                )),
                false,
            );
        }
    };
    let raw_id = value.get("id").and_then(Value::as_u64);
    let req: Request = match serde_json::from_value(value) {
        Ok(r) => r,
        Err(e) => {
            return (
                Some(Response::err(
                    raw_id,
                    RpcError::new(code::INVALID_REQUEST, format!("invalid request: {e}")),
                )),
                false,
            );
        }
    };
    if req.jsonrpc != ugsm_monitor_proto::JSONRPC {
        return (
            Some(Response::err(
                req.id,
                RpcError::new(code::INVALID_REQUEST, "jsonrpc must be \"2.0\""),
            )),
            false,
        );
    }
    let shutdown = req.method == method::MODULE_SHUTDOWN && conn.hello;
    let result = dispatch(shared, conn, &req);
    let resp = req.id.map(|id| match result {
        Ok(v) => Response::ok(Some(id), v),
        Err(e) => Response::err(Some(id), e),
    });
    (resp, shutdown)
}

fn params<T: DeserializeOwned>(req: &Request) -> Result<T, RpcError> {
    let v = req.params.clone().unwrap_or(Value::Null);
    serde_json::from_value(v).map_err(|e| RpcError::new(code::INVALID_PARAMS, format!("invalid params: {e}")))
}

fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, RpcError> {
    serde_json::to_value(v).map_err(|e| RpcError::new(code::INTERNAL, e.to_string()))
}

fn dispatch(shared: &Shared, conn: &mut Conn, req: &Request) -> Result<Value, RpcError> {
    if req.method == method::HELLO {
        let p: HelloParams = params(req)?;
        if !p.protocol.iter().any(|v| is_compatible(v)) {
            let mut e = RpcError::new(code::UNSUPPORTED_PROTOCOL, "no common protocol version");
            e.data = Some(json!({ "supported": [PROTOCOL_VERSION] }));
            return Err(e);
        }
        conn.hello = true;
        crate::log_info!("connection {}: hello from {}", conn.id, p.client);
        return to_value(&HelloResult {
            module: format!("ugsm-monitor/{}", env!("CARGO_PKG_VERSION")),
            protocol: PROTOCOL_VERSION.into(),
            capabilities: shared.capabilities.clone(),
        });
    }
    if !conn.hello {
        return Err(RpcError::new(code::HELLO_REQUIRED, "call hello first"));
    }
    match req.method.as_str() {
        method::SYSTEM_SNAPSHOT => to_value(&*snapshot(shared)?),
        method::PROCESS_WATCH => {
            let p: WatchParams = params(req)?;
            let mut st = shared.lock();
            for w in p.processes {
                st.watched.insert(w.pid, w);
            }
            let watched = st.watched.keys().copied().collect();
            to_value(&WatchResult { watched })
        }
        method::PROCESS_UNWATCH => {
            let p: UnwatchParams = params(req)?;
            let mut st = shared.lock();
            for pid in p.pids {
                st.watched.remove(&pid);
            }
            let watched = st.watched.keys().copied().collect();
            to_value(&WatchResult { watched })
        }
        method::HISTORY_QUERY => {
            let q: HistoryQuery = params(req)?;
            let h = shared.history.lock().unwrap_or_else(|e| e.into_inner());
            let r = h
                .query(&q, sampler::now_ms())
                .map_err(|e| RpcError::new(code::INVALID_PARAMS, e))?;
            to_value(&r)
        }
        method::SUBSCRIBE => {
            let p: SubscribeParams = params(req)?;
            let interval_ms = p.interval_ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
            shared.lock().subscribers.insert(
                conn.id,
                Subscriber {
                    interval: Duration::from_millis(interval_ms.into()),
                    last_sent: None,
                    tx: conn.tx.clone(),
                },
            );
            shared.wake_sampler.notify_all();
            to_value(&SubscribeResult { interval_ms })
        }
        method::UNSUBSCRIBE => {
            shared.lock().subscribers.remove(&conn.id);
            shared.wake_sampler.notify_all();
            Ok(Value::Null)
        }
        method::MODULE_CONFIGURE => {
            let p: ModuleConfig = params(req)?;
            let cfg = {
                let mut st = shared.lock();
                let mut cfg = st.config;
                cfg.apply(&p).map_err(|e| RpcError::new(code::INVALID_PARAMS, e))?;
                cfg.save(&shared.data_dir)
                    .map_err(|e| RpcError::new(code::INTERNAL, format!("cannot save config: {e}")))?;
                st.config = cfg;
                cfg
            };
            shared.wake_sampler.notify_all();
            shared.wake_main.notify_all();
            to_value(&cfg.to_proto())
        }
        method::MODULE_SHUTDOWN => {
            crate::log_info!("connection {}: shutdown requested", conn.id);
            Ok(Value::Null)
        }
        other => Err(RpcError::new(code::METHOD_NOT_FOUND, format!("unknown method: {other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Arc<Shared>, Conn, Receiver<String>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::new(
            dir.path().to_path_buf(),
            Config::default(),
            History::new(),
            vec![Capability::System],
        );
        let (tx, rx) = mpsc::sync_channel(4);
        (shared, Conn { id: 1, hello: false, tx }, rx, dir)
    }

    fn call(shared: &Shared, conn: &mut Conn, line: &str) -> Response {
        handle_line(shared, conn, line).0.expect("response")
    }

    #[test]
    fn hello_rules_and_errors() {
        let (shared, mut conn, _rx, _d) = setup();
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":1,"method":"process.watch","params":{"processes":[]}}"#,
        );
        assert_eq!(r.error.unwrap().code, code::HELLO_REQUIRED);
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":2,"method":"hello","params":{"client":"t","protocol":["2.0"]}}"#,
        );
        assert_eq!(r.error.unwrap().code, code::UNSUPPORTED_PROTOCOL);
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":3,"method":"hello","params":{"client":"t","protocol":["2.0","1.4"]}}"#,
        );
        let h: HelloResult = serde_json::from_value(r.result.unwrap()).unwrap();
        assert_eq!(h.protocol, "1.0");
        let r = call(&shared, &mut conn, r#"{"jsonrpc":"2.0","id":4,"method":"nope"}"#);
        assert_eq!(r.error.unwrap().code, code::METHOD_NOT_FOUND);
        let r = call(&shared, &mut conn, "{oops");
        assert_eq!((r.id, r.error.unwrap().code), (None, code::PARSE_ERROR));
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":5,"method":"subscribe","params":{"interval_ms":"x"}}"#,
        );
        assert_eq!(r.error.unwrap().code, code::INVALID_PARAMS);
        let r = call(&shared, &mut conn, r#"{"jsonrpc":"2.0","id":"s","method":"hello"}"#);
        assert_eq!(r.error.unwrap().code, code::INVALID_REQUEST);
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":6,"method":"module.configure","params":{"history_max_mb":1}}"#,
        );
        assert_eq!(r.error.unwrap().code, code::INVALID_PARAMS);
        // Notifications get no response.
        assert!(
            handle_line(&shared, &mut conn, r#"{"jsonrpc":"2.0","method":"unsubscribe"}"#)
                .0
                .is_none()
        );
    }

    #[test]
    fn watch_subscribe_configure() {
        let (shared, mut conn, _rx, dir) = setup();
        call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":1,"method":"hello","params":{"client":"t","protocol":["1.0"]}}"#,
        );
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":2,"method":"process.watch","params":{"processes":[{"pid":7,"label":"a"},{"pid":3,"label":"b"}]}}"#,
        );
        let w: WatchResult = serde_json::from_value(r.result.unwrap()).unwrap();
        assert_eq!(w.watched, vec![3, 7]);
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":3,"method":"process.unwatch","params":{"pids":[7]}}"#,
        );
        let w: WatchResult = serde_json::from_value(r.result.unwrap()).unwrap();
        assert_eq!(w.watched, vec![3]);
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":4,"method":"subscribe","params":{"interval_ms":10}}"#,
        );
        let s: SubscribeResult = serde_json::from_value(r.result.unwrap()).unwrap();
        assert_eq!(s.interval_ms, MIN_INTERVAL_MS);
        assert_eq!(tick(&shared.lock()), Some(Duration::from_millis(1000)));
        call(&shared, &mut conn, r#"{"jsonrpc":"2.0","id":5,"method":"unsubscribe"}"#);
        assert_eq!(tick(&shared.lock()), None);
        let r = call(
            &shared,
            &mut conn,
            r#"{"jsonrpc":"2.0","id":6,"method":"module.configure","params":{"background_history":true}}"#,
        );
        let c: ModuleConfig = serde_json::from_value(r.result.unwrap()).unwrap();
        assert_eq!(
            c,
            ModuleConfig {
                background_history: Some(true),
                history_max_mb: Some(50)
            }
        );
        assert_eq!(tick(&shared.lock()), Some(BACKGROUND_INTERVAL));
        assert!(Config::load(dir.path()).background_history);
        let (resp, exit) = handle_line(&shared, &mut conn, r#"{"jsonrpc":"2.0","id":7,"method":"module.shutdown"}"#);
        assert!(exit && resp.unwrap().result == Some(Value::Null));
    }
}
