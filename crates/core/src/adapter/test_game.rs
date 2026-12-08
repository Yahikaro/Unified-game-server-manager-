//! A fake game used to test the generic core (and, in dev builds, the UI)
//! without installing a real server. Never registered in release builds.

use super::config::*;
use super::console::*;
use super::lifecycle::*;
use super::maintenance::*;
use super::*;
use crate::instance::InstanceManifest;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

pub struct TestGame {
    descriptor: GameDescriptor,
}

impl TestGame {
    pub fn new() -> Self {
        Self {
            descriptor: GameDescriptor {
                id: "test-game".into(),
                title_key: "games.test-game.title".into(),
                artwork: "test-game".into(),
                accent: Rgb(0x6c, 0x8c, 0xff),
                limitations: vec![Limitation {
                    key: "games.test-game.limitations.fake".into(),
                }],
                requirements: ResourceProfile {
                    min_ram_mb: 64,
                    recommended_ram_mb: 128,
                    ram_per_player_mb: 8,
                    min_disk_mb: 1,
                },
                adapter_version: "0.1.0".into(),
            },
        }
    }
}

impl Default for TestGame {
    fn default() -> Self {
        Self::new()
    }
}

impl GameAdapter for TestGame {
    fn descriptor(&self) -> &GameDescriptor {
        &self.descriptor
    }
    fn lifecycle(&self) -> &dyn Lifecycle {
        self
    }
    fn config(&self) -> Option<&dyn ConfigSchema> {
        Some(self)
    }
    fn installer(&self) -> Option<&dyn super::Installer> {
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
    fn backups(&self) -> Option<&dyn BackupProvider> {
        Some(self)
    }
    fn diagnostics(&self) -> Option<&dyn DiagnosticsProvider> {
        Some(self)
    }
    fn mods(&self) -> Option<&dyn ModPlatform> {
        Some(self)
    }
}

impl Lifecycle for TestGame {
    fn launch_spec(&self, instance: &InstanceManifest, ctx: &LaunchContext) -> crate::Result<LaunchSpec> {
        let mut args = vec!["--name".to_string(), instance.name.clone()];
        args.extend(instance.config.advanced.extra_args.iter().cloned());
        Ok(LaunchSpec {
            program: ctx.instance_root.join(format!("fake-server{}", std::env::consts::EXE_SUFFIX)),
            args,
            working_dir: ctx.instance_root.clone(),
            env: instance.config.advanced.env.clone(),
        })
    }
    fn stop_strategy(&self, _: &InstanceManifest) -> StopStrategy {
        StopStrategy::StdinCommand {
            command: "stop".into(),
            timeout: Duration::from_secs(10),
        }
    }
    fn readiness(&self, _: &InstanceManifest) -> Readiness {
        Readiness::OutputContains { text: "READY".into() }
    }
}

impl ConfigSchema for TestGame {
    fn fields(&self, _: &InstanceManifest) -> crate::Result<Vec<ConfigField>> {
        Ok(vec![
            ConfigField {
                id: "max_players".into(),
                label_key: "config.max_players".into(),
                kind: FieldKind::Integer {
                    min: 1,
                    max: 100,
                    unit: None,
                },
                level: ConfigLevel::Basic,
                location: FieldLocation::File {
                    path: "server.properties".into(),
                    format: FileFormat::Properties,
                    key: "max-players".into(),
                },
                default: json!(10),
                needs_restart: true,
            },
            ConfigField {
                id: "port".into(),
                label_key: "config.port".into(),
                kind: FieldKind::Port,
                level: ConfigLevel::Basic,
                location: FieldLocation::File {
                    path: "server.properties".into(),
                    format: FileFormat::Properties,
                    key: "port".into(),
                },
                default: json!(27000),
                needs_restart: true,
            },
        ])
    }

    fn read(&self, _: &InstanceManifest, root: &Path) -> crate::Result<ConfigValues> {
        let path = root.join("server.properties");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut v = BTreeMap::new();
        for line in text.lines() {
            if let Some((k, val)) = line.split_once('=') {
                let id = match k.trim() {
                    "max-players" => "max_players",
                    "port" => "port",
                    _ => continue,
                };
                if let Ok(n) = val.trim().parse::<i64>() {
                    v.insert(id.to_string(), json!(n));
                }
            }
        }
        Ok(v)
    }

