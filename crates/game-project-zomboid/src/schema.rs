//! Config schema exposed in the UI (Basic / Advanced) for `<server>.ini`.
//!
//! Only well-known keys get typed editors. Every other key of the file (there are ~145 in 42.22,
//! and mods may add more) stays visible in Advanced mode as a raw `key=value` editor, so nothing
//! is hidden from experienced admins. Ranges come from the comments the game writes into the ini
//! (`Min: 1 Max: 254 Default: 32`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    Basic,
    Advanced,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldKind {
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Float {
        min: f64,
        max: f64,
    },
    Text {
        max_len: usize,
    },
    /// Password-like: never logged, masked in UI.
    Secret,
    Port,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub key: &'static str,
    pub kind: FieldKind,
    pub level: Level,
    /// Localization key: `pz.config.<key>.label` / `.help`.
    pub l10n: &'static str,
    pub default: &'static str,
    /// Value can be applied to a running server via `reloadoptions` (otherwise restart needed).
    pub live_reload: bool,
}

const fn f(
    key: &'static str,
    kind: FieldKind,
    level: Level,
    l10n: &'static str,
    default: &'static str,
    live: bool,
) -> Field {
    Field {
        key,
        kind,
        level,
        l10n,
        default,
        live_reload: live,
    }
}

use FieldKind::*;
use Level::*;

/// Keys managed by the Mods screen; hidden from the generic editor to avoid two sources of truth.
pub const MANAGED_KEYS: &[&str] = &["Mods", "WorkshopItems", "Map"];

pub fn fields() -> Vec<Field> {
    vec![
        f(
            "PublicName",
            Text { max_len: 64 },
            Basic,
            "pz.config.public_name",
            "My PZ Server",
            true,
        ),
        f(
            "PublicDescription",
            Text { max_len: 512 },
            Basic,
            "pz.config.public_description",
            "",
            true,
        ),
        f("Public", Bool, Basic, "pz.config.public", "false", false),
        f("Password", Secret, Basic, "pz.config.password", "", true),
        f(
            "MaxPlayers",
            Int { min: 1, max: 254 },
            Basic,
            "pz.config.max_players",
            "32",
            true,
        ),
        f(
            "DefaultPort",
            Port,
            Basic,
            "pz.config.default_port",
            "16261",
            false,
        ),
        f("UDPPort", Port, Basic, "pz.config.udp_port", "16262", false),
        f("PVP", Bool, Basic, "pz.config.pvp", "true", true),
        f(
            "PauseEmpty",
            Bool,
            Basic,
            "pz.config.pause_empty",
            "true",
            true,
        ),
        f("Open", Bool, Basic, "pz.config.open", "true", true),
        f(
            "ServerWelcomeMessage",
            Text { max_len: 1024 },
            Basic,
            "pz.config.welcome",
            "",
            true,
        ),
        f(
            "SaveWorldEveryMinutes",
            Int {
                min: 0,
                max: 2_147_483_647,
            },
            Basic,
            "pz.config.save_every_minutes",
            "0",
            true,
        ),
        f(
            "SafehouseAllowLoot",
            Bool,
            Basic,
            "pz.config.safehouse_allow_loot",
            "true",
            true,
        ),
        f(
            "PlayerSafehouse",
            Bool,
            Basic,
            "pz.config.player_safehouse",
            "false",
            true,
        ),
        f(
            "SleepAllowed",
            Bool,
            Basic,
            "pz.config.sleep_allowed",
            "false",
            true,
        ),
        f(
            "RCONPort",
            Port,
            Advanced,
            "pz.config.rcon_port",
            "27015",
            false,
        ),
        f(
            "RCONPassword",
            Secret,
            Advanced,
            "pz.config.rcon_password",
            "",
            false,
        ),
        f(
            "SteamVAC",
            Bool,
            Advanced,
            "pz.config.steam_vac",
            "true",
            false,
        ),
        f("UPnP", Bool, Advanced, "pz.config.upnp", "true", false),
        f(
            "DoLuaChecksum",
            Bool,
            Advanced,
            "pz.config.lua_checksum",
            "true",
            false,
        ),
        f(
            "PingLimit",
            Int {
                min: 0,
                max: 2_147_483_647,
            },
            Advanced,
            "pz.config.ping_limit",
            "0",
            true,
        ),
        f(
            "DenyLoginOnOverloadedServer",
            Bool,
            Advanced,
            "pz.config.deny_overloaded",
            "true",
            true,
        ),
        f(
            "MaxAccountsPerUser",
            Int {
                min: 0,
                max: 2_147_483_647,
            },
            Advanced,
            "pz.config.max_accounts",
            "0",
            true,
        ),
        f(
            "VoiceEnable",
            Bool,
            Advanced,
            "pz.config.voice",
            "true",
            false,
        ),
        f(
            "BackupsOnStart",
            Bool,
            Advanced,
            "pz.config.backups_on_start",
            "true",
            false,
        ),
        f(
            "BackupsCount",
            Int { min: 1, max: 300 },
            Advanced,
            "pz.config.backups_count",
            "5",
            false,
        ),
        f(
            "BackupsPeriod",
            Int { min: 0, max: 1500 },
            Advanced,
            "pz.config.backups_period",
            "0",
            false,
        ),
        f(
            "BackupsOnVersionChange",
            Bool,
            Advanced,
            "pz.config.backups_on_version_change",
            "true",
            false,
        ),
        f(
            "SpeedLimit",
            Float {
                min: 10.0,
                max: 150.0,
            },
            Advanced,
            "pz.config.speed_limit",
            "70.0",
            true,
        ),
        f(
            "AntiCheatSpeed",
            Int { min: 1, max: 4 },
            Advanced,
            "pz.config.anticheat_speed",
            "4",
            false,
        ),
    ]
}

