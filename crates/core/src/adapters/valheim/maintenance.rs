//! What the backup and diagnostics subsystems need to know about a Valheim
//! server. The types mirror the shared `BackupProvider`/`DiagnosticsProvider`
//! contract so the adapter plugs into it one-to-one once that lands.

use super::bepinex::{self, LoaderState};
use super::layout::{SAVE_DIR, SERVER_DIR};
use super::settings::Settings;
use super::thunderstore::{self, Side};
use super::worlds;
use crate::adapter::maintenance::{
    AdapterFinding, BackupProvider, BackupTargetSpec, DiagnosticsProvider, FindingSeverity, PortSpec, RequiredKind, RequiredPath,
};
use crate::instance::InstanceManifest;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

/// * `world`: the save folder (worlds and the admin/ban/permit lists). The
///   game's own rotating `_backup_` copies are included: the shared backup
///   filter works on path prefixes and cannot single them out, and they are small.
/// * `mods`: BepInEx plugins and their configs, when BepInEx is used.
pub fn backup_targets(uses_bepinex: bool) -> Vec<BackupTargetSpec> {
    let mut t = vec![BackupTargetSpec {
        id: "world".into(),
        title_key: "backup.target.valheim_world".into(),
        include: vec![PathBuf::from(SAVE_DIR)],
        exclude: vec![],
        // Valheim autosaves every 30 minutes by default; a backup per hour keeps a fresh copy.
        default_interval_minutes: Some(60),
        before_changes: true,
    }];
    if uses_bepinex {
        t.push(BackupTargetSpec {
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

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

pub fn ports(s: &Settings, uses_bepinex: bool) -> Vec<PortSpec> {
    s.ports(uses_bepinex)
        .into_iter()
        .enumerate()
        .map(|(i, port)| PortSpec {
            port,
            udp: true,
            purpose_key: match i {
                0 => "diag.port.valheim_game",
                1 => "diag.port.valheim_query",
                _ => "diag.port.valheim_extra",
            }
            .into(),
            // The port is an argument kept in instance.json, not a key in a file.
            setting: None,
        })
        .collect()
}

pub type Severity = FindingSeverity;
pub type Finding = AdapterFinding;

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

impl BackupProvider for super::Valheim {
    fn targets(&self, instance: &InstanceManifest) -> Vec<BackupTargetSpec> {
        backup_targets(super::ValheimData::from_instance(instance).bepinex)
    }
}

impl DiagnosticsProvider for super::Valheim {
    fn ports(&self, instance: &InstanceManifest, root: &Path) -> Vec<PortSpec> {
        ports(&super::settings_of(instance), super::uses_bepinex(instance, root))
    }

    fn required_paths(&self, _instance: &InstanceManifest) -> Vec<RequiredPath> {
        vec![
            RequiredPath {
                path: PathBuf::from(SERVER_DIR).join(super::layout::server_exe(cfg!(windows))),
                kind: RequiredKind::File,
                // A game binary: fixed by reinstalling, never by creating an empty file.
                creatable: false,
            },
            RequiredPath {
                path: PathBuf::from(SAVE_DIR),
                kind: RequiredKind::Directory,
                creatable: true,
            },
        ]
    }

    fn extra_checks(&self, instance: &InstanceManifest, root: &Path) -> Vec<AdapterFinding> {
        checks(root, &super::settings_of(instance), cfg!(windows))
    }
}
