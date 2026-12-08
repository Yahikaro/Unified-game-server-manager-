//! Structured application logging split by topic, with bounded retention.
//! See `docs/architecture/06-logging.md`.
//!
//! Each topic gets `<topic>.log` (active) and at most one `<topic>.1.log`
//! (previous). Rotation happens the first time a topic is written in a session
//! and whenever the active file grows past the size limit.
//!
//! Emit events with a `topic` field, e.g.
//! `tracing::warn!(topic = "lifecycle", msg_key = "lifecycle.stop_timeout", "…")`.
//! Events without a topic go to `app`. Add `critical = true` to an error event
//! to record it as `CRITICAL`.

use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Topics defined by the spec. Other topics are allowed if they pass
/// [`is_valid_topic`], e.g. per-feature topics added later.
pub const TOPICS: &[&str] = &[
    "app",
    "lifecycle",
    "install",
    "modding",
    "updates",
    "diagnostics",
    "monitoring",
    "backups",
];

const ACTIVE_EXT: &str = "log";
const PREVIOUS_SUFFIX: &str = ".1.log";

/// Severity levels shown to users. `Debug` is off unless enabled in settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Severity {
    Debug,
    Info,
    Warning,
    Error,
    Critical,
}

impl Severity {
    fn from_level(level: &Level, critical: bool) -> Self {
        match *level {
            Level::ERROR if critical => Severity::Critical,
            Level::ERROR => Severity::Error,
            Level::WARN => Severity::Warning,
            Level::INFO => Severity::Info,
            _ => Severity::Debug,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Severity::Debug => "DEBUG",
            Severity::Info => "INFO",
            Severity::Warning => "WARNING",
            Severity::Error => "ERROR",
            Severity::Critical => "CRITICAL",
        }
    }
}

