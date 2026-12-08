//! Minecraft: Java Edition. Vanilla, Paper and Fabric servers.
//!
//! Instance layout: everything lives in the instance root (server.jar,
//! server.properties, world/, mods/ or plugins/). Adapter data is stored in
//! `instance.json` under `"minecraft"`.

pub mod catalog;
pub mod maintenance;
pub mod mods;
pub mod properties;

use crate::adapter::config::*;
use crate::adapter::console::*;
use crate::adapter::install::*;
use crate::adapter::lifecycle::*;
use crate::adapter::versions::{GameVersion, Variant, VersionCatalog};
use crate::adapter::*;
use crate::install::java::JavaRuntimes;
use crate::instance::InstanceManifest;
use crate::net::{BoxFuture, Fetcher};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

pub const GAME_ID: &str = "minecraft-java";
pub const EULA_KEY: &str = "games.minecraft-java.eula";
const EULA_URL: &str = "https://aka.ms/MinecraftEULA";
pub(crate) const JAR: &str = "server.jar";
pub(crate) const PROPS: &str = "server.properties";
const FABRIC_VANILLA_JAR: &str = "server-vanilla.jar";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Flavor {
    #[default]
    Vanilla,
    Paper,
    Fabric,
}

impl Flavor {
    pub fn parse(s: Option<&str>) -> crate::Result<Self> {
        match s.unwrap_or("vanilla") {
            "vanilla" => Ok(Flavor::Vanilla),
            "paper" => Ok(Flavor::Paper),
            "fabric" => Ok(Flavor::Fabric),
            other => Err(crate::Error::InvalidInput {
                field: "variant",
                reason: format!("unknown Minecraft flavour {other}"),
            }),
        }
    }
}

/// Adapter data kept in `instance.json` → `"minecraft"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McData {
    pub flavor: Flavor,
    pub java_major: u32,
    pub jar: String,
}

impl McData {
    /// Best guess for an instance without adapter data: flavour from the files on
    /// disk, newest installed Java. Also restores the Fabric launcher settings.
    fn infer(root: &Path, runtimes: &JavaRuntimes) -> crate::Result<Self> {
        let flavor = if root.join(FABRIC_VANILLA_JAR).exists() {
            let props = root.join("fabric-server-launcher.properties");
            if !props.exists() {
                std::fs::write(&props, format!("serverJar={FABRIC_VANILLA_JAR}\n")).map_err(|e| crate::Error::io(&props, e))?;
            }
            Flavor::Fabric
        } else {
            Flavor::Vanilla
        };
        let java_major = runtimes
            .newest()
            .ok_or_else(|| crate::Error::Install(crate::install::InstallError::NotAvailable("Java is not installed".into())))?;
        Ok(Self {
            flavor,
            java_major,
            jar: JAR.into(),
        })
    }

    pub fn from_instance(inst: &InstanceManifest) -> crate::Result<Self> {
        let v = inst.extra.get("minecraft").cloned().unwrap_or(Value::Null);
        serde_json::from_value(v).map_err(|e| crate::Error::InvalidInput {
            field: "minecraft",
            reason: e.to_string(),
        })
    }
}

pub struct MinecraftJava {
    descriptor: GameDescriptor,
    mods: mods::MinecraftMods,
}

impl Default for MinecraftJava {
    fn default() -> Self {
        Self::new()
    }
}

impl MinecraftJava {
    pub fn new() -> Self {
        Self {
            descriptor: GameDescriptor {
                id: GAME_ID.into(),
                title_key: "games.minecraft-java.title".into(),
                artwork: GAME_ID.into(),
                accent: Rgb(0x6c, 0xbf, 0x5a),
                limitations: vec![],
                requirements: ResourceProfile {
                    min_ram_mb: 1024,
                    recommended_ram_mb: 4096,
                    ram_per_player_mb: 150,
                    min_disk_mb: 1024,
                },
                adapter_version: "0.1.0".into(),
            },
            mods: mods::MinecraftMods::new(),
        }
    }

