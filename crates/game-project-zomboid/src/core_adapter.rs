//! `ugsm_core::adapter::GameAdapter` implementation for Project Zomboid.
//!
//! Instance layout (everything under the instance root, nothing in the user's own
//! `%USERPROFILE%\Zomboid`):
//! ```text
//! <instance root>/
//!   .ugsm/instance.json
//!   server/   SteamCMD install of app 380870 (+ Workshop downloads)
//!   data/     -cachedir: Server/<name>.ini, Saves/, db/, Logs/
//! ```
//! Adapter-specific manifest fields live in `instance.extra["project_zomboid"]`:
//! `{ "server_name": "ugsm", "branch": "public", "admin_password": null }`.
//! Memory is `instance.config.basic["memory_mb"]` (a launch argument, not a file value).

use crate::{descriptor, ini::IniDocument, launch, output, paths, schema, version::PzVersion};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use ugsm_core::adapter::config::{
    ChangePlan, ConfigField, ConfigLevel, ConfigSchema, ConfigValues, FieldKind, FieldLocation, FileChange, FileFormat,
};
use ugsm_core::adapter::console::{ConsoleInput, OutputEvent, OutputParser, SaveControl, SuggestedCommand};
use ugsm_core::adapter::install::{InstallOptions, InstallPlan, InstallRequest, InstallStep, Installer};
use ugsm_core::adapter::lifecycle::{LaunchContext, LaunchSpec, Lifecycle, Readiness, StopStrategy};
use ugsm_core::adapter::{GameAdapter, GameDescriptor, Limitation, ResourceProfile, Rgb};
use ugsm_core::instance::InstanceManifest;

pub const INSTALL_DIR: &str = "server";
pub const DATA_DIR: &str = "data";
pub const DEFAULT_SERVER_NAME: &str = "ugsm";
const EXTRA_KEY: &str = "project_zomboid";
const MEMORY_FIELD: &str = "memory_mb";

pub(crate) fn err(e: crate::Error) -> ugsm_core::Error {
    match e {
        crate::Error::Io { path, source } => ugsm_core::Error::io(path, source),
        other => {
            let code = match &other {
                crate::Error::Parse { .. } => "project-zomboid.parse",
                crate::Error::InvalidValue { .. } => "project-zomboid.invalid_value",
                crate::Error::Rcon(_) => "project-zomboid.rcon",
                crate::Error::NotFound(_) => "project-zomboid.not_found",
                crate::Error::Workshop(_) => "project-zomboid.workshop",
                crate::Error::Io { .. } => unreachable!(),
            };
            ugsm_core::Error::Adapter {
                game: descriptor::GAME_ID,
                code,
                message: other.to_string(),
            }
        }
    }
}

pub(crate) fn invalid(msg: impl Into<String>) -> ugsm_core::Error {
    ugsm_core::Error::Adapter {
        game: descriptor::GAME_ID,
        code: "project-zomboid.invalid_value",
        message: msg.into(),
    }
}

/// Adapter-specific settings stored in the instance manifest.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PzInstanceSettings {
    pub server_name: Option<String>,
    pub branch: Option<String>,
    pub admin_password: Option<String>,
}

impl PzInstanceSettings {
    pub fn from_manifest(m: &InstanceManifest) -> Self {
        let o = m.extra.get(EXTRA_KEY);
        let s = |k: &str| {
            o.and_then(|v| v.get(k))
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|s| !s.is_empty())
        };
        Self {
            server_name: s("server_name"),
            branch: s("branch"),
            admin_password: s("admin_password"),
        }
    }
}

pub fn install_layout(root: &Path) -> paths::InstallLayout {
    paths::InstallLayout::new(root.join(INSTALL_DIR))
}

pub fn data_layout(m: &InstanceManifest, root: &Path) -> ugsm_core::Result<paths::DataLayout> {
    let name = PzInstanceSettings::from_manifest(m)
        .server_name
        .unwrap_or_else(|| DEFAULT_SERVER_NAME.into());
    Ok(paths::DataLayout::new(
        root.join(DATA_DIR),
        paths::ServerName::new(&name).map_err(err)?,
    ))
}

