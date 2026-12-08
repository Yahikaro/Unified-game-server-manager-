//! Tiny rotating file logger: `monitor.log`, rotated to `monitor.1.log` at 1 MB.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 1024 * 1024;

struct Logger {
    path: PathBuf,
    rotated: PathBuf,
    file: Option<File>,
    size: u64,
}

static LOGGER: Mutex<Option<Logger>> = Mutex::new(None);

/// Start logging into `<dir>/monitor.log`. Logging is best effort: failures are ignored.
pub fn init(dir: &Path) {
    let path = dir.join("monitor.log");
    let rotated = dir.join("monitor.1.log");
    let file = OpenOptions::new().create(true).append(true).open(&path).ok();
    let size = file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    if let Ok(mut g) = LOGGER.lock() {
        *g = Some(Logger {
            path,
            rotated,
            file,
            size,
        });
    }
}

pub fn write(level: &str, msg: std::fmt::Arguments<'_>) {
    let line = format!("{} {level} {msg}\n", timestamp());
    let Ok(mut g) = LOGGER.lock() else { return };
    let Some(l) = g.as_mut() else {
        // Not initialised (tests): stderr.
        eprint!("{line}");
        return;
    };
    if l.size + line.len() as u64 > MAX_BYTES {
        l.file = None;
        let _ = std::fs::rename(&l.path, &l.rotated);
        l.file = OpenOptions::new().create(true).append(true).open(&l.path).ok();
        l.size = 0;
    }
    if let Some(f) = l.file.as_mut()
        && f.write_all(line.as_bytes()).is_ok()
    {
        l.size += line.len() as u64;
    }
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (UTC).
fn timestamp() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs();
    let (days, rem) = ((secs / 86400) as i64, secs % 86400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

#[macro_export]
macro_rules! log_info {
    ($($t:tt)*) => { $crate::logger::write("INFO", format_args!($($t)*)) };
}

#[macro_export]
macro_rules! log_warn {
    ($($t:tt)*) => { $crate::logger::write("WARN", format_args!($($t)*)) };
}

#[cfg(test)]
mod tests {
    #[test]
    fn timestamp_format() {
        let t = super::timestamp();
        assert_eq!(t.len(), 24, "{t}");
        assert!(t.starts_with("20") && t.ends_with('Z'));
    }
}
