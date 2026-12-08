//! Valheim dedicated server. Spec: `docs/adapters/valheim.md`.
//!
//! Instance layout:
//! * `server/` — the dedicated server from SteamCMD (app 896660), plus BepInEx when used;
//! * `save/`   — passed as `-savedir`: worlds, `adminlist.txt`, `bannedlist.txt`, `permittedlist.txt`;
//! * `.ugsm/`  — UGSM's manifest.
//!
//! The server has no config file and no console commands: settings are
//! command-line arguments kept in `instance.json`, admin commands are typed
//! in-game (F5) by players listed in `adminlist.txt`, and the only safe stop
//! is Ctrl+C (the world is saved on that signal; killing the process loses
//! everything since the last autosave).

pub mod bepinex;
pub mod maintenance;
pub mod mods;
pub mod output;
pub mod settings;
pub mod thunderstore;
pub mod worlds;

use crate::adapter::config::*;
use crate::adapter::console::*;
use crate::adapter::install::*;
use crate::adapter::lifecycle::*;
use crate::adapter::maintenance::{BackupProvider, DiagnosticsProvider};
use crate::adapter::mods::ModPlatform;
use crate::adapter::versions::{GameVersion, Variant, VersionCatalog};
use crate::adapter::*;
use crate::instance::{InstanceManifest, LoaderInfo};
use crate::net::{BoxFuture, Fetcher};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use settings::{KEEP, MODIFIERS, PRESETS, Settings, WORLD_KEYS};
use std::path::Path;
use std::time::Duration;

pub const GAME_ID: &str = "valheim";
/// Valheim Dedicated Server on Steam (anonymous download).
pub const DS_APP_ID: u32 = 896660;
/// The game's own app id; the server needs it in `SteamAppId` to start.
pub const GAME_APP_ID: &str = "892970";
pub const VARIANT_VANILLA: &str = "vanilla";
pub const VARIANT_BEPINEX: &str = "bepinex";
/// SteamCMD always installs the current public build.
pub const VERSION_LATEST: &str = "latest";

pub mod layout {
    pub const SERVER_DIR: &str = "server";
    pub const SAVE_DIR: &str = "save";

    pub fn server_exe(windows: bool) -> &'static str {
        if windows {
            "valheim_server.exe"
        } else {
            "valheim_server.x86_64"
        }
    }
}

/// Adapter data kept in `instance.json` → `"valheim"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ValheimData {
    /// The server was set up with BepInEx.
    pub bepinex: bool,
    /// BepInExPack version installed by UGSM, if any.
    #[serde(default)]
    pub bepinex_version: Option<String>,
}

impl ValheimData {
    pub fn from_instance(inst: &InstanceManifest) -> Self {
        inst.extra
            .get(GAME_ID)
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }
}

pub fn settings_of(inst: &InstanceManifest) -> Settings {
    Settings::from_values(&inst.name, &inst.config.basic)
}

pub struct Valheim {
    descriptor: GameDescriptor,
}

impl Default for Valheim {
    fn default() -> Self {
        Self::new()
    }
}

impl Valheim {
    pub fn new() -> Self {
        Self {
            descriptor: GameDescriptor {
                id: GAME_ID.into(),
                title_key: "games.valheim.title".into(),
                artwork: GAME_ID.into(),
                accent: Rgb(0xc8, 0x8a, 0x3c),
                limitations: [
                    "games.valheim.limitations.no_console",
                    "games.valheim.limitations.ctrl_c",
                    "games.valheim.limitations.live_backup",
                ]
                .into_iter()
                .map(|k| Limitation { key: k.into() })
                .collect(),
                requirements: ResourceProfile {
                    min_ram_mb: 2048,
                    recommended_ram_mb: 4096,
                    ram_per_player_mb: 256,
                    min_disk_mb: 2048,
                },
                adapter_version: "0.1.0".into(),
            },
        }
    }
}

