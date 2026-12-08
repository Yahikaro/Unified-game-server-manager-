//! `BackupProvider` and `DiagnosticsProvider` for Project Zomboid.
//!
//! Backups: the generic subsystem (`ugsm_core::backup`) archives what the targets list; the
//! targets come from [`crate::backup::target`], re-rooted under the instance root.
//!
//! Diagnostics: the core already checks ports (with an "edit the ini" fix), required files, disk,
//! RAM and folder permissions. PZ adds read-only checks of its own through `extra_checks`:
//! ini values, `-Xmx` against the machine's memory, Workshop/mod problems and the last run's log.
//! Codes are `pz.<code>` (UI text under `diag.pz.<code>`). Checks the core already does
//! (ports, missing jar/java) are skipped here so nothing is reported twice.

use crate::ProjectZomboid;
use crate::backup::{self as pzb, TargetKind};
use crate::core_adapter::{DATA_DIR, INSTALL_DIR, data_layout, ini_rel_path, install_layout, installed_version, memory_mb};
use crate::diagnostics::{self as pzd, Context, PortProbe};
use crate::ini::IniDocument;
use std::path::{Path, PathBuf};
use ugsm_core::adapter::maintenance::*;
use ugsm_core::diagnostics::probes::{SystemProbe, SystemSystemProbe};
use ugsm_core::instance::InstanceManifest;

const WORLD_INTERVAL_MINUTES: u32 = 60;

fn rel_target(m: &InstanceManifest, kind: TargetKind) -> Option<(Vec<PathBuf>, Vec<PathBuf>)> {
    // Layout relative to an empty root, then prefixed with `data/`.
    let data = data_layout(m, Path::new("")).ok()?;
    let t = pzb::target(&data, kind);
    let base = PathBuf::from(DATA_DIR);
    let fix = |p: &PathBuf| {
        if p == Path::new(".") { base.clone() } else { base.join(p) }
    };
    Some((t.include.iter().map(fix).collect(), t.exclude.iter().map(fix).collect()))
}

impl BackupProvider for ProjectZomboid {
    fn targets(&self, m: &InstanceManifest) -> Vec<BackupTargetSpec> {
        let mut out = Vec::new();
        if let Some((include, exclude)) = rel_target(m, TargetKind::World) {
            out.push(BackupTargetSpec {
                id: "world".into(),
                title_key: "backups.target.world".into(),
                include,
                exclude,
                default_interval_minutes: Some(WORLD_INTERVAL_MINUTES),
                before_changes: false,
            });
        }
        if let Some((include, exclude)) = rel_target(m, TargetKind::ServerData) {
            // Everything but the game files (SteamCMD can always reinstall those) and logs.
            out.push(BackupTargetSpec {
                id: "server".into(),
                title_key: "backups.target.server_data".into(),
                include,
                exclude,
                default_interval_minutes: None,
                before_changes: true,
            });
        }
        if out.is_empty() {
            // Invalid server name in the manifest: still offer a whole-folder backup.
            out.push(BackupTargetSpec {
                id: "server".into(),
                title_key: "backups.target.server".into(),
                include: vec![PathBuf::from(".")],
                exclude: vec![PathBuf::from(INSTALL_DIR)],
                default_interval_minutes: None,
                before_changes: true,
            });
        }
        out
    }
}

/// Port checks are the core's; the PZ checks must not probe.
struct NoProbe;
impl PortProbe for NoProbe {
    fn udp_free(&self, _: u16) -> bool {
        true
    }
    fn tcp_free(&self, _: u16) -> bool {
        true
    }
}

/// Codes the core already covers.
const SKIP: &[&str] = &[
    "missing_java",
    "missing_game_jar",
    "port_busy",
    "port_used_by_server",
    "data_dir_readonly",
];

fn read_ini(m: &InstanceManifest, root: &Path) -> Option<IniDocument> {
    let p = root.join(ini_rel_path(m).ok()?);
    std::fs::read_to_string(p).ok().map(|t| IniDocument::parse(&t))
}

