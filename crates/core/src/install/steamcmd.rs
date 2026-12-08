//! SteamCMD: one shared copy per machine, anonymous login only.

use super::cache::DownloadCache;
use super::{InstallError, archive};
use crate::net::Fetcher;
use std::path::{Path, PathBuf};

pub const STEAMCMD_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip";

#[derive(Debug, Clone, PartialEq)]
pub enum SteamEvent {
    Progress { phase: String, percent: f32 },
    Success,
    Error(String),
}

/// Arguments for an anonymous `app_update`. `force_install_dir` must come
/// before `login`, otherwise SteamCMD ignores it.
pub fn app_update_args(dir: &Path, app_id: u32, branch: Option<&str>, validate: bool) -> Vec<String> {
    let mut update = format!("{app_id}");
    if let Some(b) = branch.filter(|b| !b.is_empty() && *b != "public") {
        update.push_str(&format!(" -beta {b}"));
    }
    if validate {
        update.push_str(" validate");
    }
    vec![
        "+force_install_dir".into(),
        dir.display().to_string(),
        "+login".into(),
        "anonymous".into(),
        "+app_update".into(),
        update,
        "+quit".into(),
    ]
}

/// Parse one line of SteamCMD output.
/// Examples:
/// ` Update state (0x61) downloading, progress: 45.23 (123 / 456)`
/// `Success! App '380870' fully installed.`
/// `Error! App '380870' state is 0x202 after update job.`
pub fn parse_line(line: &str) -> Option<SteamEvent> {
    let l = line.trim();
    if l.starts_with("Success! App") {
        return Some(SteamEvent::Success);
    }
    if l.starts_with("Error!") || l.starts_with("ERROR!") || l.contains("FAILED (") {
        return Some(SteamEvent::Error(l.to_string()));
    }
    let rest = l.strip_prefix("Update state (")?;
    let (_, rest) = rest.split_once(") ")?;
    let (phase, rest) = rest.split_once(", progress: ")?;
    let percent: f32 = rest.split_whitespace().next()?.parse().ok()?;
    Some(SteamEvent::Progress {
        phase: phase.trim().to_string(),
        percent,
    })
}

pub struct SteamCmd {
    dir: PathBuf,
}

impl SteamCmd {
    /// `dir` is `<runtimes>/steamcmd`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn exe(&self) -> PathBuf {
        self.dir.join(if cfg!(windows) { "steamcmd.exe" } else { "steamcmd.sh" })
    }

    pub async fn ensure(&self, fetcher: &dyn Fetcher, cache: &DownloadCache) -> Result<PathBuf, InstallError> {
        let exe = self.exe();
        if exe.is_file() {
            return Ok(exe);
        }
        if !cfg!(windows) {
            return Err(InstallError::NotAvailable(
                "SteamCMD auto-install is implemented for Windows only".into(),
            ));
        }
        let zip = cache.fetch(fetcher, STEAMCMD_URL, None, "steamcmd.zip", &|_, _| {}).await?;
        archive::extract(&zip, &self.dir)?;
        Ok(exe)
    }

    /// Run an anonymous app_update, reporting progress. SteamCMD exits with a
    /// non-zero code on some successful runs, so success is decided by output.
    pub async fn app_update(
        &self,
        install_dir: &Path,
        app_id: u32,
        branch: Option<&str>,
        on_event: &(dyn Fn(SteamEvent) + Send + Sync),
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<(), InstallError> {
        use std::sync::atomic::Ordering;
        use tokio::io::{AsyncBufReadExt, BufReader};
        std::fs::create_dir_all(install_dir).map_err(|e| InstallError::io(install_dir, e))?;
        let mut cmd = tokio::process::Command::new(self.exe());
        cmd.args(app_update_args(install_dir, app_id, branch, true))
            .current_dir(&self.dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = cmd.spawn().map_err(|e| InstallError::io(&self.exe(), e))?;
        // Dies together with UGSM, whatever way UGSM ends.
        super::procguard::contain(&child);
        let pid = child.id();
        let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        let mut outcome: Option<SteamEvent> = None;
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
        loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) => {
                        tracing::debug!(topic = "install", line = %line, "steamcmd");
                        if let Some(ev) = parse_line(&line) {
                            if matches!(ev, SteamEvent::Success | SteamEvent::Error(_)) {
                                outcome = Some(ev.clone());
                            }
                            on_event(ev);
                        }
                    }
                    _ => break,
                },
                _ = tick.tick() => {
                    if cancel.load(Ordering::SeqCst) {
                        super::procguard::kill_tree(pid);
                        let _ = child.kill().await;
                        return Err(InstallError::Cancelled);
                    }
                }
            }
        }
        let _ = child.wait().await;
        match outcome {
            Some(SteamEvent::Success) => Ok(()),
            Some(SteamEvent::Error(e)) => Err(InstallError::Tool {
                tool: "SteamCMD".into(),
                message: e,
            }),
            _ => Err(InstallError::Tool {
                tool: "SteamCMD".into(),
                message: "finished without reporting success".into(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_order_and_branch() {
        let a = app_update_args(Path::new("C:/srv"), 380870, Some("unstable"), true);
        assert_eq!(a[0], "+force_install_dir");
        assert_eq!(a[2], "+login");
        assert_eq!(a[5], "380870 -beta unstable validate");
        assert_eq!(app_update_args(Path::new("x"), 896660, Some("public"), false)[5], "896660");
    }

    #[test]
    fn parses_progress_and_outcomes() {
        assert_eq!(
            parse_line(" Update state (0x61) downloading, progress: 45.23 (123 / 456)"),
            Some(SteamEvent::Progress {
                phase: "downloading".into(),
                percent: 45.23
            })
        );
        assert_eq!(
            parse_line("Success! App '896660' fully installed."),
            Some(SteamEvent::Success)
        );
        assert!(matches!(
            parse_line("Error! App '380870' state is 0x202 after update job."),
            Some(SteamEvent::Error(_))
        ));
        assert_eq!(parse_line("Loading Steam API...OK"), None);
    }
}