pub fn is_valid_topic(topic: &str) -> bool {
    !topic.is_empty()
        && topic.len() <= 64
        && topic
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

#[derive(Debug, Clone)]
pub struct LogConfig {
    pub dir: PathBuf,
    /// 1 or 2 (clamped). How many files per topic to keep, active included.
    pub retention: u8,
    pub max_bytes: u64,
    pub min_severity: Severity,
}

struct OpenLog {
    file: File,
    size: u64,
}

/// Owns the open log files. Shared between the tracing layer and the
/// maintenance commands (cleanup, export) so they agree on what is active.
pub struct TopicLogs {
    cfg: LogConfig,
    /// Limits can change at runtime from settings; guarded by the same lock as
    /// the open files so a rotation always sees consistent values.
    state: Mutex<State>,
}

struct State {
    retention: u8,
    max_bytes: u64,
    open: HashMap<String, OpenLog>,
}

impl TopicLogs {
    pub fn new(mut cfg: LogConfig) -> std::io::Result<Arc<Self>> {
        cfg.retention = cfg.retention.clamp(1, 2);
        std::fs::create_dir_all(&cfg.dir)?;
        let state = State {
            retention: cfg.retention,
            max_bytes: cfg.max_bytes,
            open: HashMap::new(),
        };
        Ok(Arc::new(Self {
            cfg,
            state: Mutex::new(state),
        }))
    }

    /// Apply new retention (clamped to 1..=2) and size limits.
    pub fn set_limits(&self, retention: u8, max_bytes: u64) {
        let mut st = self.lock();
        st.retention = retention.clamp(1, 2);
        st.max_bytes = max_bytes.max(1);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn dir(&self) -> &Path {
        &self.cfg.dir
    }

    fn active_path(&self, topic: &str) -> PathBuf {
        self.cfg.dir.join(format!("{topic}.{ACTIVE_EXT}"))
    }

    fn previous_path(&self, topic: &str) -> PathBuf {
        self.cfg.dir.join(format!("{topic}{PREVIOUS_SUFFIX}"))
    }

    /// Move the active file aside (or drop it when retention is 1).
    fn rotate_files(&self, topic: &str, retention: u8) -> std::io::Result<()> {
        let active = self.active_path(topic);
        let previous = self.previous_path(topic);
        match std::fs::remove_file(&previous) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        if !active.exists() {
            return Ok(());
        }
        if retention >= 2 {
            std::fs::rename(&active, &previous)
        } else {
            std::fs::remove_file(&active)
        }
    }

    fn open_fresh(&self, topic: &str) -> std::io::Result<OpenLog> {
        let path = self.active_path(topic);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(OpenLog { file, size })
    }

    /// Append one already-formatted line to a topic file.
    pub fn write_line(&self, topic: &str, line: &str) -> std::io::Result<()> {
        let topic = if is_valid_topic(topic) { topic } else { "app" };
        let mut st = self.lock();
        let (retention, max_bytes) = (st.retention, st.max_bytes);
        let open = &mut st.open;
        if !open.contains_key(topic) {
            // First write this session. With two files, keep appending to the
            // active one until it is full: rotating on every launch would push
            // an old error out after just two restarts. With one file, start clean.
            let size = std::fs::metadata(self.active_path(topic)).map(|m| m.len()).unwrap_or(0);
            if size > 0 && (retention < 2 || size >= max_bytes) {
                self.rotate_files(topic, retention)?;
            }
            open.insert(topic.to_owned(), self.open_fresh(topic)?);
        }
        let needs_rotation = open
            .get(topic)
            .is_some_and(|l| l.size > 0 && l.size + line.len() as u64 + 1 > max_bytes);
        if needs_rotation {
            // Close the handle before renaming (required on Windows).
            open.remove(topic);
            self.rotate_files(topic, retention)?;
            open.insert(topic.to_owned(), self.open_fresh(topic)?);
        }
        let log = open.get_mut(topic).expect("inserted above");
        log.file.write_all(line.as_bytes())?;
        log.file.write_all(b"\n")?;
        log.size += line.len() as u64 + 1;
        Ok(())
    }

    /// Topics with a file open in this session. Their active files are never
    /// deleted by cleanup.
    pub fn active_topics(&self) -> Vec<String> {
        let mut v: Vec<_> = self.lock().open.keys().cloned().collect();
        v.sort();
        v
    }

    /// Manual cleanup: delete previous-session files and inactive topic files.
    /// Files locked by another process are skipped, not treated as errors.
    pub fn cleanup(&self) -> std::io::Result<CleanupReport> {
        let active: Vec<PathBuf> = self.active_topics().iter().map(|t| self.active_path(t)).collect();
        let mut report = CleanupReport::default();
        for entry in std::fs::read_dir(&self.cfg.dir)? {
            let entry = entry?;
            let path = entry.path();
            let is_log = path.extension().is_some_and(|e| e == ACTIVE_EXT);
            if !is_log || active.contains(&path) || !entry.file_type()?.is_file() {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    report.removed_files += 1;
                    report.freed_bytes += size;
                }
                Err(_) => report.skipped_files += 1,
            }
        }
        Ok(report)
    }

    pub fn min_severity(&self) -> Severity {
        self.cfg.min_severity
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CleanupReport {
    pub removed_files: u32,
    pub skipped_files: u32,
    pub freed_bytes: u64,
}

/// One log record as written to disk (JSON Lines).
#[derive(Debug, Clone, serde::Serialize)]
pub struct Record<'a> {
    pub ts: String,
    pub level: &'static str,
    pub topic: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub msg_key: Option<&'a str>,
    pub msg: &'a str,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
}

#[derive(Default)]
struct Fields {
    message: String,
    topic: Option<String>,
    server: Option<String>,
    msg_key: Option<String>,
    critical: bool,
    rest: Map<String, Value>,
}

impl Fields {
    fn put(&mut self, field: &Field, value: Value) {
        match (field.name(), &value) {
            ("message", Value::String(s)) => self.message = s.clone(),
            ("topic", Value::String(s)) => self.topic = Some(s.clone()),
            ("server", Value::String(s)) => self.server = Some(s.clone()),
            ("msg_key", Value::String(s)) => self.msg_key = Some(s.clone()),
            ("critical", Value::Bool(b)) => self.critical = *b,
            (name, _) => {
                self.rest.insert(name.to_owned(), value);
            }
        }
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, Value::String(value.to_owned()));
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, Value::Bool(value));
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, Value::from(value));
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, Value::from(value));
    }
    fn record_f64(&mut self, field: &Field, value: f64) {
        self.put(field, Value::from(value));
    }
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.put(field, Value::String(format!("{value:?}")));
    }
}

/// `tracing` layer writing events into [`TopicLogs`].
pub struct TopicLayer {
    logs: Arc<TopicLogs>,
}

impl TopicLayer {
    pub fn new(logs: Arc<TopicLogs>) -> Self {
        Self { logs }
    }
}

fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

