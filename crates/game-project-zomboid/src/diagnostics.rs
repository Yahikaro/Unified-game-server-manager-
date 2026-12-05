//! Project Zomboid specific diagnostics.
//!
//! Every check returns findings with a stable code (localization key `pz.diag.<code>`), severity,
//! parameters and, where safe, a proposed fix. Checks are read-only: they never modify files.
//! Port checks briefly bind the port to see whether it is free (and release it immediately).

use crate::ini::IniDocument;
use crate::mods::{ModCatalog, ModIssue, ModSet};
use crate::paths::{has_non_ascii, DataLayout, InstallLayout};
use crate::schema;
use crate::version::PzVersion;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use crate::mods::Severity;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fix", rename_all = "snake_case")]
pub enum Fix {
    /// Run SteamCMD `app_update 380870 validate` (needs a backup first? no: install dir only).
    ValidateInstall,
    /// Set ini keys to these values (shown as a plan, confirmed by the user, backup first).
    SetIni { values: Vec<(String, String)> },
    /// Reorder `Mods=` to the suggested order.
    ReorderMods { order: Vec<String> },
    /// Add Workshop items to `WorkshopItems=`.
    AddWorkshopItems { items: Vec<u64> },
    /// Change memory (`-Xmx`) in the instance config.
    SetMemory { memory_mb: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub code: String,
    pub severity: Severity,
    pub params: BTreeMap<String, String>,
    pub fix: Option<Fix>,
}

impl Finding {
    fn new(code: &str, severity: Severity) -> Self {
        Self {
            code: code.into(),
            severity,
            params: BTreeMap::new(),
            fix: None,
        }
    }
    fn p(mut self, k: &str, v: impl ToString) -> Self {
        self.params.insert(k.into(), v.to_string());
        self
    }
    fn fix(mut self, f: Fix) -> Self {
        self.fix = Some(f);
        self
    }
}

/// Abstracts port probing so checks are testable.
pub trait PortProbe {
    fn udp_free(&self, port: u16) -> bool;
    fn tcp_free(&self, port: u16) -> bool;
}

pub struct SystemPortProbe;
impl PortProbe for SystemPortProbe {
    fn udp_free(&self, port: u16) -> bool {
        std::net::UdpSocket::bind(("0.0.0.0", port)).is_ok()
    }
    fn tcp_free(&self, port: u16) -> bool {
        std::net::TcpListener::bind(("0.0.0.0", port)).is_ok()
    }
}

pub struct Context<'a> {
    pub install: &'a InstallLayout,
    pub data: &'a DataLayout,
    pub ini: Option<&'a IniDocument>,
    pub game_version: Option<PzVersion>,
    pub memory_mb: u32,
    pub total_ram_mb: u64,
    /// Is this server currently running (then its own ports are expected to be busy)?
    pub running: bool,
    /// Ports used by other UGSM servers: (server name, port).
    pub other_servers_ports: Vec<(String, u16)>,
    pub no_steam: bool,
    pub mods: Option<(&'a ModSet, &'a ModCatalog)>,
    /// Events from the last run's output (for crash analysis).
    pub last_run_events: &'a [crate::output::OutputEvent],
}

pub fn run(ctx: &Context, probe: &dyn PortProbe) -> Vec<Finding> {
    let mut out = Vec::new();
    install_checks(ctx, &mut out);
    path_checks(ctx, &mut out);
    if let Some(ini) = ctx.ini {
        ini_checks(ctx, ini, &mut out);
        port_checks(ctx, ini, probe, &mut out);
    } else {
        out.push(Finding::new("not_initialized", Severity::Info));
    }
    memory_checks(ctx, &mut out);
    if let Some((set, cat)) = ctx.mods {
        mod_checks(ctx, set, cat, &mut out);
    }
    last_run_checks(ctx, &mut out);
    out
}

fn install_checks(ctx: &Context, out: &mut Vec<Finding>) {
    for (code, p) in [
        ("missing_java", ctx.install.java_exe()),
        ("missing_game_jar", ctx.install.game_jar()),
    ] {
        if !p.is_file() {
            out.push(
                Finding::new(code, Severity::Error)
                    .p("path", p.display())
                    .fix(Fix::ValidateInstall),
            );
        }
    }
}