    fn plan_write(&self, inst: &InstanceManifest, root: &Path, values: &ConfigValues) -> crate::Result<ChangePlan> {
        let path = root.join("server.properties");
        let before = std::fs::read_to_string(&path).ok();
        let mut merged = self.read(inst, root)?;
        merged.extend(values.clone());
        let after = format!(
            "max-players={}\nport={}\n",
            merged.get("max_players").cloned().unwrap_or(json!(10)),
            merged.get("port").cloned().unwrap_or(json!(27000))
        );
        if before.as_deref() == Some(after.as_str()) {
            return Ok(ChangePlan::default());
        }
        Ok(ChangePlan {
            files: vec![FileChange {
                path: "server.properties".into(),
                before,
                after,
            }],
            requires_backup: false,
        })
    }
}

impl super::Installer for TestGame {
    fn plan(&self, _: &super::install::InstallRequest) -> crate::Result<super::install::InstallPlan> {
        Ok(super::install::InstallPlan {
            steps: vec![super::install::InstallStep::WriteFile {
                path: "server.properties".into(),
                contents: "max-players=10\nport=27000\n".into(),
            }],
            download_bytes: None,
            disk_bytes: None,
            agreements: vec![],
        })
    }
}

impl ConsoleInput for TestGame {
    fn suggested_commands(&self) -> Vec<SuggestedCommand> {
        vec![SuggestedCommand {
            command: "save".into(),
            label_key: "console.save".into(),
        }]
    }
}

impl OutputParser for TestGame {
    fn parse_line(&self, line: &str) -> Option<OutputEvent> {
        if let Some(name) = line.strip_prefix("JOIN ") {
            return Some(OutputEvent::PlayerJoined {
                name: name.trim().into(),
            });
        }
        if let Some(name) = line.strip_prefix("LEAVE ") {
            return Some(OutputEvent::PlayerLeft {
                name: name.trim().into(),
            });
        }
        (line.trim() == "SAVED").then_some(OutputEvent::Saved)
    }
}

impl SaveControl for TestGame {
    fn freeze_commands(&self) -> Vec<String> {
        vec!["save-off".into(), "save".into()]
    }
    fn saved_marker(&self) -> String {
        "SAVED".into()
    }
    fn thaw_commands(&self) -> Vec<String> {
        vec!["save-on".into()]
    }
}

impl BackupProvider for TestGame {
    fn targets(&self, _: &InstanceManifest) -> Vec<BackupTargetSpec> {
        vec![
            BackupTargetSpec {
                id: "world".into(),
                title_key: "backups.target.world".into(),
                include: vec!["world".into(), "server.properties".into()],
                exclude: vec![],
                default_interval_minutes: Some(60),
                before_changes: false,
            },
            BackupTargetSpec {
                id: "server".into(),
                title_key: "backups.target.server".into(),
                include: vec![".".into()],
                exclude: vec!["logs".into()],
                default_interval_minutes: None,
                before_changes: true,
            },
        ]
    }
}

impl DiagnosticsProvider for TestGame {
    fn ports(&self, inst: &InstanceManifest, root: &Path) -> Vec<PortSpec> {
        let port = self
            .read(inst, root)
            .ok()
            .and_then(|v| v.get("port").and_then(|p| p.as_u64()))
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(27000);
        vec![PortSpec {
            port,
            udp: false,
            purpose_key: "diag.port_purpose.game".into(),
            setting: Some(KeyValueRef {
                file: "server.properties".into(),
                key: "port".into(),
            }),
        }]
    }
    fn required_paths(&self, _: &InstanceManifest) -> Vec<RequiredPath> {
        vec![
            RequiredPath {
                path: "fake-server".into(),
                kind: RequiredKind::File,
                creatable: false,
            },
            RequiredPath {
                path: "world".into(),
                kind: RequiredKind::Directory,
                creatable: true,
            },
        ]
    }
    fn java(&self, _: &InstanceManifest) -> Option<JavaRequirement> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> InstanceManifest {
        serde_json::from_value(json!({"schema_version":1,"id":"x","game_id":"test-game","name":"T","created_at":"now"})).unwrap()
    }

    #[test]
    fn config_plan_is_a_diff_and_does_not_write() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("server.properties"), "max-players=10\nport=27000\n").unwrap();
        let g = TestGame::new();
        let m = manifest();
        assert!(
            g.plan_write(&m, dir.path(), &g.read(&m, dir.path()).unwrap())
                .unwrap()
                .files
                .is_empty()
        );
        let plan = g
            .plan_write(&m, dir.path(), &BTreeMap::from([("max_players".into(), json!(20))]))
            .unwrap();
        assert_eq!(plan.files[0].after, "max-players=20\nport=27000\n");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("server.properties")).unwrap(),
            "max-players=10\nport=27000\n"
        );
    }

    #[test]
    fn parses_output() {
        let g = TestGame::new();
        assert_eq!(
            g.parse_line("JOIN alex"),
            Some(OutputEvent::PlayerJoined { name: "alex".into() })
        );
        assert_eq!(g.parse_line("noise"), None);
    }
}