    /// Same adapter with a given Modrinth client (tests: recorded responses).
    pub fn with_modrinth(client: std::sync::Arc<crate::mods::modrinth::Modrinth>) -> Self {
        Self {
            mods: mods::MinecraftMods::with_client(client),
            ..Self::new()
        }
    }
}

impl GameAdapter for MinecraftJava {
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
    fn console(&self) -> Option<&dyn ConsoleInput> {
        Some(self)
    }
    fn output_parser(&self) -> Option<&dyn OutputParser> {
        Some(self)
    }
    fn save_control(&self) -> Option<&dyn SaveControl> {
        Some(self)
    }
    fn advisor(&self) -> Option<&dyn Advisor> {
        Some(self)
    }
    fn mods(&self) -> Option<&dyn ModPlatform> {
        Some(&self.mods)
    }
    fn backups(&self) -> Option<&dyn BackupProvider> {
        Some(self)
    }
    fn diagnostics(&self) -> Option<&dyn DiagnosticsProvider> {
        Some(self)
    }
}

/// Extra memory suggested for Fabric servers, which usually run mods.
const MODS_EXTRA_MB: u64 = 1024;

impl Advisor for MinecraftJava {
    fn advise(
        &self,
        variant: Option<&str>,
        values: &BTreeMap<String, Value>,
        sys: &advisor::SystemInfo,
    ) -> Vec<advisor::Recommendation> {
        let int = |id: &str, default: u64| values.get(id).and_then(Value::as_u64).unwrap_or(default);
        let mut out = Vec::new();
        let extra = if variant == Some("fabric") { MODS_EXTRA_MB } else { 0 };
        let profile = &self.descriptor.requirements;
        out.extend(advisor::memory_rule(
            "memory_mb",
            int("memory_mb", 2048),
            profile,
            int("max_players", 20),
            extra,
            sys,
        ));

        // Offline mode (players from unofficial launchers) works, but nobody's
        // identity is checked: say so and point to the protection that fits.
        if values.get("online_mode") == Some(&Value::Bool(false)) {
            let reason = match variant {
                Some("paper") => "advisor.offline_paper",
                Some("fabric") => "advisor.offline_fabric",
                _ => "advisor.offline_vanilla",
            };
            out.push(advisor::Recommendation {
                field: "online_mode".into(),
                current: json!(false),
                suggested: json!(false),
                reason_key: reason.into(),
                args: BTreeMap::new(),
            });
        }

        // Chunk distances cost CPU on the main server thread; on few cores keep them modest.
        let cores = sys.physical_cpus.unwrap_or(sys.logical_cpus.div_ceil(2));
        if cores <= 2 {
            for (id, default, limit) in [("view_distance", 10, 8), ("simulation_distance", 10, 6)] {
                let current = int(id, default);
                if current > limit {
                    out.push(advisor::Recommendation {
                        field: id.into(),
                        current: json!(current),
                        suggested: json!(limit),
                        reason_key: "advisor.distance_low_cpu".into(),
                        args: [("cores".to_string(), json!(cores))].into(),
                    });
                }
            }
        }
        out
    }
}

pub fn memory_mb(inst: &InstanceManifest) -> u32 {
    inst.config
        .basic
        .get("memory_mb")
        .and_then(Value::as_u64)
        .map_or(2048, |v| v.clamp(512, 1 << 20) as u32)
}