fn path_checks(ctx: &Context, out: &mut Vec<Finding>) {
    for (what, p) in [("install", &ctx.install.root), ("data", &ctx.data.root)] {
        if has_non_ascii(p) {
            out.push(
                Finding::new("non_ascii_path", Severity::Warning)
                    .p("which", what)
                    .p("path", p.display()),
            );
        }
    }
    if let Ok(m) = std::fs::metadata(&ctx.data.root) {
        if m.permissions().readonly() {
            out.push(
                Finding::new("data_dir_readonly", Severity::Error)
                    .p("path", ctx.data.root.display()),
            );
        }
    }
}

fn ini_checks(ctx: &Context, ini: &IniDocument, out: &mut Vec<Finding>) {
    for k in ini.duplicate_keys() {
        out.push(Finding::new("ini_duplicate_key", Severity::Warning).p("key", k));
    }
    for (k, v) in ini.entries() {
        if let Err(e) = schema::validate(&k, &v) {
            let mut f = Finding::new("ini_invalid_value", Severity::Error)
                .p("key", &k)
                .p("value", &v)
                .p("expected", e);
            if let Some(fd) = schema::field(&k) {
                f = f.fix(Fix::SetIni {
                    values: vec![(k.clone(), fd.default.to_string())],
                });
            }
            out.push(f);
        }
    }
    let get = |k: &str| ini.get(k).unwrap_or("").trim().to_string();
    if get("Public") == "true" && get("Password").is_empty() && get("Open") != "false" {
        out.push(Finding::new("public_without_password", Severity::Warning));
    }
    if get("RCONPassword").is_empty() {
        out.push(Finding::new("rcon_disabled", Severity::Info));
    }
    if let Ok(n) = get("MaxPlayers").parse::<u32>() {
        if n > 32 {
            // The game itself warns about this in the ini comment.
            out.push(Finding::new("many_players", Severity::Info).p("players", n));
        }
    }
    if ctx.no_steam && !get("WorkshopItems").is_empty() {
        out.push(Finding::new("workshop_without_steam", Severity::Error));
    }
}

fn port_checks(ctx: &Context, ini: &IniDocument, probe: &dyn PortProbe, out: &mut Vec<Finding>) {
    let ports = schema::ports(ini);
    if ports.game == ports.udp {
        out.push(
            Finding::new("port_same", Severity::Error)
                .p("port", ports.game)
                .fix(Fix::SetIni {
                    values: vec![("UDPPort".into(), (ports.game.saturating_add(1)).to_string())],
                }),
        );
    }
    let mut mine = vec![
        ("DefaultPort", ports.game, true),
        ("UDPPort", ports.udp, true),
    ];
    if let Some(r) = ports.rcon {
        mine.push(("RCONPort", r, false));
    }
    for (key, port, udp) in mine {
        if let Some((other, _)) = ctx.other_servers_ports.iter().find(|(_, p)| *p == port) {
            out.push(
                Finding::new("port_used_by_server", Severity::Error)
                    .p("key", key)
                    .p("port", port)
                    .p("server", other),
            );
            continue;
        }
        if !ctx.running {
            let free = if udp {
                probe.udp_free(port)
            } else {
                probe.tcp_free(port)
            };
            if !free {
                out.push(
                    Finding::new("port_busy", Severity::Error)
                        .p("key", key)
                        .p("port", port)
                        .p("proto", if udp { "udp" } else { "tcp" }),
                );
            }
        }
    }
}

fn memory_checks(ctx: &Context, out: &mut Vec<Finding>) {
    if ctx.total_ram_mb > 0 {
        let limit = ctx.total_ram_mb.saturating_sub(2048);
        if ctx.memory_mb as u64 > limit {
            out.push(
                Finding::new("memory_too_high", Severity::Error)
                    .p("memory_mb", ctx.memory_mb)
                    .p("total_mb", ctx.total_ram_mb)
                    .fix(Fix::SetMemory {
                        memory_mb: ((limit * 3 / 4) / 512 * 512) as u32,
                    }),
            );
        }
    }
    if ctx.memory_mb < 3072 {
        out.push(Finding::new("memory_low", Severity::Warning).p("memory_mb", ctx.memory_mb));
    }
}