impl GameAdapter for Valheim {
    fn descriptor(&self) -> &GameDescriptor {
        &self.descriptor
    }
    fn lifecycle(&self) -> &dyn Lifecycle {
        self
    }
    fn installer(&self) -> Option<&dyn Installer> {
        Some(self)
    }
    fn versions(&self) -> Option<&dyn VersionCatalog> {
        Some(self)
    }
    fn config(&self) -> Option<&dyn ConfigSchema> {
        Some(self)
    }
    fn output_parser(&self) -> Option<&dyn OutputParser> {
        Some(self)
    }
    fn mods(&self) -> Option<&dyn ModPlatform> {
        Some(self)
    }
    fn backups(&self) -> Option<&dyn BackupProvider> {
        Some(self)
    }
    fn diagnostics(&self) -> Option<&dyn DiagnosticsProvider> {
        Some(self)
    }
    // No `console()`: the dedicated server does not read commands from stdin.
    // No `save_control()`: a save cannot be triggered from outside the game.
}

fn first_problem(s: &Settings) -> crate::Result<()> {
    match s.problems().first() {
        Some(p) => Err(crate::Error::op(p.code(), format!("{p:?}"))),
        None => Ok(()),
    }
}

impl Lifecycle for Valheim {
    fn launch_spec(&self, inst: &InstanceManifest, ctx: &LaunchContext) -> crate::Result<LaunchSpec> {
        let windows = cfg!(windows);
        let s = settings_of(inst);
        first_problem(&s)?;
        let server = ctx.instance_root.join(layout::SERVER_DIR);
        let program = server.join(layout::server_exe(windows));
        if !program.is_file() {
            return Err(crate::Error::op("valheim.not_installed", program.display().to_string()));
        }
        let save = ctx.instance_root.join(layout::SAVE_DIR);
        std::fs::create_dir_all(&save).map_err(|e| crate::Error::io(&save, e))?;
        let mut args = s.args(&save);
        args.extend(inst.config.advanced.extra_args.iter().cloned());

        let mut env = inst.config.advanced.env.clone();
        env.insert("SteamAppId".into(), GAME_APP_ID.into());
        if !windows {
            // The Linux binary loads steamclient.so from its folder and linux64/.
            let mut lib = vec![server.display().to_string(), server.join("linux64").display().to_string()];
            if bepinex::status(&server, false).state == bepinex::LoaderState::Ready {
                lib.insert(0, server.join("doorstop_libs").display().to_string());
                env.extend(bepinex::linux_env(&server));
            }
            if let Some(prev) = env.get("LD_LIBRARY_PATH").filter(|p| !p.is_empty()) {
                lib.push(prev.clone());
            }
            env.insert("LD_LIBRARY_PATH".into(), lib.join(":"));
        }
        Ok(LaunchSpec {
            program,
            args,
            working_dir: server,
            env,
        })
    }

    fn stop_strategy(&self, _: &InstanceManifest) -> StopStrategy {
        // The world is written on Ctrl+C; big worlds take a while.
        StopStrategy::CtrlC {
            timeout: Duration::from_secs(120),
        }
    }

    fn readiness(&self, _: &InstanceManifest) -> Readiness {
        Readiness::OutputContains {
            text: output::READY_MARKER.into(),
        }
    }
}

impl Installer for Valheim {
    fn plan(&self, _: &InstallRequest) -> crate::Result<InstallPlan> {
        Ok(base_plan())
    }