impl<S: Subscriber> Layer<S> for TopicLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut f = Fields::default();
        event.record(&mut f);
        let severity = Severity::from_level(event.metadata().level(), f.critical);
        if severity < self.logs.min_severity() {
            return;
        }
        let topic = f.topic.as_deref().unwrap_or("app");
        let record = Record {
            ts: now_rfc3339(),
            level: severity.as_str(),
            topic,
            server: f.server.as_deref(),
            msg_key: f.msg_key.as_deref(),
            msg: &f.message,
            fields: f.rest.clone(),
        };
        if let Ok(line) = serde_json::to_string(&record) {
            // Logging must never take the app down; a failed write is dropped.
            let _ = self.logs.write_line(topic, &line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracing_subscriber::prelude::*;

    fn logs(dir: &Path, retention: u8, max_bytes: u64) -> Arc<TopicLogs> {
        TopicLogs::new(LogConfig {
            dir: dir.into(),
            retention,
            max_bytes,
            min_severity: Severity::Info,
        })
        .unwrap()
    }

    fn log_files(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn never_more_than_two_files_per_topic_across_sessions() {
        let dir = tempfile::tempdir().unwrap();
        // Each launch is a new TopicLogs; a small file keeps growing, so old lines survive restarts.
        for session in 0..5 {
            let l = logs(dir.path(), 2, 40);
            l.write_line("lifecycle", &format!("session {session}")).unwrap();
        }
        assert_eq!(log_files(dir.path()), ["lifecycle.1.log", "lifecycle.log"]);
        let all = std::fs::read_to_string(dir.path().join("lifecycle.1.log")).unwrap()
            + &std::fs::read_to_string(dir.path().join("lifecycle.log")).unwrap();
        // 5 lines of 10 bytes cannot all fit in 2 x 40 bytes... but the last four do.
        assert!(all.contains("session 4") && all.contains("session 3") && all.contains("session 2"));
    }

    #[test]
    fn restarts_do_not_drop_old_errors() {
        let dir = tempfile::tempdir().unwrap();
        logs(dir.path(), 2, 1_000_000).write_line("app", "old error").unwrap();
        for _ in 0..3 {
            logs(dir.path(), 2, 1_000_000).write_line("app", "start").unwrap();
        }
        let text = std::fs::read_to_string(dir.path().join("app.log")).unwrap();
        assert!(text.starts_with("old error\n"));
    }

    #[test]
    fn size_rotation_keeps_bounded_files() {
        let dir = tempfile::tempdir().unwrap();
        let l = logs(dir.path(), 2, 50);
        for i in 0..100 {
            l.write_line("install", &format!("line number {i:03}")).unwrap();
        }
        assert_eq!(log_files(dir.path()), ["install.1.log", "install.log"]);
        assert!(std::fs::metadata(dir.path().join("install.log")).unwrap().len() <= 50);
    }

    #[test]
    fn retention_one_keeps_only_active() {
        let dir = tempfile::tempdir().unwrap();
        logs(dir.path(), 1, 1000).write_line("app", "a").unwrap();
        logs(dir.path(), 1, 1000).write_line("app", "b").unwrap();
        assert_eq!(log_files(dir.path()), ["app.log"]);
    }

    #[test]
    fn retention_is_clamped_to_two() {
        let dir = tempfile::tempdir().unwrap();
        for _ in 0..4 {
            logs(dir.path(), 9, 1).write_line("app", "x").unwrap();
        }
        assert_eq!(log_files(dir.path()).len(), 2);
    }

    #[test]
    fn cleanup_spares_active_files() {
        let dir = tempfile::tempdir().unwrap();
        // Full file from an earlier session: rotated into `modding.1.log` on the next launch.
        logs(dir.path(), 2, 3).write_line("modding", "old").unwrap();
        let l = logs(dir.path(), 2, 3);
        l.write_line("app", "now").unwrap();
        l.write_line("modding", "new").unwrap();
        // A stale topic file from an earlier session that is not active now.
        std::fs::write(dir.path().join("updates.log"), "stale").unwrap();
        let r = l.cleanup().unwrap();
        assert_eq!(r.removed_files, 2, "modding.1.log and updates.log");
        assert_eq!(log_files(dir.path()), ["app.log", "modding.log"]);
    }

    #[test]
    fn limits_can_change_at_runtime() {
        let dir = tempfile::tempdir().unwrap();
        logs(dir.path(), 2, 1000).write_line("app", "old session").unwrap();
        let l = logs(dir.path(), 2, 1000);
        l.set_limits(1, 10);
        for i in 0..5 {
            l.write_line("app", &format!("a long line over the limit {i}")).unwrap();
            assert_eq!(log_files(dir.path()), ["app.log"]);
        }
        l.set_limits(2, 10);
        l.write_line("app", "after switching back to two files").unwrap();
        assert_eq!(log_files(dir.path()), ["app.1.log", "app.log"]);
    }

    #[test]
    fn invalid_topic_goes_to_app() {
        let dir = tempfile::tempdir().unwrap();
        logs(dir.path(), 2, 1000).write_line("../evil", "x").unwrap();
        assert_eq!(log_files(dir.path()), ["app.log"]);
    }

    #[test]
    fn layer_writes_structured_records_by_topic() {
        let dir = tempfile::tempdir().unwrap();
        let l = logs(dir.path(), 2, 1_000_000);
        let subscriber = tracing_subscriber::registry().with(TopicLayer::new(l.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!(
                topic = "lifecycle",
                server = "s1",
                msg_key = "lifecycle.stop_timeout",
                timeout_s = 60u64,
                "server did not stop"
            );
            tracing::error!(topic = "backups", critical = true, "disk full");
            tracing::info!("plain app message");
            tracing::debug!("filtered out");
        });
        let lc: Value = serde_json::from_str(std::fs::read_to_string(dir.path().join("lifecycle.log")).unwrap().trim()).unwrap();
        assert_eq!(lc["level"], "WARNING");
        assert_eq!(lc["server"], "s1");
        assert_eq!(lc["msg_key"], "lifecycle.stop_timeout");
        assert_eq!(lc["fields"]["timeout_s"], 60);
        assert_eq!(lc["msg"], "server did not stop");
        let bk: Value = serde_json::from_str(std::fs::read_to_string(dir.path().join("backups.log")).unwrap().trim()).unwrap();
        assert_eq!(bk["level"], "CRITICAL");
        let app = std::fs::read_to_string(dir.path().join("app.log")).unwrap();
        assert_eq!(app.lines().count(), 1);
    }
}
