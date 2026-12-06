//! Finding Java installations and parsing their versions.

use super::probes::JavaProbe;
use crate::adapter::maintenance::JavaRequirement;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JavaInstall {
    /// Path of the `java` executable.
    pub path: PathBuf,
    pub major: u32,
    /// Full version string, e.g. `21.0.2` or `1.8.0_392`.
    pub version: String,
}

/// Major version of a Java version string: `21.0.2` → 21, `1.8.0_392` → 8,
/// `17` → 17, `21-ea` → 21.
pub fn parse_major(version: &str) -> Option<u32> {
    let leading_number = |s: &str| -> Option<u32> {
        let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    };
    let mut parts = version.trim().split('.');
    let first = leading_number(parts.next()?)?;
    if first == 1 {
        // Legacy scheme: 1.<major>.<minor>_<update>
        parts.next().and_then(leading_number)
    } else {
        Some(first)
    }
}

/// `JAVA_VERSION` from a JDK/JRE `release` file (`JAVA_VERSION="21.0.2"`).
pub fn parse_release_file(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim() != "JAVA_VERSION" {
            return None;
        }
        let v = value.trim().trim_matches('"').trim();
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// Version from `java -version` output (printed on stderr), e.g.
/// `openjdk version "21.0.2" 2024-01-16` or `java version "1.8.0_392"`.
pub fn parse_version_output(output: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let start = line.find("version \"")? + "version \"".len();
        let rest = &line[start..];
        let v = &rest[..rest.find('"')?];
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// Requirement as shown to the user: `17+`, `17–21` or `17`.
pub fn format_requirement(req: &JavaRequirement) -> String {
    match req.max_major {
        None => format!("{}+", req.min_major),
        Some(max) if max == req.min_major => max.to_string(),
        Some(max) => format!("{}\u{2013}{}", req.min_major, max),
    }
}

pub fn satisfies(req: &JavaRequirement, major: u32) -> bool {
    major >= req.min_major && req.max_major.is_none_or(|max| major <= max)
}

fn java_exe_name() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

/// Installation described by `<home>/release`, if any.
fn from_java_home(home: &Path) -> Option<JavaInstall> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    let version = parse_release_file(&text)?;
    Some(JavaInstall {
        path: home.join("bin").join(java_exe_name()),
        major: parse_major(&version)?,
        version,
    })
}

/// The `java` executable found on `PATH`, if any.
fn java_on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(java_exe_name()))
        .find(|candidate| candidate.is_file())
}

/// Run `<java> -version` with a timeout and parse its output.
fn query_executable(java: &Path) -> Option<JavaInstall> {
    let mut cmd = Command::new(java);
    cmd.arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    // `java -version` prints a few lines, far below the pipe buffer size, so
    // polling without draining the pipes cannot deadlock.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let output = child.wait_with_output().ok()?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    let version = parse_version_output(&text)?;
    Some(JavaInstall {
        path: java.to_path_buf(),
        major: parse_major(&version)?,
        version,
    })
}

/// Scans `<runtimes_dir>/java/*/release`, `JAVA_HOME/release` and the `java`
/// on `PATH` (`java -version`). Duplicates (same executable) are removed.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemJavaProbe;

impl JavaProbe for SystemJavaProbe {
    fn installations(&self, runtimes_dir: &Path) -> Vec<JavaInstall> {
        let mut found = Vec::new();
        if let Ok(entries) = std::fs::read_dir(runtimes_dir.join("java")) {
            let mut homes: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            homes.sort();
            found.extend(homes.iter().filter_map(|h| from_java_home(h)));
        }
        if let Some(home) = std::env::var_os("JAVA_HOME").filter(|h| !h.is_empty()) {
            found.extend(from_java_home(Path::new(&home)));
        }
        if let Some(java) = java_on_path() {
            found.extend(query_executable(&java));
        }
        dedupe(found)
    }
}