impl Lifecycle for MinecraftJava {
    fn launch_spec(&self, inst: &InstanceManifest, ctx: &LaunchContext) -> crate::Result<LaunchSpec> {
        let runtimes = JavaRuntimes::new(ctx.runtimes_dir.join("java"));
        let data = match McData::from_instance(inst) {
            Ok(d) => d,
            // Servers created by 0.1.0 test builds lack this record; infer it from the files.
            Err(_) => McData::infer(&ctx.instance_root, &runtimes)?,
        };
        let java = runtimes.find(data.java_major).ok_or_else(|| {
            crate::Error::Install(crate::install::InstallError::NotAvailable(format!(
                "Java {} is not installed",
                data.java_major
            )))
        })?;
        let mem = memory_mb(inst);
        let mut args = vec![format!("-Xms{}M", mem.min(1024)), format!("-Xmx{mem}M")];
        // Advanced → extra arguments are JVM options for Minecraft.
        args.extend(inst.config.advanced.extra_args.iter().cloned());
        args.extend(["-jar".to_string(), data.jar, "nogui".to_string()]);
        Ok(LaunchSpec {
            program: java,
            args,
            working_dir: ctx.instance_root.clone(),
            env: inst.config.advanced.env.clone(),
        })
    }

    fn stop_strategy(&self, _: &InstanceManifest) -> StopStrategy {
        // Large worlds can take a while to save.
        StopStrategy::StdinCommand {
            command: "stop".into(),
            timeout: Duration::from_secs(120),
        }
    }

    fn readiness(&self, _: &InstanceManifest) -> Readiness {
        // `[Server thread/INFO]: Done (4.512s)! For help, type "help"`
        Readiness::OutputContains {
            text: "]: Done (".into(),
        }
    }
}

impl Installer for MinecraftJava {
    fn plan(&self, _: &InstallRequest) -> crate::Result<InstallPlan> {
        Err(crate::Error::InvalidInput {
            field: "install",
            reason: "Minecraft needs network access to plan an install".into(),
        })
    }

    fn plan_async<'a>(
        &'a self,
        req: &'a InstallRequest,
        opts: &'a InstallOptions,
        f: &'a dyn Fetcher,
    ) -> BoxFuture<'a, crate::Result<InstallPlan>> {
        Box::pin(async move {
            let flavor = Flavor::parse(opts.variant.as_deref())?;
            let version = req.version.clone().ok_or(crate::Error::InvalidInput {
                field: "version",
                reason: "required".into(),
            })?;
            // Mojang's metadata tells which Java the version needs, for every flavour.
            let vanilla = catalog::vanilla_release(f, &version).await?;
            let mut steps = vec![InstallStep::Runtime {
                kind: RuntimeKind::Java,
                major: vanilla.java_major,
            }];
            let download_bytes = match flavor {
                Flavor::Vanilla => {
                    steps.push(InstallStep::Download {
                        url: vanilla.server.url,
                        sha256: None,
                        sha1: Some(vanilla.server.sha1),
                        dest: JAR.into(),
                    });
                    Some(vanilla.server.size)
                }
                Flavor::Paper => {
                    let b = catalog::paper_build(f, &version).await?;
                    steps.push(InstallStep::Download {
                        url: b.url,
                        sha256: Some(b.checksums.sha256),
                        sha1: None,
                        dest: JAR.into(),
                    });
                    Some(b.size)
                }
                Flavor::Fabric => {
                    let (url, _loader) = catalog::fabric_server_jar(f, &version).await?;
                    steps.push(InstallStep::Download {
                        url,
                        sha256: None,
                        sha1: None,
                        dest: JAR.into(),
                    });
                    // The launcher fetches the vanilla jar on first start; prefetch it so that start is offline-safe.
                    steps.push(InstallStep::Download {
                        url: vanilla.server.url,
                        sha256: None,
                        sha1: Some(vanilla.server.sha1),
                        dest: FABRIC_VANILLA_JAR.into(),
                    });
                    // Tell the launcher where the vanilla jar is (it defaults to server.jar, which is the launcher itself).
                    steps.push(InstallStep::WriteFile {
                        path: "fabric-server-launcher.properties".into(),
                        contents: format!("serverJar={FABRIC_VANILLA_JAR}\n"),
                    });
                    None
                }
            };
            let agreements = vec![Agreement {
                label_key: EULA_KEY.into(),
                url: EULA_URL.into(),
            }];
            // eula.txt is written only after the user ticked the box in the wizard.
            if opts.accepted_agreements.iter().any(|a| a == EULA_KEY) {
                steps.push(InstallStep::WriteFile {
                    path: "eula.txt".into(),
                    contents: format!("# Accepted in UGSM by the server owner ({EULA_URL})\neula=true\n"),
                });
            }
            Ok(InstallPlan {
                steps,
                download_bytes,
                disk_bytes: Some(1024 * 1024 * 1024),
                agreements,
            })
        })
    }

    /// Record flavour, Java and loader in the manifest so the server can be launched.
    fn init_instance(&self, instance: &mut InstanceManifest, plan: &InstallPlan, options: &InstallOptions) {
        let flavor = Flavor::parse(options.variant.as_deref()).unwrap_or(Flavor::Vanilla);
        let data = McData {
            flavor,
            java_major: java_major_of(plan).unwrap_or(21),
            jar: JAR.into(),
        };
        instance
            .extra
            .insert("minecraft".into(), serde_json::to_value(&data).expect("McData serializes"));
        let jar_url = plan.steps.iter().find_map(|s| match s {
            InstallStep::Download { url, dest, .. } if dest.as_os_str() == JAR => Some(url.as_str()),
            _ => None,
        });
        instance.version.loader = match (flavor, jar_url) {
            (Flavor::Vanilla, _) | (_, None) => None,
            (Flavor::Fabric, Some(url)) => {
                // …/versions/loader/<game>/<loader>/<installer>/server/jar
                let parts: Vec<&str> = url.split('/').collect();
                let at = parts.iter().position(|p| *p == "loader");
                at.and_then(|i| parts.get(i + 2)).map(|v| crate::instance::LoaderInfo {
                    kind: "fabric".into(),
                    version: v.to_string(),
                })
            }
            (Flavor::Paper, Some(url)) => {
                // …/paper-<game>-<build>.jar
                let file = url.rsplit('/').next().unwrap_or("");
                let build = file.trim_end_matches(".jar").rsplit('-').next().unwrap_or("");
                Some(crate::instance::LoaderInfo {
                    kind: "paper".into(),
                    version: build.to_string(),
                })
            }
        };
    }
}

