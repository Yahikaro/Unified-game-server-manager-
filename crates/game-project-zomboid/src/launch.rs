//! Building the server command line.
//!
//! We launch the bundled Java directly instead of `ProjectZomboidServer.bat`:
//! * the `.bat` ends with `PAUSE`, which would hang on exit waiting for a key;
//! * a `cmd.exe` wrapper sits between our Job Object and Java and swallows Ctrl+C semantics;
//! * we need to control `-Xmx` and add `-servername` / `-cachedir`.
//!
//! To stay correct across game updates, JVM options are **read from the installed
//! `ProjectZomboidServer.bat`** (Windows) or `ProjectZomboid64.json` (Linux build) and only
//! memory flags are replaced. If neither can be parsed, a fallback copied from the
//! 42.22 `ProjectZomboidServer.bat` is used and a warning is returned.

use crate::paths::{DataLayout, InstallLayout};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MAIN_CLASS: &str = "zombie.network.GameServer";

/// JVM options of `ProjectZomboidServer.bat` shipped with 42.22 (memory flags removed).
const FALLBACK_JVM: &[&str] = &[
    "--enable-native-access=ALL-UNNAMED",
    "--add-exports=java.base/jdk.internal.misc=ALL-UNNAMED",
    "-XX:+UseZGC",
    "-XX:-CreateCoredumpOnCrash",
    "-XX:-OmitStackTraceInFastThrow",
    "-Djava.library.path=./natives/;./natives/win64/;./",
];
const FALLBACK_CLASSPATH: &str = "./;projectzomboid.jar";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JvmTemplate {
    pub jvm_args: Vec<String>,
    pub classpath: String,
    pub main_class: String,
    /// Where the template came from, for diagnostics.
    pub source: TemplateSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemplateSource {
    ServerBat,
    Json,
    Fallback,
}

/// Split a Windows command line into tokens (double quotes group, no escapes needed for our use).
fn split_cmdline(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut has = false;
    for c in s.chars() {
        match c {
            '"' => {
                in_q = !in_q;
                has = true;
            }
            c if c.is_whitespace() && !in_q => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

fn is_memory_flag(a: &str) -> bool {
    a.starts_with("-Xmx") || a.starts_with("-Xms")
}

fn dedup_keep_first(v: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    v.into_iter().filter(|a| seen.insert(a.clone())).collect()
}

/// Parse `ProjectZomboidServer.bat`.
pub fn template_from_bat(text: &str) -> Option<JvmTemplate> {
    let mut classpath_var = None;
    let mut java_line = None;
    for line in text.lines() {
        let t = line.trim();
        let upper = t.to_ascii_uppercase();
        if upper.starts_with("SET PZ_CLASSPATH=") {
            classpath_var = Some(t["SET PZ_CLASSPATH=".len()..].trim().to_string());
        }
        if upper.contains("JAVA") && t.contains(MAIN_CLASS) {
            java_line = Some(t.to_string());
        }
    }
    let tokens = split_cmdline(&java_line?);
    let main_pos = tokens.iter().position(|t| t == MAIN_CLASS)?;
    let mut jvm = Vec::new();
    let mut classpath = None;
    let mut i = 1; // skip java.exe
    while i < main_pos {
        let t = &tokens[i];
        if t == "-cp" || t == "-classpath" {
            let v = tokens.get(i + 1)?.clone();
            classpath = Some(if v.eq_ignore_ascii_case("%PZ_CLASSPATH%") {
                classpath_var.clone()?
            } else {
                v
            });
            i += 2;
            continue;
        }
        if !is_memory_flag(t) {
            jvm.push(t.clone());
        }
        i += 1;
    }
    Some(JvmTemplate {
        jvm_args: dedup_keep_first(jvm),
        classpath: classpath?,
        main_class: MAIN_CLASS.to_string(),
        source: TemplateSource::ServerBat,
    })
}

/// Parse `ProjectZomboid64.json` of the dedicated server (Linux build ships it; mainClass uses `/`).
pub fn template_from_json(text: &str) -> Option<JvmTemplate> {
    #[derive(Deserialize)]
    struct J {
        #[serde(rename = "mainClass")]
        main_class: String,
        classpath: Vec<String>,
        #[serde(rename = "vmArgs", default)]
        vm_args: Vec<String>,
    }
    let j: J = serde_json::from_str(text).ok()?;
    let main = j.main_class.replace('/', ".");
    if main != MAIN_CLASS {
        // That is the *client* json (MainScreenState), not the server one.
        return None;
    }
    let sep = if cfg!(windows) { ";" } else { ":" };
    Some(JvmTemplate {
        jvm_args: dedup_keep_first(
            j.vm_args
                .into_iter()
                .filter(|a| !is_memory_flag(a))
                .collect(),
        ),
        classpath: j.classpath.join(sep),
        main_class: main,
        source: TemplateSource::Json,
    })
}

pub fn fallback_template() -> JvmTemplate {
    JvmTemplate {
        jvm_args: FALLBACK_JVM.iter().map(|s| s.to_string()).collect(),
        classpath: FALLBACK_CLASSPATH.to_string(),
        main_class: MAIN_CLASS.to_string(),
        source: TemplateSource::Fallback,
    }
}

/// Load the template from an install directory (bat first, then json, then fallback).
pub fn load_template(install: &InstallLayout) -> JvmTemplate {
    if let Ok(t) = std::fs::read_to_string(install.start_bat()) {
        if let Some(t) = template_from_bat(&t) {
            return t;
        }
    }
    if let Ok(t) = std::fs::read_to_string(install.root.join("ProjectZomboid64.json")) {
        if let Some(t) = template_from_json(&t) {
            return t;
        }
    }
    fallback_template()
}

/// User-facing launch options (from the instance config).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaunchOptions {
    pub memory_mb: u32,
    /// `-Xms`; `None` = let the JVM decide (lower idle RAM use).
    pub initial_memory_mb: Option<u32>,
    /// Extra JVM options (Advanced mode). Memory flags here are rejected.
    pub extra_jvm_args: Vec<String>,
    /// Extra game options (Advanced mode), e.g. `-debug`.
    pub extra_game_args: Vec<String>,
    /// Only for the very first start (when the user DB does not exist yet).
    pub admin_password: Option<String>,
    /// `-ip` to bind a specific interface.
    pub bind_ip: Option<String>,
    /// Pass `-nosteam` (LAN/no-Steam mode; Workshop downloads are then impossible).
    pub no_steam: bool,
}

impl Default for LaunchOptions {
    fn default() -> Self {
        Self {
            memory_mb: 4096,
            initial_memory_mb: None,
            extra_jvm_args: Vec::new(),
            extra_game_args: Vec::new(),
            admin_password: None,
            bind_ip: None,
            no_steam: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Environment overrides. `_JAVA_OPTIONS` is cleared (the official .bat does the same):
    /// a user-wide value would otherwise silently change the server's memory flags.
    pub env: Vec<(String, Option<String>)>,
    /// Indices of `args` that contain secrets and must be masked in logs/UI.
    pub secret_arg_indices: Vec<usize>,
}

impl LaunchSpec {
    /// Command line for display, with secrets masked.
    pub fn display(&self) -> String {
        let mut parts = vec![self.program.display().to_string()];
        for (i, a) in self.args.iter().enumerate() {
            parts.push(if self.secret_arg_indices.contains(&i) {
                "******".into()
            } else {
                a.clone()
            });
        }
        parts.join(" ")
    }
}

pub fn build_launch_spec(
    install: &InstallLayout,
    data: &DataLayout,
    template: &JvmTemplate,
    opts: &LaunchOptions,
) -> crate::Result<LaunchSpec> {
    if opts.memory_mb < 1024 {
        return Err(crate::Error::InvalidValue {
            key: "memory_mb".into(),
            msg: "at least 1024 MB".into(),
        });
    }
    if let Some(xms) = opts.initial_memory_mb {
        if xms > opts.memory_mb {
            return Err(crate::Error::InvalidValue {
                key: "initial_memory_mb".into(),
                msg: "-Xms must not exceed -Xmx".into(),
            });
        }
    }
    if let Some(bad) = opts.extra_jvm_args.iter().find(|a| is_memory_flag(a)) {
        return Err(crate::Error::InvalidValue {
            key: "extra_jvm_args".into(),
            msg: format!("{bad}: set memory in the memory field"),
        });
    }
    for a in &opts.extra_game_args {
        if a.starts_with("-servername")
            || a.starts_with("-cachedir")
            || a.starts_with("-adminpassword")
        {
            return Err(crate::Error::InvalidValue {
                key: "extra_game_args".into(),
                msg: format!("{a} is managed by UGSM"),
            });
        }
    }
    let mut args: Vec<String> = Vec::new();
    args.extend(template.jvm_args.iter().cloned());
    if let Some(xms) = opts.initial_memory_mb {
        args.push(format!("-Xms{xms}m"));
    }
    args.push(format!("-Xmx{}m", opts.memory_mb));
    args.extend(opts.extra_jvm_args.iter().cloned());
    args.push("-cp".into());
    args.push(template.classpath.clone());
    args.push(template.main_class.clone());
    args.push("-servername".into());
    args.push(data.name.as_str().to_string());
    args.push(format!("-cachedir={}", path_arg(&data.root)));
    if let Some(ip) = &opts.bind_ip {
        args.push("-ip".into());
        args.push(ip.clone());
    }
    if opts.no_steam {
        args.push("-nosteam".into());
    }
    let mut secret = Vec::new();
    if let Some(pw) = &opts.admin_password {
        if data.user_db().exists() {
            // The game ignores it once the admin exists; don't leak it into the process list for nothing.
        } else {
            args.push("-adminpassword".into());
            secret.push(args.len());
            args.push(pw.clone());
        }
    }
    args.extend(opts.extra_game_args.iter().cloned());
    Ok(LaunchSpec {
        program: install.java_exe(),
        args,
        cwd: install.root.clone(),
        env: vec![
            ("_JAVA_OPTIONS".into(), None),
            ("JAVA_TOOL_OPTIONS".into(), None),
        ],
        secret_arg_indices: secret,
    })
}

fn path_arg(p: &Path) -> String {
    p.display().to_string()
}

/// How UGSM stops the server gracefully: `quit` on stdin saves the world and exits.
/// Large worlds with many mods can take over a minute to save, hence the generous timeout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopStrategy {
    StdinCommand { command: String, timeout: Duration },
    Rcon { command: String, timeout: Duration },
}

pub fn stop_strategy(rcon_available: bool) -> StopStrategy {
    // stdin is preferred: it works without RCON being configured and is owned by ugsm-host.
    let _ = rcon_available;
    StopStrategy::StdinCommand {
        command: "quit".into(),
        timeout: Duration::from_secs(180),
    }
}

/// Commands accepted on stdin (no leading `/`). Same set works over RCON.
pub const SAVE_COMMAND: &str = "save";
pub const PLAYERS_COMMAND: &str = "players";

/// Build `servermsg "text"` safely (quotes in the text are replaced).
pub fn servermsg(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| {
            if c == '"' || c == '\n' || c == '\r' {
                '\''
            } else {
                c
            }
        })
        .collect();
    format!("servermsg \"{clean}\"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::ServerName;

    // Verbatim from a 42.22 Windows install.
    const BAT: &str = "@setlocal enableextensions\r\n@cd /d \"%~dp0\"\r\nSET _JAVA_OPTIONS=\r\nSET PZ_CLASSPATH=./;projectzomboid.jar\r\n\".\\jre64\\bin\\java.exe\" --enable-native-access=ALL-UNNAMED --add-exports=java.base/jdk.internal.misc=ALL-UNNAMED -XX:+UseZGC -XX:-CreateCoredumpOnCrash -XX:-OmitStackTraceInFastThrow -Xmx3072m -XX:+UseZGC -Djava.library.path=./natives/;./natives/win64/;./ -cp %PZ_CLASSPATH% zombie.network.GameServer\r\nPAUSE\r\n";

    #[test]
    fn parses_real_bat() {
        let t = template_from_bat(BAT).unwrap();
        assert_eq!(t.classpath, "./;projectzomboid.jar");
        assert_eq!(t.main_class, MAIN_CLASS);
        assert!(!t.jvm_args.iter().any(|a| a.starts_with("-Xmx")));
        assert_eq!(t.jvm_args.iter().filter(|a| *a == "-XX:+UseZGC").count(), 1);
        assert_eq!(
            t.jvm_args,
            fallback_template().jvm_args,
            "fallback mirrors 42.22 bat"
        );
    }

    #[test]
    fn json_template() {
        let server = r#"{"mainClass":"zombie/network/GameServer","classpath":["java/.","java/projectzomboid.jar"],"vmArgs":["-Xmx8g","-Dzomboid.steam=1"]}"#;
        let t = template_from_json(server).unwrap();
        assert_eq!(t.jvm_args, vec!["-Dzomboid.steam=1"]);
        let client =
            r#"{"mainClass":"zombie/gameStates/MainScreenState","classpath":["."],"vmArgs":[]}"#;
        assert!(template_from_json(client).is_none());
    }

    #[test]
    fn builds_spec() {
        let dir = tempfile::tempdir().unwrap();
        let install = InstallLayout::new("/pz");
        let data = DataLayout::new(dir.path(), ServerName::new("s1").unwrap());
        let opts = LaunchOptions {
            memory_mb: 6144,
            admin_password: Some("secret".into()),
            ..Default::default()
        };
        let spec = build_launch_spec(&install, &data, &fallback_template(), &opts).unwrap();
        let a = &spec.args;
        assert!(a.contains(&"-Xmx6144m".to_string()));
        let main = a.iter().position(|x| x == MAIN_CLASS).unwrap();
        assert_eq!(a[main - 2], "-cp");
        assert_eq!(a[main + 1], "-servername");
        assert_eq!(a[main + 2], "s1");
        assert!(a[main + 3].starts_with("-cachedir="));
        assert!(spec.display().contains("******"));
        assert!(!spec.display().contains("secret"));
        assert_eq!(spec.cwd, PathBuf::from("/pz"));

        // admin password is not passed once the DB exists
        std::fs::create_dir_all(dir.path().join("db")).unwrap();
        std::fs::write(data.user_db(), b"").unwrap();
        let spec = build_launch_spec(&install, &data, &fallback_template(), &opts).unwrap();
        assert!(!spec.args.contains(&"secret".to_string()));

        let bad = LaunchOptions {
            extra_jvm_args: vec!["-Xmx1g".into()],
            ..Default::default()
        };
        assert!(build_launch_spec(&install, &data, &fallback_template(), &bad).is_err());
        let bad = LaunchOptions {
            memory_mb: 512,
            ..Default::default()
        };
        assert!(build_launch_spec(&install, &data, &fallback_template(), &bad).is_err());
    }

    #[test]
    fn servermsg_escapes() {
        assert_eq!(
            servermsg("Restart in \"5\" min"),
            "servermsg \"Restart in '5' min\""
        );
    }
}
