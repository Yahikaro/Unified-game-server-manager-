//! A [`GameAdapter`] built from a [`GamePackage`]. It only implements what
//! the package describes, so the capability mask stays honest: no mods, no
//! RCON, no safe-save for packaged games.

use super::kv;
use super::package::{GamePackage, InstallSpec, KvFormat, Os, Platform, ReadySpec, StopSpec};
use crate::adapter::config::*;
use crate::adapter::console::{ConsoleInput, SuggestedCommand};
use crate::adapter::install::*;
use crate::adapter::lifecycle::*;
use crate::adapter::versions::{GameVersion, Variant, VersionCatalog};
use crate::adapter::*;
use crate::instance::InstanceManifest;
use crate::net::{BoxFuture, Fetcher};
use crate::{Error, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

pub struct DeclarativeAdapter {
    pkg: GamePackage,
    descriptor: GameDescriptor,
    os: Os,
}

fn parse_rgb(hex: &str) -> Rgb {
    let c = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0x80);
    Rgb(c(1), c(3), c(5))
}

impl DeclarativeAdapter {
    pub fn new(pkg: GamePackage) -> Self {
        Self::for_os(pkg, Os::current())
    }

    /// For tests: pretend to run on another OS.
    pub fn for_os(pkg: GamePackage, os: Os) -> Self {
        let id = pkg.id.clone();
        let descriptor = GameDescriptor {
            id: id.clone(),
            title_key: format!("games.{id}.title"),
            artwork: id.clone(),
            accent: parse_rgb(&pkg.accent),
            limitations: pkg
                .limitations
                .iter()
                .map(|l| Limitation {
                    key: format!("games.{id}.limitations.{l}"),
                })
                .collect(),
            requirements: pkg.requirements,
            adapter_version: pkg.version.clone(),
        };
        Self { pkg, descriptor, os }
    }

    pub fn package(&self) -> &GamePackage {
        &self.pkg
    }

    fn platform(&self) -> Result<&Platform> {
        self.pkg.platform(self.os).ok_or_else(|| {
            Error::Install(crate::install::InstallError::NotAvailable(format!(
                "{} has no server for this operating system",
                self.pkg.id
            )))
        })
    }

    fn label(&self, rest: &str) -> String {
        format!("games.{}.{rest}", self.pkg.id)
    }

    fn values_from_files(&self, root: &Path) -> Result<ConfigValues> {
        let mut out = ConfigValues::new();
        for file in &self.pkg.config.files {
            let path = root.join(&file.path);
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(Error::io(path, e)),
            };
            let parsed = kv::parse(&text);
            for f in self.pkg.config.fields.iter().filter(|f| f.file == file.path) {
                let raw = parsed.get(&(f.section.clone(), f.key.clone()));
                let v = raw.and_then(|r| from_text(&f.kind, r)).unwrap_or_else(|| f.default.clone());
                out.insert(f.id.clone(), v);
            }
        }
        Ok(out)
    }

    fn expand(&self, arg: &str, root: &Path, values: &ConfigValues) -> String {
        let mut out = arg.replace("{instance}", &root.display().to_string());
        for f in &self.pkg.config.fields {
            let token = format!("{{field:{}}}", f.id);
            if out.contains(&token) {
                let v = values.get(&f.id).unwrap_or(&f.default);
                out = out.replace(&token, &to_text(v));
            }
        }
        out
    }
}

/// Config file text → JSON value of the field's kind.
fn from_text(kind: &FieldKind, raw: &str) -> Option<Value> {
    match kind {
        FieldKind::Bool => match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(Value::Bool(true)),
            "false" | "0" | "no" | "off" => Some(Value::Bool(false)),
            _ => None,
        },
        FieldKind::Integer { .. } | FieldKind::Port => raw.parse::<i64>().ok().map(Value::from),
        _ => Some(Value::String(raw.to_string())),
    }
}

fn to_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn check_value(id: &str, kind: &FieldKind, v: &Value) -> Result<()> {
    let bad = |reason: String| {
        Err(Error::InvalidInput {
            field: "config",
            reason: format!("{id}: {reason}"),
        })
    };
    match (kind, v) {
        (FieldKind::Bool, Value::Bool(_)) => Ok(()),
        (FieldKind::Integer { min, max, .. }, Value::Number(n)) => match n.as_i64() {
            Some(x) if (*min..=*max).contains(&x) => Ok(()),
            _ => bad(format!("must be between {min} and {max}")),
        },
        (FieldKind::Port, Value::Number(n)) => match n.as_u64() {
            Some(1..=65535) => Ok(()),
            _ => bad("must be a port 1–65535".into()),
        },
        (FieldKind::Choice { options }, Value::String(s)) if options.contains(s) => Ok(()),
        (FieldKind::Choice { .. }, _) => bad("not one of the options".into()),
        (FieldKind::Text { max_len, .. }, Value::String(s)) if s.chars().count() <= *max_len as usize && kv::is_safe_value(s) => {
            Ok(())
        }
        (FieldKind::Path { .. }, Value::String(s)) if kv::is_safe_value(s) => Ok(()),
        _ => bad("wrong type or unsafe text".into()),
    }
}