pub(crate) fn ini_rel_path(m: &InstanceManifest) -> ugsm_core::Result<PathBuf> {
    let name = PzInstanceSettings::from_manifest(m)
        .server_name
        .unwrap_or_else(|| DEFAULT_SERVER_NAME.into());
    paths::ServerName::new(&name).map_err(err)?;
    Ok(PathBuf::from(DATA_DIR).join("Server").join(format!("{name}.ini")))
}

pub struct ProjectZomboid {
    descriptor: GameDescriptor,
    pub(crate) workshop: std::sync::Arc<dyn crate::workshop::WorkshopBackend>,
}

impl ProjectZomboid {
    /// Adapter with Steam access through `workshop` (see [`crate::workshop::SystemWorkshop`]).
    pub fn with_workshop(workshop: std::sync::Arc<dyn crate::workshop::WorkshopBackend>) -> Self {
        Self { workshop, ..Self::new() }
    }

    /// Adapter without Steam access: mods work from what is already downloaded.
    pub fn new() -> Self {
        Self {
            workshop: std::sync::Arc::new(crate::workshop::OfflineWorkshop),
            descriptor: GameDescriptor {
                id: descriptor::GAME_ID.into(),
                title_key: format!("games.{}.title", descriptor::GAME_ID),
                artwork: descriptor::GAME_ID.into(),
                // Muted blood red of the PZ key art.
                accent: Rgb(0xb3, 0x2d, 0x2e),
                limitations: descriptor::LIMITATIONS
                    .iter()
                    .map(|k| Limitation {
                        key: format!("games.{}.limitations.{k}", descriptor::GAME_ID),
                    })
                    .collect(),
                requirements: ResourceProfile {
                    min_ram_mb: descriptor::RESOURCES.min_ram_mb,
                    recommended_ram_mb: descriptor::RESOURCES.recommended_ram_mb,
                    ram_per_player_mb: 256,
                    min_disk_mb: descriptor::RESOURCES.install_size_mb,
                },
                adapter_version: descriptor::ADAPTER_VERSION.into(),
            },
        }
    }
}

impl Default for ProjectZomboid {
    fn default() -> Self {
        Self::new()
    }
}

/// Steam branches of the server app: the wizard's "version" step. `public` is
/// the default branch, `unstable` the beta (Build 42), `legacy41` the old Build 41.
impl ugsm_core::adapter::versions::VersionCatalog for ProjectZomboid {
    fn variants(&self) -> Vec<ugsm_core::adapter::versions::Variant> {
        Vec::new()
    }

    fn list<'a>(
        &'a self,
        _variant: Option<&'a str>,
        _fetcher: &'a dyn ugsm_core::net::Fetcher,
    ) -> ugsm_core::net::BoxFuture<'a, ugsm_core::Result<Vec<ugsm_core::adapter::versions::GameVersion>>> {
        use ugsm_core::adapter::versions::GameVersion;
        Box::pin(async {
            Ok(["public", "unstable", "legacy41"]
                .into_iter()
                .map(|id| GameVersion {
                    id: id.into(),
                    stable: id != "unstable",
                })
                .collect())
        })
    }
}

impl GameAdapter for ProjectZomboid {
    fn descriptor(&self) -> &GameDescriptor {
        &self.descriptor
    }
    fn lifecycle(&self) -> &dyn Lifecycle {
        self
    }
    fn installer(&self) -> Option<&dyn Installer> {
        Some(self)
    }
    fn versions(&self) -> Option<&dyn ugsm_core::adapter::versions::VersionCatalog> {
        Some(self)
    }
    fn config(&self) -> Option<&dyn ConfigSchema> {
        Some(self)
    }
    fn console(&self) -> Option<&dyn ConsoleInput> {
        Some(self)
    }
    fn output_parser(&self) -> Option<&dyn OutputParser> {
        Some(self)
    }
    fn save_control(&self) -> Option<&dyn SaveControl> {
        Some(self)
    }
    fn backups(&self) -> Option<&dyn ugsm_core::adapter::BackupProvider> {
        Some(self)
    }
    fn diagnostics(&self) -> Option<&dyn ugsm_core::adapter::DiagnosticsProvider> {
        Some(self)
    }
    fn mods(&self) -> Option<&dyn ugsm_core::adapter::ModPlatform> {
        Some(self)
    }
}

