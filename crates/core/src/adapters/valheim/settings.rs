//! Valheim server settings. The dedicated server has no config file: every
//! setting is a command-line argument, so UGSM keeps the values in
//! `instance.json` and builds the arguments at each start.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub const DEFAULT_PORT: u16 = 2456;
/// The game refuses shorter passwords.
pub const MIN_PASSWORD_LEN: usize = 5;
pub const MAX_NAME_LEN: usize = 64;
/// The in-game world creation dialog limits names to 20 characters.
pub const MAX_WORLD_LEN: usize = 20;

pub const PRESETS: &[&str] = &["normal", "casual", "easy", "hard", "hardcore", "immersive", "hammer"];

/// World modifiers and their values (from the official dedicated server guide).
pub const MODIFIERS: &[(&str, &[&str])] = &[
    ("combat", &["veryeasy", "easy", "hard", "veryhard"]),
    ("deathpenalty", &["casual", "veryeasy", "easy", "hard", "hardcore"]),
    ("resources", &["muchless", "less", "more", "muchmore", "most"]),
    ("raids", &["none", "muchless", "less", "more", "muchmore"]),
    ("portals", &["casual", "hard", "veryhard"]),
];

/// World keys switched on with `-setkey`.
pub const WORLD_KEYS: &[&str] = &["nobuildcost", "playerevents", "passivemobs", "nomap"];

/// "Leave as the world has it" choice for presets and modifiers.
pub const KEEP: &str = "keep";

/// Everything needed to start one server, read from `instance.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub server_name: String,
    pub world: String,
    pub password: String,
    pub port: u16,
    pub public: bool,
    pub crossplay: bool,
    pub save_interval_min: u32,
    pub backups: u32,
    pub backup_short_min: u32,
    pub backup_long_min: u32,
    pub preset: String,
    /// modifier → value, only those not set to [`KEEP`].
    pub modifiers: BTreeMap<String, String>,
    pub keys: Vec<String>,
    pub instance_id: String,
}

/// A validation problem, localized in the UI as `errors.valheim.<code>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NameEmpty,
    WorldEmpty,
    WorldTooLong,
    WorldBadChars,
    NameEqualsWorld,
    PasswordRequiredPublic,
    PasswordTooShort,
    PasswordContainsName,
    PasswordContainsWorld,
    PortRange,
    SaveAfterBackup,
    BackupOrder,
}

impl Problem {
    pub fn code(self) -> &'static str {
        match self {
            Problem::NameEmpty => "valheim.name_empty",
            Problem::WorldEmpty => "valheim.world_empty",
            Problem::WorldTooLong => "valheim.world_too_long",
            Problem::WorldBadChars => "valheim.world_bad_chars",
            Problem::NameEqualsWorld => "valheim.name_equals_world",
            Problem::PasswordRequiredPublic => "valheim.password_required_public",
            Problem::PasswordTooShort => "valheim.password_too_short",
            Problem::PasswordContainsName => "valheim.password_contains_name",
            Problem::PasswordContainsWorld => "valheim.password_contains_world",
            Problem::PortRange => "valheim.port_range",
            Problem::SaveAfterBackup => "valheim.save_after_backup",
            Problem::BackupOrder => "valheim.backup_order",
        }
    }
}

fn s(v: &BTreeMap<String, Value>, k: &str, d: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or(d).to_string()
}
fn n(v: &BTreeMap<String, Value>, k: &str, d: u64) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(d)
}
fn b(v: &BTreeMap<String, Value>, k: &str, d: bool) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(d)
}

/// Default values of every field. `server_name` defaults to the UGSM name.
pub fn defaults(instance_name: &str) -> BTreeMap<String, Value> {
    let mut m = BTreeMap::new();
    m.insert(
        "server_name".into(),
        json!(instance_name.chars().take(MAX_NAME_LEN).collect::<String>()),
    );
    m.insert("world".into(), json!("Dedicated"));
    m.insert("password".into(), json!(""));
    m.insert("port".into(), json!(DEFAULT_PORT));
    m.insert("public".into(), json!(false));
    m.insert("crossplay".into(), json!(false));
    m.insert("save_interval_min".into(), json!(30));
    m.insert("backups".into(), json!(4));
    m.insert("backup_short_min".into(), json!(120));
    m.insert("backup_long_min".into(), json!(720));
    m.insert("preset".into(), json!(KEEP));
    for (name, _) in MODIFIERS {
        m.insert(format!("modifier_{name}"), json!(KEEP));
    }
    for key in WORLD_KEYS {
        m.insert(format!("key_{key}"), json!(false));
    }
    m.insert("instance_id".into(), json!(""));
    m
}

