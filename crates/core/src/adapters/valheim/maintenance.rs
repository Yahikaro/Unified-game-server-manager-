//! What the backup and diagnostics subsystems need to know about a Valheim
//! server. The types mirror the shared `BackupProvider`/`DiagnosticsProvider`
//! contract so the adapter plugs into it one-to-one once that lands.

use super::bepinex::{self, LoaderState};
use super::layout::{SAVE_DIR, SERVER_DIR};
use super::settings::Settings;
use super::thunderstore::{self, Side};
use super::worlds;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupTarget {
    pub id: String,
    pub title_key: String,
    /// Relative to the instance root.
    pub include: Vec<PathBuf>,
    pub exclude: Vec<PathBuf>,
    pub default_interval_minutes: Option<u32>,
    pub before_changes: bool,
}

/// * `world`: the save folder (worlds and the admin/ban/permit lists). The
///   game's own rotating `_backup_` files are left out; they are copies of the
///   same world.
/// * `mods`: BepInEx plugins and their configs, when BepInEx is used.
pub fn backup_targets(uses_bepinex: bool) -> Vec<BackupTarget> {
    let mut t = vec![BackupTarget {
        id: "world".into(),
        title_key: "backup.target.valheim_world".into(),
        include: vec![PathBuf::from(SAVE_DIR)],
        exclude: vec![],
        // Valheim autosaves every 30 minutes by default; a backup per hour keeps a fresh copy.
        default_interval_minutes: Some(60),
        before_changes: true,
    }];
    if uses_bepinex {
        t.push(BackupTarget {
            id: "mods".into(),
            title_key: "backup.target.valheim_mods".into(),
            include: vec![
                Path::new(SERVER_DIR).join("BepInEx").join("plugins"),
                Path::new(SERVER_DIR).join("BepInEx").join("config"),
            ],
            exclude: vec![],
            default_interval_minutes: None,
            before_changes: true,
        });
    }
    t
}

/// File-name filter for the world target: skip the game's own rotating backups.
pub fn skip_in_world_backup(file_name: &str) -> bool {
    let l = file_name.to_ascii_lowercase();
    l.contains("_backup_auto-") || (l.contains("_backup_") && l.ends_with(".db")) || l.ends_with(".old")
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Port {
    pub port: u16,
    pub udp: bool,
    pub purpose_key: String,
}

pub fn ports(s: &Settings, uses_bepinex: bool) -> Vec<Port> {
    s.ports(uses_bepinex)
        .into_iter()
        .enumerate()
        .map(|(i, port)| Port {
            port,
            udp: true,
            purpose_key: match i {
                0 => "diag.port.valheim_game",
                1 => "diag.port.valheim_query",
                _ => "diag.port.valheim_extra",
            }
            .into(),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// Localized as `diag.<code>.title` / `.body`.
    pub code: String,
    pub severity: Severity,
    pub params: BTreeMap<String, String>,
}

fn finding(code: &str, severity: Severity, params: &[(&str, String)]) -> Finding {
    Finding {
        code: code.into(),
        severity,
        params: params.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
    }
}

/// Valheim-specific read-only checks of one server.
pub fn checks(root: &Path, s: &Settings, windows: bool) -> Vec<Finding> {
    let mut out = Vec::new();
    let server = root.join(SERVER_DIR);
    let save = root.join(SAVE_DIR);

    // Settings the game would reject or that are unsafe.
    for p in s.problems() {
        out.push(finding(p.code(), Severity::Error, &[]));
    }
    if s.password.is_empty() && !s.public {
        out.push(finding("valheim.no_password", Severity::Warning, &[]));
    }

    let exe = super::layout::server_exe(windows);
    if !server.join(exe).is_file() {
        out.push(finding(
            "valheim.not_installed",
            Severity::Error,
            &[("file", exe.to_string())],
        ));
    }

    // Mod loader.
    let loader = bepinex::status(&server, windows);
    let plugins = thunderstore::scan_plugins(&server);
    match loader.state {
        LoaderState::Broken => out.push(finding(
            "valheim.bepinex_broken",
            Severity::Error,
            &[("missing", loader.missing.join(", "))],
        )),
        LoaderState::Absent if !plugins.is_empty() => out.push(finding(
            "valheim.plugins_without_bepinex",
            Severity::Warning,
            &[("count", plugins.len().to_string())],
        )),
        _ => {}
    }
    if loader.state == LoaderState::Ready
        && let Some((count, sources)) = bepinex::log_errors(&server)
        && count > 0
    {
        out.push(finding(
            "valheim.plugin_errors",
            Severity::Warning,
            &[("count", count.to_string()), ("sources", sources.join(", "))],
        ));
    }

    // Crossplay: console players cannot install mods, so mods players need lock them out.
    if s.crossplay && loader.state == LoaderState::Ready && !plugins.is_empty() {
        let name = |p: &thunderstore::FoundPlugin| p.manifest.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| p.entry.clone());
        let for_players: Vec<String> = plugins
            .iter()
            .filter(|p| {
                let Some(m) = p.manifest.as_ref() else { return false };
                let id = p.id.clone().unwrap_or_else(|| m.name.clone());
                matches!(thunderstore::classify(&id, &[], &m.description).0, Side::Both | Side::Client)
            })
            .map(name)
            .collect();
        out.push(finding(
            "valheim.crossplay_mods",
            Severity::Warning,
            &[("count", plugins.len().to_string()), ("for_players", for_players.join(", "))],
        ));
    }

    // World: a missing one is generated on first start, which surprises people
    // who meant to load an existing world.
    let existing = worlds::list_worlds(&save);
    if worlds::find_world(&save, &s.world).is_none() && !s.world.is_empty() {
        let names: Vec<String> = existing.iter().map(|w| w.name.clone()).collect();
        out.push(finding(
            if names.is_empty() {
                "valheim.world_new"
            } else {
                "valheim.world_not_found"
            },
            Severity::Info,
            &[("world", s.world.clone()), ("existing", names.join(", "))],
        ));
    }
    out
}