impl GameAdapter for DeclarativeAdapter {
    fn descriptor(&self) -> &GameDescriptor {
        &self.descriptor
    }
    fn lifecycle(&self) -> &dyn Lifecycle {
        self
    }
    fn installer(&self) -> Option<&dyn Installer> {
        self.pkg.platform(self.os).map(|_| self as &dyn Installer)
    }
    fn config(&self) -> Option<&dyn ConfigSchema> {
        (!self.pkg.config.fields.is_empty()).then_some(self as &dyn ConfigSchema)
    }
    fn console(&self) -> Option<&dyn ConsoleInput> {
        self.pkg.console.stdin.then_some(self as &dyn ConsoleInput)
    }
    fn versions(&self) -> Option<&dyn VersionCatalog> {
        self.pkg.game_version.as_ref().map(|_| self as &dyn VersionCatalog)
    }
}

const XNA_URL: &str = "https://www.microsoft.com/download/details.aspx?id=20914";

/// Fail with a readable error when a Windows component the server needs is
/// missing, instead of letting the game crash with a .NET exception.
fn check_components(requires: &[String]) -> Result<()> {
    for id in requires {
        if id == "xna40" && cfg!(windows) && !xna40_installed() {
            return Err(crate::Error::Adapter {
                game: "catalog",
                code: "catalog.xna_missing",
                message: XNA_URL.into(),
            });
        }
    }
    Ok(())
}

/// Microsoft XNA Framework 4.0 Redistributable sets `Installed=1` in the 32-bit registry view.
#[cfg(all(windows, not(test)))]
fn xna40_installed() -> bool {
    use std::os::windows::process::CommandExt;
    ["/reg:32", "/reg:64"].iter().any(|view| {
        std::process::Command::new("reg")
            .args([
                "query",
                r"HKLM\SOFTWARE\Microsoft\XNA\Framework\v4.0",
                "/v",
                "Installed",
                view,
            ])
            .creation_flags(0x0800_0000)
            .output()
            .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("0x1"))
    })
}

// Tests run on machines without XNA; the registry probe itself is trivial.
#[cfg(any(not(windows), test))]
fn xna40_installed() -> bool {
    true
}

impl Lifecycle for DeclarativeAdapter {
    fn launch_spec(&self, inst: &InstanceManifest, ctx: &LaunchContext) -> Result<LaunchSpec> {
        let p = self.platform()?;
        check_components(&p.requires)?;
        let root = &ctx.instance_root;
        let values = self.values_from_files(root)?;
        let mut args: Vec<String> = p.args.iter().map(|a| self.expand(a, root, &values)).collect();
        args.extend(inst.config.advanced.extra_args.iter().cloned());
        let mut env = p.env.clone();
        env.extend(inst.config.advanced.env.clone());
        Ok(LaunchSpec {
            program: root.join(&p.executable),
            args,
            working_dir: root.clone(),
            env,
        })
    }

    fn stop_strategy(&self, _: &InstanceManifest) -> StopStrategy {
        match &self.pkg.stop {
            StopSpec::StdinCommand { command, timeout_secs } => StopStrategy::StdinCommand {
                command: command.clone(),
                timeout: Duration::from_secs(*timeout_secs),
            },
            StopSpec::CtrlC { timeout_secs } => StopStrategy::CtrlC {
                timeout: Duration::from_secs(*timeout_secs),
            },
        }
    }

    fn readiness(&self, _: &InstanceManifest) -> Readiness {
        match &self.pkg.readiness {
            ReadySpec::OutputContains { text } => Readiness::OutputContains { text: text.clone() },
            ReadySpec::ProcessStarted => Readiness::ProcessStarted,
        }
    }
}