    fn plan_async<'a>(
        &'a self,
        _req: &'a InstallRequest,
        opts: &'a InstallOptions,
        f: &'a dyn Fetcher,
    ) -> BoxFuture<'a, crate::Result<InstallPlan>> {
        Box::pin(async move {
            let mut plan = base_plan();
            match opts.variant.as_deref().unwrap_or(VARIANT_VANILLA) {
                VARIANT_VANILLA => {}
                VARIANT_BEPINEX => {
                    let (ns, name) = thunderstore::BEPINEX_PACK;
                    let pkg: thunderstore::Package = crate::net::get_json(f, &thunderstore::package_url(ns, name)).await?;
                    plan.steps.push(InstallStep::Extract {
                        url: pkg.latest.download_url,
                        sha256: None,
                        subdir: Some(bepinex::PACK_SUBDIR.into()),
                        dest: layout::SERVER_DIR.into(),
                    });
                    plan.download_bytes = plan.download_bytes.map(|b| b + 1024 * 1024);
                }
                other => {
                    return Err(crate::Error::InvalidInput {
                        field: "variant",
                        reason: format!("unknown Valheim variant {other}"),
                    });
                }
            }
            Ok(plan)
        })
    }

    fn init_instance(&self, inst: &mut InstanceManifest, plan: &InstallPlan, opts: &InstallOptions) {
        let bepinex = opts.variant.as_deref() == Some(VARIANT_BEPINEX);
        let version = plan.steps.iter().find_map(|s| match s {
            InstallStep::Extract { url, .. } => version_from_download_url(url),
            _ => None,
        });
        if bepinex {
            inst.version.loader = Some(LoaderInfo {
                kind: "bepinex".into(),
                version: version.clone().unwrap_or_default(),
            });
        }
        inst.version.game = Some(VERSION_LATEST.into());
        let data = ValheimData {
            bepinex,
            bepinex_version: version,
        };
        inst.extra
            .insert(GAME_ID.into(), serde_json::to_value(data).unwrap_or(Value::Null));
    }
}

/// `https://thunderstore.io/package/download/<ns>/<name>/<version>/` → `<version>`.
pub fn version_from_download_url(url: &str) -> Option<String> {
    let last = url.trim_end_matches('/').rsplit('/').next()?;
    (last.chars().next()?.is_ascii_digit() && last.contains('.')).then(|| last.to_string())
}

fn base_plan() -> InstallPlan {
    InstallPlan {
        steps: vec![InstallStep::SteamCmd {
            app_id: DS_APP_ID,
            branch: None,
            dir: layout::SERVER_DIR.into(),
        }],
        // The dedicated server is about 1 GB on Steam.
        download_bytes: Some(1100 * 1024 * 1024),
        disk_bytes: Some(2 * 1024 * 1024 * 1024),
        agreements: vec![],
    }
}

impl VersionCatalog for Valheim {
    fn variants(&self) -> Vec<Variant> {
        [VARIANT_VANILLA, VARIANT_BEPINEX]
            .into_iter()
            .map(|v| Variant {
                id: v.into(),
                label_key: format!("games.valheim.variant.{v}"),
                hint_key: format!("games.valheim.variant.{v}_hint"),
            })
            .collect()
    }

    fn list<'a>(&'a self, _variant: Option<&'a str>, _f: &'a dyn Fetcher) -> BoxFuture<'a, crate::Result<Vec<GameVersion>>> {
        // SteamCMD offers only the current public build anonymously; older
        // builds need a Steam login and beta branch passwords.
        Box::pin(async move {
            Ok(vec![GameVersion {
                id: VERSION_LATEST.into(),
                stable: true,
            }])
        })
    }
}

fn field(id: &str, kind: FieldKind, level: ConfigLevel, default: Value) -> ConfigField {
    ConfigField {
        id: id.into(),
        label_key: format!("config.valheim.{id}"),
        kind,
        level,
        location: FieldLocation::LaunchArgument,
        default,
        needs_restart: true,
    }
}

fn choice(first: &str, rest: &[&str]) -> FieldKind {
    FieldKind::Choice {
        options: std::iter::once(first).chain(rest.iter().copied()).map(String::from).collect(),
    }
}