fn mod_checks(ctx: &Context, set: &ModSet, cat: &ModCatalog, out: &mut Vec<Finding>) {
    let issues = crate::mods::validate(set, cat, ctx.game_version);
    let mut missing_items = Vec::new();
    let mut order_problem = false;
    for i in &issues {
        let mut f = Finding::new(&format!("mods.{}", issue_code(i)), i.severity());
        if let Ok(serde_json::Value::Object(m)) = serde_json::to_value(i) {
            for (k, v) in m {
                if k != "code" {
                    f = f.p(
                        &k,
                        v.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| v.to_string()),
                    );
                }
            }
        }
        match i {
            ModIssue::ItemNotListed { item, .. } => missing_items.push(*item),
            ModIssue::LoadOrder { .. } => order_problem = true,
            _ => {}
        }
        out.push(f);
    }
    if !missing_items.is_empty() {
        missing_items.sort();
        missing_items.dedup();
        out.push(Finding::new("mods.fix_workshop_items", Severity::Info).fix(
            Fix::AddWorkshopItems {
                items: missing_items,
            },
        ));
    }
    if order_problem {
        match crate::mods::suggest_load_order(&set.mods, cat) {
            Ok(order) => out.push(
                Finding::new("mods.fix_order", Severity::Info).fix(Fix::ReorderMods { order }),
            ),
            Err(cycle) => out.push(
                Finding::new("mods.order_cycle", Severity::Error).p("mods", cycle.join(", ")),
            ),
        }
    }
}

fn issue_code(i: &ModIssue) -> String {
    serde_json::to_value(i)
        .ok()
        .and_then(|v| v.get("code").and_then(|c| c.as_str()).map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
}

fn last_run_checks(ctx: &Context, out: &mut Vec<Finding>) {
    use crate::output::OutputEvent::*;
    for e in ctx.last_run_events {
        match e {
            OutOfMemory => {
                let suggested =
                    ((ctx.memory_mb as u64 + 2048).min(ctx.total_ram_mb.saturating_sub(3072)) / 512
                        * 512) as u32;
                out.push(Finding::new("crash_out_of_memory", Severity::Error).fix(
                    Fix::SetMemory {
                        memory_mb: suggested.max(ctx.memory_mb),
                    },
                ));
            }
            PortInUse { message } => {
                out.push(Finding::new("crash_port_in_use", Severity::Error).p("message", message))
            }
            StartFailed { message } => {
                out.push(Finding::new("start_failed", Severity::Error).p("message", message))
            }
            WorkshopError { message } => {
                out.push(Finding::new("workshop_error", Severity::Error).p("message", message))
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::ServerName;

    struct Busy(Vec<u16>);
    impl PortProbe for Busy {
        fn udp_free(&self, p: u16) -> bool {
            !self.0.contains(&p)
        }
        fn tcp_free(&self, p: u16) -> bool {
            !self.0.contains(&p)
        }
    }

    #[test]
    fn finds_problems() {
        let dir = tempfile::tempdir().unwrap();
        let install = InstallLayout::new(dir.path().join("pz"));
        let data = DataLayout::new(dir.path().join("data"), ServerName::new("s").unwrap());
        std::fs::create_dir_all(&data.root).unwrap();
        let ini = IniDocument::parse("Public=true\nPassword=\nMaxPlayers=300\nDefaultPort=16261\nUDPPort=16261\nRCONPassword=x\nRCONPort=27015\nPVP=maybe\n");
        let events = [crate::output::OutputEvent::OutOfMemory];
        let ctx = Context {
            install: &install,
            data: &data,
            ini: Some(&ini),
            game_version: Some(PzVersion::new(42, 22, 2)),
            memory_mb: 30000,
            total_ram_mb: 16384,
            running: false,
            other_servers_ports: vec![("other".into(), 27015)],
            no_steam: false,
            mods: None,
            last_run_events: &events,
        };
        let f = run(&ctx, &Busy(vec![16261]));
        let codes: Vec<&str> = f.iter().map(|x| x.code.as_str()).collect();
        for c in [
            "missing_java",
            "missing_game_jar",
            "ini_invalid_value",
            "public_without_password",
            "port_same",
            "port_busy",
            "port_used_by_server",
            "memory_too_high",
            "crash_out_of_memory",
        ] {
            assert!(codes.contains(&c), "missing {c} in {codes:?}");
        }
        assert!(!codes.contains(&"rcon_disabled"));
        let pvp = f
            .iter()
            .find(|x| x.code == "ini_invalid_value" && x.params["key"] == "PVP")
            .unwrap();
        assert_eq!(
            pvp.fix,
            Some(Fix::SetIni {
                values: vec![("PVP".into(), "true".into())]
            })
        );
    }
}