impl Installer for DeclarativeAdapter {
    fn plan(&self, _req: &InstallRequest) -> Result<InstallPlan> {
        let p = self.platform()?;
        let mut steps = Vec::new();
        let mut download_bytes = 0u64;
        for s in &p.install {
            steps.push(match s {
                InstallSpec::Download { url, sha256, size, file } => {
                    download_bytes += size;
                    InstallStep::Download {
                        url: url.clone(),
                        sha256: Some(sha256.clone()),
                        sha1: None,
                        dest: file.into(),
                    }
                }
                InstallSpec::Extract { archive, subdir } => InstallStep::ExtractLocal {
                    archive: archive.into(),
                    subdir: subdir.as_ref().map(Into::into),
                    dest: ".".into(),
                },
                InstallSpec::SteamCmd { app_id, branch } => InstallStep::SteamCmd {
                    app_id: *app_id,
                    branch: branch.clone(),
                    dir: ".".into(),
                },
            });
        }
        for f in &self.pkg.config.files {
            if let Some(t) = &f.template {
                steps.push(InstallStep::WriteFile {
                    path: f.path.clone().into(),
                    contents: t.clone(),
                });
            }
        }
        Ok(InstallPlan {
            steps,
            download_bytes: (download_bytes > 0).then_some(download_bytes),
            disk_bytes: Some(u64::from(self.pkg.requirements.min_disk_mb) * 1024 * 1024),
            agreements: self
                .pkg
                .agreements
                .iter()
                .enumerate()
                .map(|(i, a)| Agreement {
                    label_key: self.label(&format!("agreements.{i}")),
                    url: a.url.clone(),
                })
                .collect(),
        })
    }

    fn init_instance(&self, instance: &mut InstanceManifest, _plan: &InstallPlan, _options: &InstallOptions) {
        instance.extra.insert(
            "package".into(),
            serde_json::json!({ "id": self.pkg.id, "version": self.pkg.version }),
        );
    }
}

impl VersionCatalog for DeclarativeAdapter {
    fn variants(&self) -> Vec<Variant> {
        Vec::new()
    }

    fn list<'a>(&'a self, _variant: Option<&'a str>, _fetcher: &'a dyn Fetcher) -> BoxFuture<'a, Result<Vec<GameVersion>>> {
        // A package pins one game server version (its download is hashed).
        let v = self
            .pkg
            .game_version
            .clone()
            .into_iter()
            .map(|id| GameVersion { id, stable: true })
            .collect();
        Box::pin(async move { Ok(v) })
    }
}

impl ConsoleInput for DeclarativeAdapter {
    fn suggested_commands(&self) -> Vec<SuggestedCommand> {
        self.pkg
            .console
            .commands
            .iter()
            .enumerate()
            .map(|(i, c)| SuggestedCommand {
                command: c.clone(),
                label_key: self.label(&format!("commands.{i}")),
            })
            .collect()
    }
}

impl ConfigSchema for DeclarativeAdapter {
    fn fields(&self, _: &InstanceManifest) -> Result<Vec<ConfigField>> {
        Ok(self
            .pkg
            .config
            .fields
            .iter()
            .map(|f| {
                let format = self.pkg.config.files.iter().find(|x| x.path == f.file).map(|x| x.format);
                ConfigField {
                    id: f.id.clone(),
                    label_key: self.label(&format!("fields.{}", f.id)),
                    kind: f.kind.clone(),
                    level: f.level,
                    location: FieldLocation::File {
                        path: f.file.clone().into(),
                        format: if format == Some(KvFormat::Ini) {
                            FileFormat::Ini
                        } else {
                            FileFormat::Cfg
                        },
                        key: match &f.section {
                            Some(s) => format!("{s}.{}", f.key),
                            None => f.key.clone(),
                        },
                    },
                    default: f.default.clone(),
                    needs_restart: f.needs_restart,
                }
            })
            .collect())
    }

    fn read(&self, _: &InstanceManifest, root: &Path) -> Result<ConfigValues> {
        self.values_from_files(root)
    }

    fn plan_write(&self, _: &InstanceManifest, root: &Path, values: &ConfigValues) -> Result<ChangePlan> {
        let mut files = Vec::new();
        for file in &self.pkg.config.files {
            let mut changes: BTreeMap<kv::Key, String> = BTreeMap::new();
            for f in self.pkg.config.fields.iter().filter(|f| f.file == file.path) {
                if let Some(v) = values.get(&f.id) {
                    check_value(&f.id, &f.kind, v)?;
                    changes.insert((f.section.clone(), f.key.clone()), to_text(v));
                }
            }
            if changes.is_empty() {
                continue;
            }
            let path = root.join(&file.path);
            let before = match std::fs::read_to_string(&path) {
                Ok(t) => Some(t),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => return Err(Error::io(path, e)),
            };
            let base = before.clone().or_else(|| file.template.clone()).unwrap_or_default();
            let after = kv::patch(&base, &changes);
            if before.as_deref() != Some(after.as_str()) {
                files.push(FileChange {
                    path: file.path.clone().into(),
                    before,
                    after,
                });
            }
        }
        Ok(ChangePlan {
            files,
            requires_backup: false,
        })
    }
}
