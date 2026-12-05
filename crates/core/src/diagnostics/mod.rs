//! Diagnostics: read-only health checks of the application and of one server,
//! plus reversible fixes for some of the problems found.
//!
//! * [`run`] executes every check and returns a [`Report`]. Checks never change
//!   anything, except `app_dirs`, which may create the application's own
//!   directories and a short-lived probe file in them.
//! * Each problem is a [`Finding`] with a stable `id`, a `code` the UI localizes
//!   (`diag.<code>.title|explain|action`) and string `params`.
//! * Some findings carry a [`Fix`]. Callers re-run diagnostics, look the fix up
//!   by finding id with [`find_fix`] and apply it with [`apply_fix`], which
//!   journals everything it changes so [`undo_fix`] can revert it.
//!
//! Everything that touches the machine outside the server directory (ports,
//! Java installations, RAM, free space) goes through the probe traits in
//! [`probes`] so the checks can be tested with fakes.

mod checks;
mod fixes;
pub mod java;
pub mod kv;
pub mod probes;

use crate::adapter::GameAdapter;
use crate::instance::InstanceManifest;
use crate::paths::AppPaths;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use crate::adapter::maintenance::FindingSeverity as Severity;
pub use fixes::{FixRecord, apply_fix, list_fixes, undo_fix};
pub use java::{JavaInstall, SystemJavaProbe};
pub use probes::{JavaProbe, PortProbe, Probes, SystemPortProbe, SystemProbe, SystemProbes, SystemSystemProbe};

/// Outcome of one check as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Ok,
    Warning,
    Error,
    /// The check does not apply (server running, adapter has no data, ...).
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    /// Check id, localized as `diag.check.<id>`.
    pub id: String,
    pub status: CheckStatus,
}

/// An automatic repair offered for a finding. All paths are absolute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Fix {
    CreateDirectory {
        path: PathBuf,
    },
    ClearReadOnly {
        paths: Vec<PathBuf>,
    },
    EditKeyValue {
        file: PathBuf,
        key: String,
        from: String,
        to: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// Stable within a report and between runs, e.g. `port_busy:27000/tcp`.
    pub id: String,
    /// Id of the check that produced the finding.
    pub check: String,
    /// Localization key suffix (`diag.<code>.*`).
    pub code: String,
    pub severity: Severity,
    pub params: BTreeMap<String, String>,
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// RFC 3339, UTC.
    pub ran_at: String,
    pub server_id: Option<String>,
    pub checks: Vec<CheckResult>,
    pub findings: Vec<Finding>,
}

/// The server being diagnosed.
pub struct ServerCtx<'a> {
    pub id: &'a str,
    pub name: &'a str,
    /// Instance root directory.
    pub root: &'a Path,
    /// `None` if the instance manifest could not be read.
    pub instance: Option<&'a InstanceManifest>,
    pub adapter: &'a dyn GameAdapter,
    pub running: bool,
    /// Ports of the other UGSM servers: (server name, port, udp).
    pub other_ports: Vec<(String, u16, bool)>,
}

pub struct DiagContext<'a> {
    pub paths: &'a AppPaths,
    /// `None` = only application-wide checks.
    pub server: Option<ServerCtx<'a>>,
}

/// Run every check. Never fails: problems become findings.
pub fn run(ctx: &DiagContext, probes: &Probes) -> Report {
    let mut out = checks::Collector::default();
    checks::app_dirs(&mut out, ctx.paths);
    checks::disk_space(&mut out, ctx.paths, probes.system);
    if let Some(server) = &ctx.server {
        checks::server_checks(&mut out, ctx.paths, server, probes);
    }
    Report {
        ran_at: now_rfc3339(),
        server_id: ctx.server.as_ref().map(|s| s.id.to_string()),
        checks: out.checks,
        findings: out.findings,
    }
}

/// The fix of the finding with this id in `report`, if any. Callers must look
/// fixes up in a freshly produced report so a stale fix is never applied.
pub fn find_fix(report: &Report, finding_id: &str) -> Option<Fix> {
    report
        .findings
        .iter()
        .find(|f| f.id == finding_id)
        .and_then(|f| f.fix.clone())
}

pub(crate) fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}
