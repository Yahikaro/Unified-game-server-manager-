//! Backups and diagnostics of a Minecraft server.
//!
//! A running Java server keeps `<world>/session.lock` open exclusively (Windows
//! refuses to read it), so it is never part of a backup: the game recreates it.

use super::{McData, MinecraftJava, PROPS, properties};
use crate::adapter::maintenance::{
    AdapterFinding, BackupProvider, BackupTargetSpec, DiagnosticsProvider, JavaRequirement, KeyValueRef, PortSpec, RequiredKind,
    RequiredPath,
};
use crate::instance::InstanceManifest;
use std::path::{Path, PathBuf};

fn read_props(root: &Path) -> std::collections::BTreeMap<String, String> {
    let text = std::fs::read_to_string(root.join(PROPS)).unwrap_or_default();
    properties::parse(&text)
}

/// `level-name` as a plain folder name; anything that could point outside the
/// instance (separators, `..`, absolute paths) falls back to `world`.
pub fn level_name(props: &std::collections::BTreeMap<String, String>) -> String {
    let raw = props.get("level-name").map(|s| s.trim()).unwrap_or("");
    if is_safe_level_name(raw) {
        raw.to_string()
    } else {
        "world".into()
    }
}

pub fn is_safe_level_name(raw: &str) -> bool {
    let raw = raw.trim();
    !raw.is_empty() && raw != "." && !raw.contains("..") && !raw.contains(['/', '\\', ':'])
}

fn lock_files(level: &str) -> Vec<PathBuf> {
    // Vanilla keeps the dimensions inside the world folder; Paper and Spigot
    // use sibling `<level>_nether` / `<level>_the_end` folders with their own lock.
    vec![
        Path::new(level).join("session.lock"),
        PathBuf::from(format!("{level}_nether")).join("session.lock"),
        PathBuf::from(format!("{level}_the_end")).join("session.lock"),
    ]
}

pub fn targets(level: &str) -> Vec<BackupTargetSpec> {
    let mut world_exclude = lock_files(level);
    world_exclude.dedup();
    let mut server_exclude = lock_files(level);
    server_exclude.push(PathBuf::from("logs"));
    vec![
        BackupTargetSpec {
            id: "world".into(),
            title_key: "backups.target.world".into(),
            include: vec![
                PathBuf::from(level),
                PathBuf::from(format!("{level}_nether")),
                PathBuf::from(format!("{level}_the_end")),
                PathBuf::from(PROPS),
            ],
            exclude: world_exclude,
            default_interval_minutes: Some(60),
            before_changes: false,
        },
        BackupTargetSpec {
            id: "server".into(),
            title_key: "backups.target.server".into(),
            include: vec![PathBuf::from(".")],
            exclude: server_exclude,
            default_interval_minutes: None,
            before_changes: true,
        },
    ]
}

impl BackupProvider for MinecraftJava {
    fn targets(&self, instance: &InstanceManifest) -> Vec<BackupTargetSpec> {
        // The manifest does not know the instance folder; the level name is
        // read lazily by `targets_in` when a root is available. Without it the
        // default world folder is used.
        let _ = instance;
        targets("world")
    }

    fn targets_in(&self, _instance: &InstanceManifest, root: &Path) -> Vec<BackupTargetSpec> {
        targets(&level_name(&read_props(root)))
    }
}

fn port_of(props: &std::collections::BTreeMap<String, String>, key: &str, default: u16) -> u16 {
    props.get(key).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

impl DiagnosticsProvider for MinecraftJava {
    fn ports(&self, _instance: &InstanceManifest, root: &Path) -> Vec<PortSpec> {
        let props = read_props(root);
        let on = |k: &str| props.get(k).is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
        let spec = |port, udp, purpose: &str, key: &str| PortSpec {
            port,
            udp,
            purpose_key: format!("diag.port_purpose.{purpose}"),
            setting: Some(KeyValueRef {
                file: PROPS.into(),
                key: key.into(),
            }),
        };
        let mut out = vec![spec(port_of(&props, "server-port", 25565), false, "game", "server-port")];
        if on("enable-query") {
            out.push(spec(port_of(&props, "query.port", 25565), true, "query", "query.port"));
        }
        if on("enable-rcon") {
            out.push(spec(port_of(&props, "rcon.port", 25575), false, "rcon", "rcon.port"));
        }
        out
    }

    fn required_paths(&self, instance: &InstanceManifest) -> Vec<RequiredPath> {
        let jar = McData::from_instance(instance)
            .map(|d| d.jar)
            .unwrap_or_else(|_| super::JAR.into());
        vec![RequiredPath {
            path: PathBuf::from(jar),
            kind: RequiredKind::File,
            // A game binary: fixed by reinstalling.
            creatable: false,
        }]
    }

    fn java(&self, instance: &InstanceManifest) -> Option<JavaRequirement> {
        McData::from_instance(instance).ok().map(|d| JavaRequirement {
            min_major: d.java_major,
            max_major: None,
        })
    }

    fn extra_checks(&self, _instance: &InstanceManifest, root: &Path) -> Vec<AdapterFinding> {
        let props = read_props(root);
        let mut out = Vec::new();
        let raw = props.get("level-name").map(|s| s.as_str()).unwrap_or("world");
        if level_name(&props) != raw.trim() {
            out.push(AdapterFinding {
                code: "minecraft.unsafe_level_name".into(),
                severity: crate::adapter::maintenance::FindingSeverity::Error,
                params: [("value".to_string(), raw.to_string())].into(),
            });
        }
        let rcon_on = props
            .get("enable-rcon")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
        if rcon_on && props.get("rcon.password").is_none_or(|v| v.trim().is_empty()) {
            out.push(AdapterFinding {
                code: "minecraft.rcon_no_password".into(),
                severity: crate::adapter::maintenance::FindingSeverity::Warning,
                params: Default::default(),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_target_skips_session_lock() {
        for t in targets("my world") {
            assert!(t.exclude.contains(&Path::new("my world").join("session.lock")), "{}", t.id);
        }
    }

    #[test]
    fn unsafe_level_names_fall_back_to_world() {
        for bad in ["../../x", "a/b", "C:\\x", "..", "", "."] {
            let p = [("level-name".to_string(), bad.to_string())].into();
            assert_eq!(level_name(&p), "world", "{bad:?}");
        }
        let p = [("level-name".to_string(), "Мир 1".to_string())].into();
        assert_eq!(level_name(&p), "Мир 1");
    }

    #[test]
    fn rcon_without_password_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PROPS), "enable-rcon=true\nrcon.password=\n").unwrap();
        let inst: InstanceManifest = serde_json::from_value(
            serde_json::json!({"schema_version":1,"id":"x","game_id":"minecraft-java","name":"T","created_at":"now"}),
        )
        .unwrap();
        let f = MinecraftJava::new().extra_checks(&inst, dir.path());
        assert!(f.iter().any(|f| f.code == "minecraft.rcon_no_password"));
    }

    #[test]
    fn ports_follow_server_properties() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(PROPS),
            "server-port=25570\nenable-rcon=true\nrcon.port=25580\nenable-query=false\n",
        )
        .unwrap();
        let inst: InstanceManifest = serde_json::from_value(
            serde_json::json!({"schema_version":1,"id":"x","game_id":"minecraft-java","name":"T","created_at":"now"}),
        )
        .unwrap();
        let ports = MinecraftJava::new().ports(&inst, dir.path());
        assert_eq!(ports.iter().map(|p| p.port).collect::<Vec<_>>(), [25570, 25580]);
    }
}
