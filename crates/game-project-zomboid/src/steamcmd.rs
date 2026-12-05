//! SteamCMD commands and output parsing for installing/updating the dedicated server (app 380870).
//!
//! Anonymous login is enough for the PZ dedicated server. Workshop items are NOT downloaded with
//! SteamCMD: the server downloads `WorkshopItems=` itself on start (that is how PZ is designed),
//! so UGSM only edits the ini and lets the server fetch them.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Steam branches of the dedicated server.
/// `public` is the default stable branch (Build 42 since 2026). Others were taken from SteamCMD
/// `app_info_print 380870` documentation in hosting guides; the real list must be fetched at runtime
/// with [`app_info_args`] + [`parse_branches`], this list is only an offline fallback.
pub const KNOWN_BRANCHES: &[(&str, &str)] = &[
    ("public", "Stable (default)"),
    ("legacy41", "Build 41 (legacy)"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
    pub description: Option<String>,
    pub build_id: Option<String>,
    pub password_protected: bool,
}

/// Arguments for SteamCMD to install or update into `dir`.
pub fn install_args(dir: &Path, branch: Option<&str>, validate: bool) -> Vec<String> {
    let mut a = vec![
        "+@ShutdownOnFailedCommand".into(),
        "1".into(),
        "+@NoPromptForPassword".into(),
        "1".into(),
        // force_install_dir must come before login
        "+force_install_dir".into(),
        dir.display().to_string(),
        "+login".into(),
        "anonymous".into(),
        "+app_update".into(),
        crate::SERVER_APP_ID.to_string(),
    ];
    if let Some(b) = branch.filter(|b| !b.is_empty() && *b != "public") {
        a.push("-beta".into());
        a.push(b.to_string());
    }
    if validate {
        a.push("validate".into());
    }
    a.push("+quit".into());
    a
}

/// Arguments to print app info (contains the `branches` block).
pub fn app_info_args() -> Vec<String> {
    vec![
        "+login".into(),
        "anonymous".into(),
        "+app_info_update".into(),
        "1".into(),
        "+app_info_print".into(),
        crate::SERVER_APP_ID.to_string(),
        "+quit".into(),
    ]
}

/// Extract branches from `app_info_print` output (VDF after the `"380870"` header).
pub fn parse_branches(output: &str) -> Vec<Branch> {
    let Some(start) = output.find(&format!("\"{}\"", crate::SERVER_APP_ID)) else {
        return Vec::new();
    };
    let Ok(doc) = crate::vdf::parse(&output[start..]) else {
        return Vec::new();
    };
    let id = crate::SERVER_APP_ID.to_string();
    let Some(b) = doc
        .path(&[&id, "depots", "branches"])
        .and_then(crate::vdf::Vdf::as_obj)
    else {
        return Vec::new();
    };
    b.iter()
        .map(|(name, v)| Branch {
            name: name.clone(),
            description: v
                .get("description")
                .and_then(|x| x.as_str())
                .map(str::to_string),
            build_id: v
                .get("buildid")
                .and_then(|x| x.as_str())
                .map(str::to_string),
            password_protected: v.get("pwdrequired").and_then(|x| x.as_str()) == Some("1"),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SteamCmdEvent {
    /// ` Update state (0x61) downloading, progress: 12.34 (123 / 456)`
    Progress {
        stage: String,
        percent: f32,
        done: u64,
        total: u64,
    },
    /// `Success! App '380870' fully installed.`
    Success,
    /// `ERROR! Failed to install app '380870' (Disk Write Failure)`
    Failed { reason: String },
    /// SteamCMD updating itself on first run.
    SelfUpdate,
}

pub fn parse_line(line: &str) -> Option<SteamCmdEvent> {
    let l = line.trim();
    if l.starts_with("Success! App") && l.contains("fully installed") {
        return Some(SteamCmdEvent::Success);
    }
    if let Some(rest) = l.strip_prefix("ERROR! ") {
        let reason = rest
            .rsplit_once('(')
            .map(|(_, r)| r.trim_end_matches(')').to_string())
            .unwrap_or_else(|| rest.to_string());
        return Some(SteamCmdEvent::Failed { reason });
    }
    if (l.starts_with('[') && l.contains("Downloading update"))
        || l.contains("Checking for available updates")
    {
        return Some(SteamCmdEvent::SelfUpdate);
    }
    if let Some(i) = l.find("Update state") {
        let s = &l[i..];
        let stage = s.split(')').nth(1)?.split(',').next()?.trim().to_string();
        let p = s.split("progress:").nth(1)?.trim();
        let percent: f32 = p.split_whitespace().next()?.parse().ok()?;
        let nums = p.split('(').nth(1)?.trim_end_matches(')');
        let (d, t) = nums.split_once('/')?;
        return Some(SteamCmdEvent::Progress {
            stage,
            percent,
            done: d.trim().parse().ok()?,
            total: t.trim().parse().ok()?,
        });
    }
    None
}

/// Human hint (localization key) for common SteamCMD failure reasons.
pub fn failure_hint(reason: &str) -> &'static str {
    let r = reason.to_ascii_lowercase();
    if r.contains("disk write") || r.contains("disk space") {
        "pz.steamcmd.disk"
    } else if r.contains("no subscription") {
        "pz.steamcmd.no_subscription"
    } else if r.contains("timeout") || r.contains("no connection") {
        "pz.steamcmd.network"
    } else if r.contains("missing file permissions") {
        "pz.steamcmd.permissions"
    } else {
        "pz.steamcmd.unknown"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args() {
        let a = install_args(Path::new("C:/srv/pz"), Some("legacy41"), true);
        let pos = |s: &str| a.iter().position(|x| x == s).unwrap();
        assert!(pos("+force_install_dir") < pos("+login"));
        assert!(a.windows(2).any(|w| w == ["-beta", "legacy41"]));
        assert_eq!(a.last().unwrap(), "+quit");
        let a = install_args(Path::new("x"), Some("public"), false);
        assert!(!a.contains(&"-beta".to_string()));
        assert!(!a.contains(&"validate".to_string()));
    }

    #[test]
    fn output() {
        assert_eq!(
            parse_line(" Update state (0x61) downloading, progress: 12.34 (123 / 456)"),
            Some(SteamCmdEvent::Progress {
                stage: "downloading".into(),
                percent: 12.34,
                done: 123,
                total: 456
            })
        );
        assert_eq!(
            parse_line("Success! App '380870' fully installed."),
            Some(SteamCmdEvent::Success)
        );
        assert_eq!(
            parse_line("ERROR! Failed to install app '380870' (Disk Write Failure)"),
            Some(SteamCmdEvent::Failed {
                reason: "Disk Write Failure".into()
            })
        );
        assert_eq!(failure_hint("Disk Write Failure"), "pz.steamcmd.disk");
    }

    #[test]
    fn branches() {
        let out = r#"AppID : 380870, change number : 1/2, last change : now
"380870"
{
    "common" { "name" "Project Zomboid Dedicated Server" }
    "depots"
    {
        "branches"
        {
            "public" { "buildid" "100" "timeupdated" "1" }
            "legacy41" { "buildid" "90" "description" "Build 41" }
            "secret" { "buildid" "1" "pwdrequired" "1" }
        }
    }
}
"#;
        let b = parse_branches(out);
        assert_eq!(b.len(), 3);
        let l = b.iter().find(|x| x.name == "legacy41").unwrap();
        assert_eq!(l.description.as_deref(), Some("Build 41"));
        assert!(
            b.iter()
                .find(|x| x.name == "secret")
                .unwrap()
                .password_protected
        );
    }
}