/// Remove installations pointing to the same executable (symlinks resolved).
fn dedupe(installs: Vec<JavaInstall>) -> Vec<JavaInstall> {
    let mut seen = HashSet::new();
    installs
        .into_iter()
        .filter(|i| seen.insert(std::fs::canonicalize(&i.path).unwrap_or_else(|_| i.path.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn majors() {
        assert_eq!(parse_major("21.0.2"), Some(21));
        assert_eq!(parse_major("1.8.0_392"), Some(8));
        assert_eq!(parse_major("17"), Some(17));
        assert_eq!(parse_major("21-ea"), Some(21));
        assert_eq!(parse_major("11.0.22+7"), Some(11));
        assert_eq!(parse_major(""), None);
        assert_eq!(parse_major("abc"), None);
        assert_eq!(parse_major("1"), None);
    }

    #[test]
    fn release_file() {
        let text = "IMPLEMENTOR=\"Eclipse Adoptium\"\nJAVA_VERSION=\"21.0.2\"\nJAVA_VERSION_DATE=\"2024-01-16\"\n";
        assert_eq!(parse_release_file(text).as_deref(), Some("21.0.2"));
        assert_eq!(
            parse_release_file("JAVA_VERSION=\"1.8.0_392\"\r\n").as_deref(),
            Some("1.8.0_392")
        );
        assert_eq!(parse_release_file("JAVA_VERSION=17.0.1").as_deref(), Some("17.0.1"));
        assert_eq!(parse_release_file("JAVA_VERSION_DATE=\"2024\"\n"), None);
        assert_eq!(parse_release_file("JAVA_VERSION=\"\""), None);
    }

    #[test]
    fn version_output() {
        let openjdk = "openjdk version \"21.0.2\" 2024-01-16\nOpenJDK Runtime Environment Temurin-21.0.2+13 (build 21.0.2+13)\n";
        assert_eq!(parse_version_output(openjdk).as_deref(), Some("21.0.2"));
        let oracle = "java version \"1.8.0_392\"\nJava(TM) SE Runtime Environment (build 1.8.0_392-b08)\n";
        assert_eq!(parse_version_output(oracle).as_deref(), Some("1.8.0_392"));
        let noisy = "Picked up JAVA_TOOL_OPTIONS: -Xmx1g\nopenjdk version \"17.0.9\" 2023-10-17\n";
        assert_eq!(parse_version_output(noisy).as_deref(), Some("17.0.9"));
        assert_eq!(parse_version_output("command not found"), None);
    }

    #[test]
    fn requirement_format_and_range() {
        let open = JavaRequirement {
            min_major: 17,
            max_major: None,
        };
        let closed = JavaRequirement {
            min_major: 17,
            max_major: Some(21),
        };
        assert_eq!(format_requirement(&open), "17+");
        assert_eq!(format_requirement(&closed), "17\u{2013}21");
        assert_eq!(
            format_requirement(&JavaRequirement {
                min_major: 8,
                max_major: Some(8)
            }),
            "8"
        );
        assert!(satisfies(&open, 25));
        assert!(!satisfies(&open, 11));
        assert!(satisfies(&closed, 21));
        assert!(!satisfies(&closed, 22));
    }

    #[test]
    fn scans_runtimes_dir_and_dedupes() {
        let dir = tempfile::tempdir().unwrap();
        let jdk21 = dir.path().join("java").join("temurin-21");
        let jdk8 = dir.path().join("java").join("temurin-8");
        std::fs::create_dir_all(&jdk21).unwrap();
        std::fs::create_dir_all(&jdk8).unwrap();
        std::fs::create_dir_all(dir.path().join("java").join("broken")).unwrap();
        std::fs::write(jdk21.join("release"), "JAVA_VERSION=\"21.0.2\"\n").unwrap();
        std::fs::write(jdk8.join("release"), "JAVA_VERSION=\"1.8.0_392\"\n").unwrap();

        let found = SystemJavaProbe.installations(dir.path());
        let ours: Vec<_> = found.iter().filter(|i| i.path.starts_with(dir.path())).collect();
        assert_eq!(ours.len(), 2, "{found:?}");
        assert_eq!(ours[0].major, 21);
        assert_eq!(ours[0].path, jdk21.join("bin").join(java_exe_name()));
        assert_eq!(ours[1].major, 8);
        assert_eq!(ours[1].version, "1.8.0_392");

        let twice = dedupe(vec![ours[0].clone(), ours[0].clone()]);
        assert_eq!(twice.len(), 1);
    }
}