// ----------------------------------------------------------------------------------------------
// Lifecycle
// ----------------------------------------------------------------------------------------------

pub(crate) fn memory_mb(m: &InstanceManifest) -> u32 {
    m.config
        .basic
        .get(MEMORY_FIELD)
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .unwrap_or(4096)
}

impl Lifecycle for ProjectZomboid {
    fn launch_spec(&self, m: &InstanceManifest, ctx: &LaunchContext) -> ugsm_core::Result<LaunchSpec> {
        let install = install_layout(&ctx.instance_root);
        let data = data_layout(m, &ctx.instance_root)?;
        let settings = PzInstanceSettings::from_manifest(m);
        // Advanced extra args: JVM options start with `-X`/`-D`/`--`; everything else goes to the game.
        let (jvm, game): (Vec<String>, Vec<String>) = m
            .config
            .advanced
            .extra_args
            .iter()
            .cloned()
            .partition(|a| a.starts_with("-X") || a.starts_with("-D") || a.starts_with("--"));
        let opts = launch::LaunchOptions {
            memory_mb: memory_mb(m),
            extra_jvm_args: jvm,
            extra_game_args: game,
            admin_password: settings.admin_password,
            ..Default::default()
        };
        let template = launch::load_template(&install);
        let spec = launch::build_launch_spec(&install, &data, &template, &opts).map_err(err)?;
        // Core LaunchSpec only sets variables; clear the JVM-wide option variables by setting them empty,
        // which the JVM treats as "no options".
        let mut env: BTreeMap<String, String> = spec
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone().unwrap_or_default()))
            .collect();
        env.extend(m.config.advanced.env.clone());
        Ok(LaunchSpec {
            program: spec.program,
            args: spec.args,
            working_dir: spec.cwd,
            env,
        })
    }

    fn stop_strategy(&self, _: &InstanceManifest) -> StopStrategy {
        match launch::stop_strategy(false) {
            launch::StopStrategy::StdinCommand { command, timeout } => StopStrategy::StdinCommand { command, timeout },
            launch::StopStrategy::Rcon { command, timeout } => StopStrategy::Rcon { command, timeout },
        }
    }

    fn readiness(&self, _: &InstanceManifest) -> Readiness {
        // Documented marker; to be confirmed on a real B42 dedicated server (spec, "Open checks").
        Readiness::OutputContains {
            text: "SERVER STARTED".into(),
        }
    }
}

// ----------------------------------------------------------------------------------------------
// Installer
// ----------------------------------------------------------------------------------------------

impl Installer for ProjectZomboid {
    fn plan(&self, req: &InstallRequest) -> ugsm_core::Result<InstallPlan> {
        // `version` carries the Steam branch for SteamCMD games (`public`, `legacy41`, ...).
        let branch = req.version.clone().filter(|b| !b.is_empty() && b != "public");
        if let Some(b) = &branch
            && !b
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        {
            return Err(invalid(format!("invalid Steam branch {b:?}")));
        }
        Ok(InstallPlan {
            steps: vec![InstallStep::SteamCmd {
                app_id: crate::SERVER_APP_ID,
                branch,
                dir: req.instance_root.join(INSTALL_DIR),
            }],
            download_bytes: None,
            disk_bytes: Some(descriptor::RESOURCES.install_size_mb as u64 * 1024 * 1024),
            agreements: vec![],
        })
    }