pub fn fields_for(instance_name: &str) -> Vec<ConfigField> {
    use ConfigLevel::*;
    let d = settings::defaults(instance_name);
    let int = |min, max, unit: Option<&str>| FieldKind::Integer {
        min,
        max,
        unit: unit.map(String::from),
    };
    let mut out = vec![
        field(
            "server_name",
            FieldKind::Text {
                max_len: settings::MAX_NAME_LEN as u32,
                secret: false,
            },
            Basic,
            d["server_name"].clone(),
        ),
        field(
            "world",
            FieldKind::Text {
                max_len: settings::MAX_WORLD_LEN as u32,
                secret: false,
            },
            Basic,
            d["world"].clone(),
        ),
        field(
            "password",
            FieldKind::Text {
                max_len: 64,
                secret: true,
            },
            Basic,
            d["password"].clone(),
        ),
        field("port", FieldKind::Port, Basic, d["port"].clone()),
        field("public", FieldKind::Bool, Basic, d["public"].clone()),
        field("crossplay", FieldKind::Bool, Basic, d["crossplay"].clone()),
        field("preset", choice(KEEP, PRESETS), Basic, d["preset"].clone()),
    ];
    for (name, values) in MODIFIERS {
        let id = format!("modifier_{name}");
        out.push(field(&id, choice(KEEP, values), Advanced, d[&id].clone()));
    }
    for key in WORLD_KEYS {
        let id = format!("key_{key}");
        out.push(field(&id, FieldKind::Bool, Advanced, d[&id].clone()));
    }
    out.extend([
        field(
            "save_interval_min",
            int(1, 240, Some("min")),
            Advanced,
            d["save_interval_min"].clone(),
        ),
        field("backups", int(0, 50, None), Advanced, d["backups"].clone()),
        field(
            "backup_short_min",
            int(1, 10080, Some("min")),
            Advanced,
            d["backup_short_min"].clone(),
        ),
        field(
            "backup_long_min",
            int(1, 43200, Some("min")),
            Advanced,
            d["backup_long_min"].clone(),
        ),
        field(
            "instance_id",
            FieldKind::Text {
                max_len: 32,
                secret: false,
            },
            Advanced,
            d["instance_id"].clone(),
        ),
    ]);
    out
}

impl ConfigSchema for Valheim {
    fn fields(&self, inst: &InstanceManifest) -> crate::Result<Vec<ConfigField>> {
        Ok(fields_for(&inst.name))
    }

    fn read(&self, inst: &InstanceManifest, _root: &Path) -> crate::Result<ConfigValues> {
        let mut v = settings::defaults(&inst.name);
        for f in fields_for(&inst.name) {
            if let Some(x) = inst.config.basic.get(&f.id) {
                v.insert(f.id, x.clone());
            }
        }
        Ok(v)
    }

    fn plan_write(&self, inst: &InstanceManifest, _root: &Path, values: &ConfigValues) -> crate::Result<ChangePlan> {
        let fields = fields_for(&inst.name);
        for f in &fields {
            if let Some(v) = values.get(&f.id) {
                crate::adapters::minecraft::validate_value(&f.kind, v).map_err(|reason| crate::Error::InvalidInput {
                    field: "config",
                    reason: format!("{}: {reason}", f.id),
                })?;
            }
        }
        // Validate the combination the server would start with.
        let mut merged = inst.config.basic.clone();
        for (k, v) in values {
            merged.insert(k.clone(), v.clone());
        }
        first_problem(&Settings::from_values(&inst.name, &merged))?;
        // Nothing to write to files: values live in instance.json.
        Ok(ChangePlan::default())
    }
}

impl OutputParser for Valheim {
    fn parse_line(&self, line: &str) -> Option<OutputEvent> {
        output::parse_line(line)
    }
}

/// Convenience used by tests and the future backup/diagnostics glue.
pub fn uses_bepinex(inst: &InstanceManifest, root: &Path) -> bool {
    ValheimData::from_instance(inst).bepinex
        || bepinex::status(&root.join(layout::SERVER_DIR), cfg!(windows)).state != bepinex::LoaderState::Absent
}

#[cfg(test)]
mod tests;