/// The java major a planned install needs (used to fill `McData`).
pub fn java_major_of(plan: &InstallPlan) -> Option<u32> {
    plan.steps.iter().find_map(|s| match s {
        InstallStep::Runtime {
            kind: RuntimeKind::Java,
            major,
        } => Some(*major),
        _ => None,
    })
}

impl VersionCatalog for MinecraftJava {
    fn variants(&self) -> Vec<Variant> {
        ["vanilla", "paper", "fabric"]
            .into_iter()
            .map(|v| Variant {
                id: v.into(),
                label_key: format!("games.minecraft-java.variant.{v}"),
                hint_key: format!("games.minecraft-java.variant.{v}_hint"),
            })
            .collect()
    }

    fn list<'a>(&'a self, variant: Option<&'a str>, f: &'a dyn Fetcher) -> BoxFuture<'a, crate::Result<Vec<GameVersion>>> {
        Box::pin(async move {
            Ok(match Flavor::parse(variant)? {
                Flavor::Vanilla => catalog::vanilla_versions(f).await?,
                Flavor::Paper => catalog::paper_versions(f).await?,
                Flavor::Fabric => catalog::fabric_versions(f).await?,
            })
        })
    }
}

/// (field id, properties key, kind, level, default)
fn property_fields() -> Vec<(&'static str, &'static str, FieldKind, ConfigLevel, Value)> {
    let choice = |o: &[&str]| FieldKind::Choice {
        options: o.iter().map(|s| s.to_string()).collect(),
    };
    let int = |min, max| FieldKind::Integer { min, max, unit: None };
    let text = |max_len| FieldKind::Text { max_len, secret: false };
    use ConfigLevel::*;
    vec![
        ("motd", "motd", text(59), Basic, json!("A Minecraft Server")),
        ("max_players", "max-players", int(1, 1000), Basic, json!(20)),
        ("port", "server-port", FieldKind::Port, Basic, json!(25565)),
        (
            "difficulty",
            "difficulty",
            choice(&["peaceful", "easy", "normal", "hard"]),
            Basic,
            json!("easy"),
        ),
        (
            "gamemode",
            "gamemode",
            choice(&["survival", "creative", "adventure", "spectator"]),
            Basic,
            json!("survival"),
        ),
        ("pvp", "pvp", FieldKind::Bool, Basic, json!(true)),
        ("online_mode", "online-mode", FieldKind::Bool, Basic, json!(true)),
        ("white_list", "white-list", FieldKind::Bool, Basic, json!(false)),
        ("view_distance", "view-distance", int(3, 32), Basic, json!(10)),
        ("simulation_distance", "simulation-distance", int(3, 32), Advanced, json!(10)),
        ("level_name", "level-name", text(64), Advanced, json!("world")),
        ("level_seed", "level-seed", text(64), Advanced, json!("")),
        ("spawn_protection", "spawn-protection", int(0, 1000), Advanced, json!(16)),
        ("enable_rcon", "enable-rcon", FieldKind::Bool, Advanced, json!(false)),
        ("rcon_port", "rcon.port", FieldKind::Port, Advanced, json!(25575)),
        (
            "rcon_password",
            "rcon.password",
            FieldKind::Text {
                max_len: 64,
                secret: true,
            },
            Advanced,
            json!(""),
        ),
    ]
}