    fn init_instance(&self, instance: &mut InstanceManifest, plan: &InstallPlan, _options: &InstallOptions) {
        let branch = plan.steps.iter().find_map(|s| match s {
            InstallStep::SteamCmd { branch, .. } => Some(branch.clone().unwrap_or_else(|| "public".into())),
            _ => None,
        });
        let entry = instance.extra.entry(EXTRA_KEY.to_string()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        let obj = entry.as_object_mut().expect("object");
        obj.entry("server_name").or_insert_with(|| json!(DEFAULT_SERVER_NAME));
        if let Some(b) = branch {
            obj.insert("branch".into(), json!(b));
        }
        instance
            .config
            .basic
            .entry(MEMORY_FIELD.to_string())
            .or_insert_with(|| json!(4096));
    }
}

// ----------------------------------------------------------------------------------------------
// Config
// ----------------------------------------------------------------------------------------------

fn to_core_kind(k: &schema::FieldKind) -> FieldKind {
    match k {
        schema::FieldKind::Bool => FieldKind::Bool,
        schema::FieldKind::Int { min, max } => FieldKind::Integer {
            min: *min,
            max: *max,
            unit: None,
        },
        // Core has no float editor yet: edit as text, validated by the adapter.
        schema::FieldKind::Float { .. } => FieldKind::Text {
            max_len: 16,
            secret: false,
        },
        schema::FieldKind::Text { max_len } => FieldKind::Text {
            max_len: *max_len as u32,
            secret: false,
        },
        schema::FieldKind::Secret => FieldKind::Text {
            max_len: 128,
            secret: true,
        },
        schema::FieldKind::Port => FieldKind::Port,
    }
}

fn to_json(kind: &schema::FieldKind, raw: &str) -> Value {
    match kind {
        schema::FieldKind::Bool => raw.parse::<bool>().map(Value::from).unwrap_or_else(|_| json!(raw)),
        schema::FieldKind::Int { .. } => raw.parse::<i64>().map(Value::from).unwrap_or_else(|_| json!(raw)),
        schema::FieldKind::Port => raw.parse::<u16>().map(Value::from).unwrap_or_else(|_| json!(raw)),
        _ => json!(raw),
    }
}

fn from_json(v: &Value) -> Option<String> {
    match v {
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// Field id = ini key, so the UI can show unknown keys too ("raw" Advanced editor).
fn field_id(key: &str) -> String {
    key.to_string()
}

impl ConfigSchema for ProjectZomboid {
    fn fields(&self, m: &InstanceManifest) -> ugsm_core::Result<Vec<ConfigField>> {
        let ini = ini_rel_path(m)?;
        let mut out = vec![ConfigField {
            id: MEMORY_FIELD.into(),
            label_key: format!("games.{}.config.memory_mb", descriptor::GAME_ID),
            kind: FieldKind::Integer {
                min: 1024,
                max: 262_144,
                unit: Some("MB".into()),
            },
            level: ConfigLevel::Basic,
            location: FieldLocation::LaunchArgument,
            default: json!(4096),
            needs_restart: true,
        }];
        for f in schema::fields() {
            out.push(ConfigField {
                id: field_id(f.key),
                label_key: format!("games.{}.{}", descriptor::GAME_ID, f.l10n.trim_start_matches("pz.")),
                kind: to_core_kind(&f.kind),
                level: match f.level {
                    schema::Level::Basic => ConfigLevel::Basic,
                    schema::Level::Advanced => ConfigLevel::Advanced,
                },
                location: FieldLocation::File {
                    path: ini.clone(),
                    format: FileFormat::Ini,
                    key: f.key.into(),
                },
                default: to_json(&f.kind, f.default),
                needs_restart: !f.live_reload,
            });
        }
        Ok(out)
    }

    fn read(&self, m: &InstanceManifest, root: &Path) -> ugsm_core::Result<ConfigValues> {
        let mut v = ConfigValues::new();
        v.insert(MEMORY_FIELD.into(), json!(memory_mb(m)));
        let path = root.join(ini_rel_path(m)?);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            // Not created yet: the server writes it on first start.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(v),
            Err(e) => return Err(ugsm_core::Error::io(path, e)),
        };
        for (k, raw) in IniDocument::parse(&text).entries() {
            if schema::MANAGED_KEYS.contains(&k.as_str()) {
                continue;
            }
            let val = match schema::field(&k) {
                Some(f) => to_json(&f.kind, &raw),
                None => json!(raw),
            };
            v.insert(field_id(&k), val);
        }
        Ok(v)
    }

    fn plan_write(&self, m: &InstanceManifest, root: &Path, values: &ConfigValues) -> ugsm_core::Result<ChangePlan> {
        let rel = ini_rel_path(m)?;
        let path = root.join(&rel);
        let before = match std::fs::read_to_string(&path) {
            Ok(t) => Some(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(ugsm_core::Error::io(path, e)),
        };
        let mut updates: Vec<(String, String)> = Vec::new();
        for (id, v) in values {
            if id == MEMORY_FIELD {
                continue; // launch argument, stored in the manifest by the core
            }
            if schema::MANAGED_KEYS.contains(&id.as_str()) {
                return Err(invalid(format!("{id} is managed by the Mods screen")));
            }
            let s = from_json(v).ok_or_else(|| invalid(format!("{id}: unsupported value")))?;
            schema::validate(id, &s).map_err(|e| invalid(format!("{id}: {e}")))?;
            updates.push((id.clone(), s));
        }
        if updates.is_empty() {
            return Ok(ChangePlan::default());
        }
        // If the ini does not exist yet (server never started), only the given keys are written;
        // the server fills in all other keys with defaults on first start and keeps ours.
        let doc = IniDocument::parse(before.as_deref().unwrap_or(""));
        let refs: Vec<(&str, &str)> = updates.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let plan = doc.plan_set(&refs).map_err(err)?;
        if plan.is_empty() {
            return Ok(ChangePlan::default());
        }
        Ok(ChangePlan {
            files: vec![FileChange {
                path: rel,
                before,
                after: plan.new_content,
            }],
            requires_backup: false,
        })
    }
}

// ----------------------------------------------------------------------------------------------
// Console, output, save control
// ----------------------------------------------------------------------------------------------

impl ConsoleInput for ProjectZomboid {
    fn suggested_commands(&self) -> Vec<SuggestedCommand> {
        let k = |c: &str| format!("games.{}.console.{c}", descriptor::GAME_ID);
        vec![
            SuggestedCommand {
                command: launch::SAVE_COMMAND.into(),
                label_key: k("save"),
            },
            SuggestedCommand {
                command: launch::PLAYERS_COMMAND.into(),
                label_key: k("players"),
            },
            SuggestedCommand {
                command: "servermsg \"\"".into(),
                label_key: k("servermsg"),
            },
            SuggestedCommand {
                command: "checkModsNeedUpdate".into(),
                label_key: k("check_mods"),
            },
        ]
    }
}

impl OutputParser for ProjectZomboid {
    fn parse_line(&self, line: &str) -> Option<OutputEvent> {
        use output::OutputEvent as E;
        match output::parse_line(line)? {
            E::PlayerJoined { username } => Some(OutputEvent::PlayerJoined { name: username }),
            E::PlayerLeft { username } => Some(OutputEvent::PlayerLeft { name: username }),
            E::SaveFinished => Some(OutputEvent::Saved),
            E::Error { message } | E::WorkshopError { message } | E::PortInUse { message } | E::StartFailed { message } => {
                Some(OutputEvent::Error { message })
            }
            E::OutOfMemory => Some(OutputEvent::Error {
                message: "OutOfMemoryError".into(),
            }),
            _ => None,
        }
    }
}

impl SaveControl for ProjectZomboid {
    fn freeze_commands(&self) -> Vec<String> {
        vec![launch::SAVE_COMMAND.into()]
    }
    fn saved_marker(&self) -> String {
        // Verified on 42.22.2: printed when a full save completes.
        "Saving finish".into()
    }
    fn thaw_commands(&self) -> Vec<String> {
        // PZ has no save-off, so there is nothing to undo.
        Vec::new()
    }
}

/// Detected game version of an installed instance (from the data folder's `version.txt`).
pub fn installed_version(m: &InstanceManifest, root: &Path) -> Option<PzVersion> {
    let data = data_layout(m, root).ok()?;
    std::fs::read_to_string(data.version_file())
        .ok()
        .and_then(|t| PzVersion::from_version_file(&t))
}

/// Graceful stop timeout, exposed for the UI ("may take up to N s").
pub fn stop_timeout() -> Duration {
    match launch::stop_strategy(false) {
        launch::StopStrategy::StdinCommand { timeout, .. } | launch::StopStrategy::Rcon { timeout, .. } => timeout,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugsm_core::adapter::capabilities_of;

    fn manifest(extra: Value) -> InstanceManifest {
        let mut v = json!({"schema_version":1,"id":"x","game_id":"project-zomboid","name":"Мой сервер","created_at":"now",
            "config": {"basic": {"memory_mb": 6144}, "advanced": {"extra_args": ["-XX:+AlwaysPreTouch", "-debug"]}}});
        v.as_object_mut().unwrap().insert(EXTRA_KEY.into(), extra);
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn steam_branches_are_listed_and_valid_plans() {
        use ugsm_core::adapter::versions::VersionCatalog;
        struct Never;
        impl ugsm_core::net::Fetcher for Never {
            fn get_bytes<'a>(&'a self, _: &'a str) -> ugsm_core::net::BoxFuture<'a, Result<Vec<u8>, ugsm_core::net::NetError>> {
                unreachable!()
            }
            fn download<'a>(
                &'a self,
                _: &'a str,
                _: &'a std::path::Path,
                _: ugsm_core::net::Progress<'a>,
            ) -> ugsm_core::net::BoxFuture<'a, Result<u64, ugsm_core::net::NetError>> {
                unreachable!()
            }
        }
        let a = ProjectZomboid::new();
        let list = futures_block(a.list(None, &Never));
        let ids: Vec<&str> = list.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["public", "unstable", "legacy41"]);
        for v in &list {
            a.plan(&InstallRequest {
                version: Some(v.id.clone()),
                instance_root: "x".into(),
            })
            .unwrap();
        }
    }

    fn futures_block<T>(f: ugsm_core::net::BoxFuture<'_, ugsm_core::Result<T>>) -> T {
        // The future is ready immediately; poll it once.
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut f = f;
        match f.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(r) => r.unwrap(),
            std::task::Poll::Pending => panic!("not ready"),
        }
    }

    #[test]
    fn capabilities() {
        let a = ProjectZomboid::new();
        let c = capabilities_of(&a);
        for n in ["LIFECYCLE", "INSTALL", "CONFIG", "CONSOLE_INPUT", "LOG_PARSING", "SAFE_SAVE"] {
            assert!(c.names().contains(&n), "{n}");
        }
        assert_eq!(a.descriptor().id, "project-zomboid");
    }

    #[test]
    fn launch() {
        let dir = tempfile::tempdir().unwrap();
        let m = manifest(json!({"server_name": "coop1"}));
        let ctx = LaunchContext {
            instance_root: dir.path().into(),
            runtimes_dir: dir.path().join("rt"),
        };
        let spec = ProjectZomboid::new().launch_spec(&m, &ctx).unwrap();
        assert_eq!(spec.working_dir, dir.path().join(INSTALL_DIR));
        assert!(spec.args.contains(&"-Xmx6144m".to_string()));
        assert!(spec.args.contains(&"coop1".to_string()));
        let main = spec.args.iter().position(|a| a == launch::MAIN_CLASS).unwrap();
        let pre = spec.args.iter().position(|a| a == "-XX:+AlwaysPreTouch").unwrap();
        let dbg = spec.args.iter().position(|a| a == "-debug").unwrap();
        assert!(pre < main && dbg > main, "JVM args before main class, game args after");
        assert_eq!(spec.env.get("_JAVA_OPTIONS").map(String::as_str), Some(""));
        assert!(
            matches!(ProjectZomboid::new().stop_strategy(&m), StopStrategy::StdinCommand { ref command, .. } if command == "quit")
        );

        let bad = manifest(json!({"server_name": "bad name"}));
        assert!(ProjectZomboid::new().launch_spec(&bad, &ctx).is_err());
    }

    #[test]
    fn install_plan() {
        let p = ProjectZomboid::new()
            .plan(&InstallRequest {
                version: Some("legacy41".into()),
                instance_root: "/srv/pz".into(),
            })
            .unwrap();
        assert_eq!(
            p.steps,
            vec![InstallStep::SteamCmd {
                app_id: 380870,
                branch: Some("legacy41".into()),
                dir: PathBuf::from("/srv/pz").join("server")
            }]
        );
        let p = ProjectZomboid::new()
            .plan(&InstallRequest {
                version: Some("public".into()),
                instance_root: "/x".into(),
            })
            .unwrap();
        assert!(matches!(&p.steps[0], InstallStep::SteamCmd { branch: None, .. }));
        assert!(
            ProjectZomboid::new()
                .plan(&InstallRequest {
                    version: Some("a; rm".into()),
                    instance_root: "/x".into()
                })
                .is_err()
        );
        let mut m: InstanceManifest = serde_json::from_value(
            json!({"schema_version":1,"id":"x","game_id":"project-zomboid","name":"n","created_at":"now"}),
        )
        .unwrap();
        ProjectZomboid::new().init_instance(&mut m, &p, &InstallOptions::default());
        assert_eq!(m.extra[EXTRA_KEY]["server_name"], json!(DEFAULT_SERVER_NAME));
        assert_eq!(m.extra[EXTRA_KEY]["branch"], json!("public"));
        assert_eq!(m.config.basic[MEMORY_FIELD], json!(4096));
    }

    #[test]
    fn config_roundtrip_is_a_diff() {
        let dir = tempfile::tempdir().unwrap();
        let m = manifest(Value::Null);
        let rel = ini_rel_path(&m).unwrap();
        std::fs::create_dir_all(dir.path().join(rel.parent().unwrap())).unwrap();
        let original = "# Максимальное количество игроков\r\nMaxPlayers=12\r\nPVP=false\r\nMods=A;B\r\nSomeModKey=x\r\n";
        std::fs::write(dir.path().join(&rel), original).unwrap();
        let g = ProjectZomboid::new();
        let vals = g.read(&m, dir.path()).unwrap();
        assert_eq!(vals["MaxPlayers"], json!(12));
        assert_eq!(vals["PVP"], json!(false));
        assert_eq!(vals["SomeModKey"], json!("x"));
        assert_eq!(vals[MEMORY_FIELD], json!(6144));
        assert!(!vals.contains_key("Mods"));
        // writing back what we read changes nothing
        assert!(g.plan_write(&m, dir.path(), &vals).unwrap().files.is_empty());
        let plan = g
            .plan_write(&m, dir.path(), &BTreeMap::from([("MaxPlayers".into(), json!(20))]))
            .unwrap();
        assert_eq!(plan.files[0].after, original.replace("MaxPlayers=12", "MaxPlayers=20"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&rel)).unwrap(),
            original,
            "plan must not write"
        );
        assert!(
            g.plan_write(&m, dir.path(), &BTreeMap::from([("MaxPlayers".into(), json!(999))]))
                .is_err()
        );
        assert!(
            g.plan_write(&m, dir.path(), &BTreeMap::from([("Mods".into(), json!("X"))]))
                .is_err()
        );
        let fields = g.fields(&m).unwrap();
        assert!(fields.iter().any(|f| f.id == "MaxPlayers" && f.level == ConfigLevel::Basic));
    }

    #[test]
    fn output_mapping() {
        let g = ProjectZomboid::new();
        assert_eq!(
            g.parse_line("LOG  : General      f:1 st:2> Saving finish"),
            Some(OutputEvent::Saved)
        );
        assert_eq!(
            g.parse_line("LOG  : Multiplayer  f:1 st:2> coop player=1/4 username=\"p\" is joining"),
            Some(OutputEvent::PlayerJoined { name: "p".into() })
        );
        assert_eq!(g.saved_marker(), "Saving finish");
        assert!(g.parse_line("LOG  : General      f:1 st:2> Saving finish").is_some());
    }
}