impl DiagnosticsProvider for ProjectZomboid {
    fn ports(&self, m: &InstanceManifest, root: &Path) -> Vec<PortSpec> {
        let ini = read_ini(m, root);
        let ports = crate::schema::ports(&ini.clone().unwrap_or_else(|| IniDocument::parse("")));
        // A port can only be fixed by editing the ini once the server has written it.
        let setting = |key: &str| {
            ini.as_ref()
                .and_then(|_| ini_rel_path(m).ok().map(|file| KeyValueRef { file, key: key.into() }))
        };
        let mut v = vec![
            PortSpec {
                port: ports.game,
                udp: true,
                purpose_key: "diag.port_purpose.game".into(),
                setting: setting("DefaultPort"),
            },
            PortSpec {
                port: ports.udp,
                udp: true,
                purpose_key: "diag.port_purpose.game".into(),
                setting: setting("UDPPort"),
            },
        ];
        if let Some(r) = ports.rcon {
            v.push(PortSpec {
                port: r,
                udp: false,
                purpose_key: "diag.port_purpose.rcon".into(),
                setting: setting("RCONPort"),
            });
        }
        v
    }

    fn required_paths(&self, _: &InstanceManifest) -> Vec<RequiredPath> {
        // Relative to the instance root: `install_layout` already adds `server/`.
        let install = install_layout(Path::new(""));
        vec![
            RequiredPath {
                path: install.game_jar(),
                kind: RequiredKind::File,
                creatable: false,
            },
            RequiredPath {
                // PZ ships its own Java (`jre64`); no system Java is needed.
                path: install.java_exe(),
                kind: RequiredKind::File,
                creatable: false,
            },
            RequiredPath {
                path: PathBuf::from(DATA_DIR),
                kind: RequiredKind::Directory,
                creatable: true,
            },
        ]
    }

    fn extra_checks(&self, m: &InstanceManifest, root: &Path) -> Vec<AdapterFinding> {
        let Ok(data) = data_layout(m, root) else {
            return vec![AdapterFinding {
                code: "pz.invalid_server_name".into(),
                severity: FindingSeverity::Error,
                params: Default::default(),
            }];
        };
        let install = install_layout(root);
        let ini = read_ini(m, root);
        // Without UGSM's Workshop cache: what matters here is what the server itself has.
        let mods = crate::core_mods::load_state_at(root, m, None).ok();
        // Last run: the log the server rewrites on every start. Read only.
        let events: Vec<_> = std::fs::read_to_string(data.console_log())
            .map(|t| t.lines().filter_map(crate::output::parse_line).collect())
            .unwrap_or_default();
        let ctx = Context {
            install: &install,
            data: &data,
            ini: ini.as_ref(),
            game_version: installed_version(m, root),
            memory_mb: memory_mb(m),
            total_ram_mb: SystemSystemProbe.total_ram_mb(),
            // Ports are checked by the core, so "running" only matters for them.
            running: false,
            other_servers_ports: Vec::new(),
            no_steam: false,
            mods: mods.as_ref().map(|s| (&s.set, &s.catalog)),
            last_run_events: &events,
        };
        to_core(pzd::run(&ctx, &NoProbe))
    }
}

fn to_core(findings: Vec<pzd::Finding>) -> Vec<AdapterFinding> {
    findings
        .into_iter()
        .filter(|f| !SKIP.contains(&f.code.as_str()))
        // A "fix" finding only carries an action the core cannot run yet; its problem is
        // reported by the finding it belongs to.
        .filter(|f| !f.code.starts_with("mods.fix_"))
        .map(|f| AdapterFinding {
            code: format!("pz.{}", f.code),
            severity: match f.severity {
                pzd::Severity::Info => FindingSeverity::Info,
                pzd::Severity::Warning => FindingSeverity::Warning,
                pzd::Severity::Error => FindingSeverity::Error,
            },
            params: f.params,
        })
        .collect()
}