fn to_value(kind: &FieldKind, raw: &str) -> Value {
    match kind {
        FieldKind::Bool => json!(raw.eq_ignore_ascii_case("true")),
        FieldKind::Integer { .. } | FieldKind::Port => raw.trim().parse::<i64>().map(Value::from).unwrap_or(Value::Null),
        _ => json!(raw),
    }
}

fn to_raw(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Check one value against its field kind.
pub fn validate_value(kind: &FieldKind, v: &Value) -> Result<(), String> {
    match (kind, v) {
        (FieldKind::Bool, Value::Bool(_)) => Ok(()),
        (FieldKind::Integer { min, max, .. }, Value::Number(n)) => match n.as_i64() {
            Some(x) if (*min..=*max).contains(&x) => Ok(()),
            _ => Err(format!("must be between {min} and {max}")),
        },
        (FieldKind::Port, Value::Number(n)) => match n.as_u64() {
            Some(p) if (1..=65535).contains(&p) => Ok(()),
            _ => Err("must be a port between 1 and 65535".into()),
        },
        (FieldKind::Text { max_len, .. }, Value::String(s)) if s.chars().count() <= *max_len as usize => Ok(()),
        (FieldKind::Text { max_len, .. }, Value::String(_)) => Err(format!("at most {max_len} characters")),
        (FieldKind::Choice { options }, Value::String(s)) if options.contains(s) => Ok(()),
        _ => Err("wrong type".into()),
    }
}

impl ConfigSchema for MinecraftJava {
    fn fields(&self, _: &InstanceManifest) -> crate::Result<Vec<ConfigField>> {
        let mut out = vec![ConfigField {
            id: "memory_mb".into(),
            label_key: "config.memory_mb".into(),
            kind: FieldKind::Integer {
                min: 512,
                max: 65536,
                unit: Some("MB".into()),
            },
            level: ConfigLevel::Basic,
            location: FieldLocation::LaunchArgument,
            default: json!(2048),
            needs_restart: true,
        }];
        out.extend(
            property_fields()
                .into_iter()
                .map(|(id, key, kind, level, default)| ConfigField {
                    id: id.into(),
                    label_key: format!("config.minecraft.{id}"),
                    kind,
                    level,
                    location: FieldLocation::File {
                        path: PROPS.into(),
                        format: FileFormat::Properties,
                        key: key.into(),
                    },
                    default,
                    needs_restart: true,
                }),
        );
        Ok(out)
    }

    fn read(&self, inst: &InstanceManifest, root: &Path) -> crate::Result<ConfigValues> {
        let text = std::fs::read_to_string(root.join(PROPS)).unwrap_or_default();
        let props = properties::parse(&text);
        let mut v = BTreeMap::new();
        v.insert("memory_mb".into(), json!(memory_mb(inst)));
        for (id, key, kind, _, default) in property_fields() {
            v.insert(id.into(), props.get(key).map(|raw| to_value(&kind, raw)).unwrap_or(default));
        }
        Ok(v)
    }

    fn plan_write(&self, _: &InstanceManifest, root: &Path, values: &ConfigValues) -> crate::Result<ChangePlan> {
        let path = root.join(PROPS);
        let before = std::fs::read_to_string(&path).ok();
        let current = properties::parse(before.as_deref().unwrap_or(""));
        let mut changes = BTreeMap::new();
        for (id, key, kind, _, default) in property_fields() {
            let Some(v) = values.get(id) else { continue };
            validate_value(&kind, v).map_err(|reason| crate::Error::InvalidInput {
                field: "config",
                reason: format!("{id}: {reason}"),
            })?;
            let raw = to_raw(v);
            if id == "level_name" && !maintenance::is_safe_level_name(&raw) {
                return Err(crate::Error::InvalidInput {
                    field: "config",
                    reason: "level_name: must be a plain folder name (no slashes, colons or ..)".into(),
                });
            }
            // A key absent from the file already means "server default": do not add it.
            let unchanged = match current.get(key) {
                Some(existing) => *existing == raw,
                None => *v == default,
            };
            if !unchanged {
                changes.insert(key.to_string(), raw);
            }
        }
        if changes.is_empty() {
            return Ok(ChangePlan::default());
        }
        let after = properties::patch(before.as_deref().unwrap_or(""), &changes);
        // Changing the world name or seed affects which world is loaded.
        let requires_backup = changes.contains_key("level-name") || changes.contains_key("level-seed");
        Ok(ChangePlan {
            files: vec![FileChange {
                path: PROPS.into(),
                before,
                after,
            }],
            requires_backup,
        })
    }
}

impl ConsoleInput for MinecraftJava {
    fn suggested_commands(&self) -> Vec<SuggestedCommand> {
        [
            ("list", "console.minecraft.list"),
            ("save-all", "console.minecraft.save_all"),
            ("whitelist list", "console.minecraft.whitelist"),
        ]
        .into_iter()
        .map(|(c, k)| SuggestedCommand {
            command: c.into(),
            label_key: k.into(),
        })
        .collect()
    }
}

impl OutputParser for MinecraftJava {
    fn parse_line(&self, line: &str) -> Option<OutputEvent> {
        // `[12:00:00] [Server thread/INFO]: Steve joined the game`
        let msg = line.split_once("]: ").map(|(_, m)| m.trim())?;
        if let Some(name) = msg.strip_suffix(" joined the game") {
            return Some(OutputEvent::PlayerJoined { name: name.into() });
        }
        if let Some(name) = msg.strip_suffix(" left the game") {
            return Some(OutputEvent::PlayerLeft { name: name.into() });
        }
        if msg.starts_with("Saved the game") {
            return Some(OutputEvent::Saved);
        }
        if line.contains("/ERROR]") || line.contains("/FATAL]") {
            return Some(OutputEvent::Error { message: msg.into() });
        }
        None
    }
}

impl SaveControl for MinecraftJava {
    fn freeze_commands(&self) -> Vec<String> {
        vec!["save-off".into(), "save-all flush".into()]
    }
    fn saved_marker(&self) -> String {
        "Saved the game".into()
    }
    fn thaw_commands(&self) -> Vec<String> {
        vec!["save-on".into()]
    }
}

#[cfg(test)]
mod tests;