impl Settings {
    /// Read from stored values, filling gaps with defaults.
    pub fn from_values(instance_name: &str, stored: &BTreeMap<String, Value>) -> Self {
        let mut v = defaults(instance_name);
        for (k, val) in stored {
            v.insert(k.clone(), val.clone());
        }
        let modifiers = MODIFIERS
            .iter()
            .filter_map(|(name, _)| {
                let val = s(&v, &format!("modifier_{name}"), KEEP);
                (val != KEEP).then(|| (name.to_string(), val))
            })
            .collect();
        let keys = WORLD_KEYS
            .iter()
            .filter(|k| b(&v, &format!("key_{k}"), false))
            .map(|k| k.to_string())
            .collect();
        Settings {
            server_name: s(&v, "server_name", instance_name).trim().to_string(),
            world: s(&v, "world", "Dedicated").trim().to_string(),
            password: s(&v, "password", ""),
            port: u16::try_from(n(&v, "port", DEFAULT_PORT as u64)).unwrap_or(0),
            public: b(&v, "public", false),
            crossplay: b(&v, "crossplay", false),
            save_interval_min: n(&v, "save_interval_min", 30) as u32,
            backups: n(&v, "backups", 4) as u32,
            backup_short_min: n(&v, "backup_short_min", 120) as u32,
            backup_long_min: n(&v, "backup_long_min", 720) as u32,
            preset: s(&v, "preset", KEEP),
            modifiers,
            keys,
            instance_id: s(&v, "instance_id", "").trim().to_string(),
        }
    }

    /// Every problem the game would reject or that breaks the server, in UI order.
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        if self.server_name.is_empty() {
            out.push(Problem::NameEmpty);
        }
        if self.world.is_empty() {
            out.push(Problem::WorldEmpty);
        } else {
            if self.world.chars().count() > MAX_WORLD_LEN {
                out.push(Problem::WorldTooLong);
            }
            if !world_name_ok(&self.world) {
                out.push(Problem::WorldBadChars);
            }
        }
        if !self.server_name.is_empty() && self.server_name == self.world {
            out.push(Problem::NameEqualsWorld);
        }
        if self.password.is_empty() {
            if self.public {
                out.push(Problem::PasswordRequiredPublic);
            }
        } else {
            if self.password.chars().count() < MIN_PASSWORD_LEN {
                out.push(Problem::PasswordTooShort);
            }
            if !self.server_name.is_empty() && self.password.contains(&self.server_name) {
                out.push(Problem::PasswordContainsName);
            }
            if !self.world.is_empty() && self.password.contains(&self.world) {
                out.push(Problem::PasswordContainsWorld);
            }
        }
        // `-port` uses this port and the next one (and one more with crossplay).
        if self.port == 0 || self.port > 65533 {
            out.push(Problem::PortRange);
        }
        if self.backups > 0 && (self.save_interval_min > self.backup_short_min || self.save_interval_min > self.backup_long_min) {
            out.push(Problem::SaveAfterBackup);
        }
        if self.backups > 0 && self.backup_short_min > self.backup_long_min {
            out.push(Problem::BackupOrder);
        }
        out
    }

    /// Command-line arguments for `valheim_server`. `savedir` must be absolute.
    pub fn args(&self, savedir: &Path) -> Vec<String> {
        let mut a: Vec<String> = vec![
            "-nographics".into(),
            "-batchmode".into(),
            "-name".into(),
            self.server_name.clone(),
            "-port".into(),
            self.port.to_string(),
            "-world".into(),
            self.world.clone(),
            "-public".into(),
            if self.public { "1" } else { "0" }.into(),
            // Without -savedir the server writes into the player's own
            // %USERPROFILE%\AppData\LocalLow\IronGate\Valheim, mixing with their single-player worlds.
            "-savedir".into(),
            savedir.display().to_string(),
            "-saveinterval".into(),
            (self.save_interval_min.max(1) * 60).to_string(),
            "-backups".into(),
            self.backups.to_string(),
            "-backupshort".into(),
            (self.backup_short_min.max(1) * 60).to_string(),
            "-backuplong".into(),
            (self.backup_long_min.max(1) * 60).to_string(),
        ];
        if !self.password.is_empty() {
            a.push("-password".into());
            a.push(self.password.clone());
        }
        if self.crossplay {
            a.push("-crossplay".into());
        }
        if !self.instance_id.is_empty() {
            a.push("-instanceid".into());
            a.push(self.instance_id.clone());
        }
        // A preset overwrites modifiers, so it goes first.
        if self.preset != KEEP && PRESETS.contains(&self.preset.as_str()) {
            a.push("-preset".into());
            a.push(self.preset.clone());
        }
        for (name, value) in &self.modifiers {
            if MODIFIERS.iter().any(|(m, vals)| m == name && vals.contains(&value.as_str())) {
                a.push("-modifier".into());
                a.push(name.clone());
                a.push(value.clone());
            }
        }
        for k in &self.keys {
            a.push("-setkey".into());
            a.push(k.clone());
        }
        a
    }

    /// UDP ports the server uses.
    pub fn ports(&self, with_mods: bool) -> Vec<u16> {
        let mut p = vec![self.port, self.port.saturating_add(1)];
        // Crossplay opens a third port; many networked mods also use port+2.
        if self.crossplay || with_mods {
            p.push(self.port.saturating_add(2));
        }
        p
    }
}

/// A world name becomes a folder and file names; reject what Windows forbids.
pub fn world_name_ok(name: &str) -> bool {
    !name
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control())
        && !name.ends_with('.')
        && !name.ends_with(' ')
}

/// Replace the password in an argument list, for logs and the UI.
pub fn redact(args: &[String]) -> Vec<String> {
    let mut out = args.to_vec();
    for i in 0..out.len() {
        if out[i] == "-password" && i + 1 < out.len() {
            out[i + 1] = "*****".into();
        }
    }
    out
}