pub fn field(key: &str) -> Option<Field> {
    fields().into_iter().find(|f| f.key == key)
}

/// Validate a value for a key. Unknown keys accept any single-line text.
pub fn validate(key: &str, value: &str) -> Result<(), String> {
    if value.contains(['\n', '\r']) {
        return Err("single line only".into());
    }
    let Some(fd) = field(key) else { return Ok(()) };
    match fd.kind {
        Bool => matches!(value, "true" | "false")
            .then_some(())
            .ok_or_else(|| "true or false".into()),
        Int { min, max } => match value.parse::<i64>() {
            Ok(v) if (min..=max).contains(&v) => Ok(()),
            _ => Err(format!("integer {min}..{max}")),
        },
        Float { min, max } => match value.parse::<f64>() {
            Ok(v) if v >= min && v <= max => Ok(()),
            _ => Err(format!("number {min}..{max}")),
        },
        Text { max_len } => (value.chars().count() <= max_len)
            .then_some(())
            .ok_or_else(|| format!("max {max_len} characters")),
        Secret => Ok(()),
        Port => match value.parse::<u16>() {
            Ok(p) if p >= 1024 => Ok(()),
            _ => Err("port 1024..65535".into()),
        },
    }
}

/// Network ports the server will use, from ini values (with game defaults).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ports {
    /// UDP, players connect here.
    pub game: u16,
    /// UDP, second game port.
    pub udp: u16,
    /// TCP, only when RCONPassword is set.
    pub rcon: Option<u16>,
}

pub fn ports(ini: &crate::ini::IniDocument) -> Ports {
    let p = |k: &str, d: u16| ini.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(d);
    let rcon_on = ini
        .get("RCONPassword")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    Ports {
        game: p("DefaultPort", 16261),
        udp: p("UDPPort", 16262),
        rcon: rcon_on.then(|| p("RCONPort", 27015)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates() {
        assert!(validate("MaxPlayers", "12").is_ok());
        assert!(validate("MaxPlayers", "0").is_err());
        assert!(validate("MaxPlayers", "255").is_err());
        assert!(validate("PVP", "yes").is_err());
        assert!(validate("DefaultPort", "80").is_err());
        assert!(validate("SomeModOption", "anything").is_ok());
        assert!(validate("PublicName", "a\nb").is_err());
    }

    #[test]
    fn unique_keys() {
        let f = fields();
        let mut k: Vec<_> = f.iter().map(|x| x.key).collect();
        k.sort();
        k.dedup();
        assert_eq!(k.len(), f.len());
        assert!(
            f.iter().all(|x| validate(x.key, x.default).is_ok()),
            "defaults must validate"
        );
    }

    #[test]
    fn port_detection() {
        let ini = crate::ini::IniDocument::parse(
            "DefaultPort=16271\nUDPPort=16272\nRCONPort=27015\nRCONPassword=\n",
        );
        assert_eq!(
            ports(&ini),
            Ports {
                game: 16271,
                udp: 16272,
                rcon: None
            }
        );
        let ini = crate::ini::IniDocument::parse("RCONPassword=x\n");
        assert_eq!(ports(&ini).rcon, Some(27015));
    }
}
