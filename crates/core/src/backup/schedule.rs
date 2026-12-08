//! Per-target backup schedule (`schedule.json` in the store directory).

use super::util::{format_rfc3339, parse_rfc3339, read_json, write_json};
use super::{Slot, store};
use crate::adapter::maintenance::BackupTargetSpec;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use time::OffsetDateTime;

pub(crate) const SCHEDULE_FILE: &str = "schedule.json";

#[derive(Debug, Serialize, Deserialize)]
struct ScheduleFile {
    /// `None` = the user turned scheduled backups off.
    interval_minutes: Option<u32>,
}

/// Set the interval (`None` = manual only). Overrides the adapter default.
pub fn set_schedule(store_dir: &Path, interval_minutes: Option<u32>) -> Result<()> {
    if interval_minutes == Some(0) {
        return Err(Error::InvalidSetting {
            field: "interval_minutes",
            reason: "must be at least 1 minute".into(),
        });
    }
    write_json(&store_dir.join(SCHEDULE_FILE), &ScheduleFile { interval_minutes })
}

/// Effective interval: the user's choice, or the target's default when the
/// user never set one (or the file is unreadable).
pub fn schedule(store_dir: &Path, target: &BackupTargetSpec) -> Option<u32> {
    match read_json::<ScheduleFile>(&store_dir.join(SCHEDULE_FILE)) {
        Ok(Some(s)) => s.interval_minutes.filter(|m| *m > 0),
        Ok(None) => target.default_interval_minutes,
        Err(e) => {
            tracing::warn!(error = %e, "ignoring unreadable backup schedule");
            target.default_interval_minutes
        }
    }
}

fn primary_created_at(store_dir: &Path) -> Option<OffsetDateTime> {
    let (info, _) = store::read_slot(store_dir, Slot::Primary).ok()??;
    parse_rfc3339(&info.created_at)
}

fn due_time(last: Option<OffsetDateTime>, interval: u32) -> Option<OffsetDateTime> {
    last.map(|t| t + time::Duration::minutes(interval as i64))
}

/// Whether a scheduled backup should run now: a schedule is set and the
/// primary slot is empty (or unreadable) or older than the interval.
pub fn is_due(store_dir: &Path, target: &BackupTargetSpec, now: OffsetDateTime) -> bool {
    let Some(interval) = schedule(store_dir, target) else {
        return false;
    };
    match due_time(primary_created_at(store_dir), interval) {
        Some(due) => due <= now,
        None => true,
    }
}

/// When the next scheduled backup is due (RFC 3339 UTC); `None` without a
/// schedule. With an empty primary slot it is due now.
pub fn next_due(store_dir: &Path, target: &BackupTargetSpec) -> Option<String> {
    let interval = schedule(store_dir, target)?;
    let last = primary_created_at(store_dir);
    Some(format_rfc3339(
        due_time(last, interval).unwrap_or_else(OffsetDateTime::now_utc),
    ))
}

pub(crate) fn next_due_from(primary_created_at: Option<&str>, interval: Option<u32>) -> Option<String> {
    let interval = interval?;
    let last = primary_created_at.and_then(parse_rfc3339);
    Some(format_rfc3339(
        due_time(last, interval).unwrap_or_else(OffsetDateTime::now_utc),
    ))
}
