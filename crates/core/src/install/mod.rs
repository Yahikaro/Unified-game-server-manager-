//! Generic installation machinery: download cache, archives, Java runtimes,
//! SteamCMD, and an executor for adapters' declarative install plans.

pub mod archive;
pub mod cache;
pub mod java;
pub mod procguard;
pub mod steamcmd;

use crate::adapter::install::{InstallPlan, InstallStep, RuntimeKind};
use crate::net::{Fetcher, NetError};
use cache::{CacheError, Checksum, DownloadCache};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Net(#[from] NetError),
    #[error(transparent)]
    Cache(#[from] CacheError),
    #[error(transparent)]
    Archive(#[from] archive::ArchiveError),
    #[error("not available: {0}")]
    NotAvailable(String),
    #[error("{tool} failed: {message}")]
    Tool { tool: String, message: String },
    #[error("file error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("installation cancelled")]
    Cancelled,
}

impl InstallError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        InstallError::Io {
            path: path.into(),
            source,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            InstallError::Net(NetError::Status { .. }) => "install.http_status",
            InstallError::Net(_) => "install.network",
            InstallError::Cache(CacheError::Mismatch { .. }) => "install.checksum",
            InstallError::Cache(_) => "install.cache",
            InstallError::Archive(_) => "install.archive",
            InstallError::NotAvailable(_) => "install.not_available",
            InstallError::Tool { .. } => "install.tool_failed",
            InstallError::Io { .. } => "install.io",
            InstallError::Cancelled => "install.cancelled",
        }
    }
}

/// Progress of the whole plan, sent to the UI.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InstallProgress {
    pub step: usize,
    pub steps: usize,
    /// Localization key describing the current step (`install.step.<kind>`).
    pub label_key: &'static str,
    /// Optional detail, e.g. a file name or "Java 21".
    pub detail: String,
    /// 0.0–1.0 within the step, when known.
    pub fraction: Option<f32>,
}

pub struct InstallEnv<'a> {
    pub fetcher: &'a dyn Fetcher,
    pub cache: &'a DownloadCache,
    pub runtimes_dir: &'a Path,
    pub instance_root: &'a Path,
    pub cancel: &'a std::sync::atomic::AtomicBool,
}

fn resolve(root: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() { p.to_path_buf() } else { root.join(p) }
}

/// Place a cached file at `dest`: hard link when possible (no extra disk
/// space), otherwise copy.
fn place(cached: &Path, dest: &Path) -> Result<(), InstallError> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| InstallError::io(parent, e))?;
    }
    let _ = std::fs::remove_file(dest);
    if std::fs::hard_link(cached, dest).is_err() {
        std::fs::copy(cached, dest).map_err(|e| InstallError::io(dest, e))?;
    }
    Ok(())
}

/// Move everything inside `from` into `to`, merging folders and replacing files.
fn move_tree(from: &Path, to: &Path) -> Result<(), InstallError> {
    std::fs::create_dir_all(to).map_err(|e| InstallError::io(to, e))?;
    for entry in std::fs::read_dir(from).map_err(|e| InstallError::io(from, e))? {
        let entry = entry.map_err(|e| InstallError::io(from, e))?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        let is_dir = entry.file_type().map_err(|e| InstallError::io(&src, e))?.is_dir();
        if is_dir && dst.is_dir() {
            move_tree(&src, &dst)?;
            continue;
        }
        if dst.is_file() {
            std::fs::remove_file(&dst).map_err(|e| InstallError::io(&dst, e))?;
        }
        std::fs::rename(&src, &dst).map_err(|e| InstallError::io(&dst, e))?;
    }
    Ok(())
}

/// Unpack `archive` (relative to the server folder) into a scratch folder
/// inside `.ugsm`, move the wanted part into place, then clean up.
fn extract_into(root: &Path, archive: &Path, subdir: Option<&Path>, dest: &Path) -> Result<(), InstallError> {
    let archive_path = resolve(root, archive);
    let scratch = root.join(crate::instance::MANIFEST_DIR).join("extract");
    let _ = std::fs::remove_dir_all(&scratch);
    archive::extract(&archive_path, &scratch)?;
    let source = match subdir {
        Some(s) => scratch.join(s),
        None => scratch.clone(),
    };
    if !source.is_dir() {
        let _ = std::fs::remove_dir_all(&scratch);
        return Err(InstallError::NotAvailable(format!(
            "folder {} is missing in {}",
            subdir.unwrap_or(Path::new(".")).display(),
            archive.display()
        )));
    }
    move_tree(&source, &resolve(root, dest))?;
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::remove_file(&archive_path).map_err(|e| InstallError::io(&archive_path, e))?;
    Ok(())
}

/// Execute an install plan step by step.
pub async fn execute(
    plan: &InstallPlan,
    env: &InstallEnv<'_>,
    report: &(dyn Fn(InstallProgress) + Send + Sync),
) -> Result<(), InstallError> {
    use std::sync::atomic::Ordering;
    let steps = plan.steps.len();
    std::fs::create_dir_all(env.instance_root).map_err(|e| InstallError::io(env.instance_root, e))?;
    for (i, step) in plan.steps.iter().enumerate() {
        if env.cancel.load(Ordering::SeqCst) {
            return Err(InstallError::Cancelled);
        }
        let progress = |label_key: &'static str, detail: String, fraction: Option<f32>| {
            report(InstallProgress {
                step: i + 1,
                steps,
                label_key,
                detail,
                fraction,
            })
        };
        match step {
            InstallStep::Download { url, sha256, sha1, dest } => {
                let name = dest
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "download".into());
                let checksum = sha256
                    .clone()
                    .map(Checksum::Sha256)
                    .or_else(|| sha1.clone().map(Checksum::Sha1));
                progress("install.step.download", name.clone(), Some(0.0));
                let cb = |done: u64, total: Option<u64>| {
                    progress(
                        "install.step.download",
                        name.clone(),
                        total.map(|t| done as f32 / t.max(1) as f32),
                    );
                };
                let cached = env.cache.fetch(env.fetcher, url, checksum.as_ref(), &name, &cb).await?;
                place(&cached, &resolve(env.instance_root, dest))?;
            }
            InstallStep::Extract {
                url,
                sha256,
                subdir,
                dest,
            } => {
                let name = url
                    .trim_end_matches('/')
                    .rsplit('/')
                    .take(2)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("-")
                    + ".zip";
                let checksum = sha256.clone().map(Checksum::Sha256);
                progress("install.step.extract", name.clone(), Some(0.0));
                let cb = |done: u64, total: Option<u64>| {
                    progress(
                        "install.step.extract",
                        name.clone(),
                        total.map(|t| done as f32 / t.max(1) as f32),
                    );
                };
                let cached = env.cache.fetch(env.fetcher, url, checksum.as_ref(), &name, &cb).await?;
                let dest = resolve(env.instance_root, dest);
                match subdir {
                    Some(sub) => {
                        archive::extract_zip_subdir(&cached, sub, &dest)?;
                    }
                    None => archive::extract(&cached, &dest)?,
                }
            }
            InstallStep::ExtractLocal { archive, subdir, dest } => {
                let name = archive.display().to_string();
                progress("install.step.extract", name, None);
                extract_into(env.instance_root, archive, subdir.as_deref(), dest)?;
            }
            InstallStep::Runtime {
                kind: RuntimeKind::Java,
                major,
            } => {
                progress("install.step.java", format!("Java {major}"), None);
                let cb = |done: u64, total: Option<u64>| {
                    progress(
                        "install.step.java",
                        format!("Java {major}"),
                        total.map(|t| done as f32 / t.max(1) as f32),
                    );
                };
                java::JavaRuntimes::new(env.runtimes_dir.join("java"))
                    .ensure(*major, env.fetcher, env.cache, &cb)
                    .await?;
            }
            InstallStep::SteamCmd { app_id, branch, dir } => {
                progress("install.step.steamcmd", format!("app {app_id}"), None);
                let steam = steamcmd::SteamCmd::new(env.runtimes_dir.join("steamcmd"));
                steam.ensure(env.fetcher, env.cache).await?;
                let on_event = |ev: steamcmd::SteamEvent| {
                    if let steamcmd::SteamEvent::Progress { phase, percent } = ev {
                        progress("install.step.steamcmd", phase, Some(percent / 100.0));
                    }
                };
                steam
                    .app_update(
                        &resolve(env.instance_root, dir),
                        *app_id,
                        branch.as_deref(),
                        &on_event,
                        env.cancel,
                    )
                    .await?;
            }
            InstallStep::Run {
                program,
                args,
                working_dir,
            } => {
                let program = resolve(env.instance_root, program);
                progress(
                    "install.step.run",
                    program
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    None,
                );
                let mut cmd = tokio::process::Command::new(&program);
                cmd.args(args)
                    .current_dir(resolve(env.instance_root, working_dir))
                    .stdin(std::process::Stdio::null())
                    .kill_on_drop(true);
                #[cfg(windows)]
                cmd.creation_flags(0x0800_0000);
                let out = cmd.output().await.map_err(|e| InstallError::io(&program, e))?;
                if !out.status.success() {
                    let tail: String = String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .rev()
                        .take(20)
                        .collect::<Vec<_>>()
                        .join("\n");
                    return Err(InstallError::Tool {
                        tool: program.display().to_string(),
                        message: tail,
                    });
                }
            }
            InstallStep::WriteFile { path, contents } => {
                let p = resolve(env.instance_root, path);
                progress("install.step.write", path.display().to_string(), None);
                crate::fsutil::write_atomic(&p, contents.as_bytes()).map_err(|e| InstallError::Tool {
                    tool: "write".into(),
                    message: e.to_string(),
                })?;
            }
        }
        progress(step_label(step), String::new(), Some(1.0));
    }
    Ok(())
}

fn step_label(step: &InstallStep) -> &'static str {
    match step {
        InstallStep::Download { .. } => "install.step.download",
        InstallStep::Extract { .. } | InstallStep::ExtractLocal { .. } => "install.step.extract",
        InstallStep::Runtime { .. } => "install.step.java",
        InstallStep::SteamCmd { .. } => "install.step.steamcmd",
        InstallStep::Run { .. } => "install.step.run",
        InstallStep::WriteFile { .. } => "install.step.write",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fake::FakeFetcher;
    use sha1::Digest;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    #[tokio::test]
    async fn runs_download_and_write_steps_with_progress() {
        let dir = tempfile::tempdir().unwrap();
        let f = FakeFetcher::default().with("https://x/server.jar", b"jar".to_vec());
        let cache = DownloadCache::new(dir.path().join("cache"));
        let root = dir.path().join("srv");
        let plan = InstallPlan {
            steps: vec![
                InstallStep::Download {
                    url: "https://x/server.jar".into(),
                    sha256: None,
                    sha1: Some(hex::encode(sha1::Sha1::digest(b"jar"))),
                    dest: "server.jar".into(),
                },
                InstallStep::WriteFile {
                    path: "eula.txt".into(),
                    contents: "eula=true\n".into(),
                },
            ],
            download_bytes: None,
            disk_bytes: None,
            agreements: vec![],
        };
        let seen = Mutex::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let env = InstallEnv {
            fetcher: &f,
            cache: &cache,
            runtimes_dir: &dir.path().join("rt"),
            instance_root: &root,
            cancel: &cancel,
        };
        execute(&plan, &env, &|p| seen.lock().unwrap().push(p)).await.unwrap();
        assert_eq!(std::fs::read(root.join("server.jar")).unwrap(), b"jar");
        assert_eq!(std::fs::read_to_string(root.join("eula.txt")).unwrap(), "eula=true\n");
        let seen = seen.into_inner().unwrap();
        assert!(
            seen.iter()
                .any(|p| p.step == 2 && p.steps == 2 && p.label_key == "install.step.write")
        );
    }

    #[tokio::test]
    async fn extracts_a_subfolder_of_a_downloaded_zip() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let mut zip_bytes = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_bytes));
            for (name, body) in [
                ("1461/Windows/Server.exe", "exe"),
                ("1461/Windows/sub/a.dll", "dll"),
                ("1461/Linux/server", "elf"),
            ] {
                w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                w.write_all(body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let sha = hex::encode(sha2::Sha256::digest(&zip_bytes));
        let f = FakeFetcher::default().with("https://x/s.zip", zip_bytes);
        let cache = DownloadCache::new(dir.path().join("cache"));
        let root = dir.path().join("srv");
        let plan = InstallPlan {
            steps: vec![
                InstallStep::Download {
                    url: "https://x/s.zip".into(),
                    sha256: Some(sha),
                    sha1: None,
                    dest: "s.zip".into(),
                },
                InstallStep::ExtractLocal {
                    archive: "s.zip".into(),
                    subdir: Some("1461/Windows".into()),
                    dest: ".".into(),
                },
            ],
            download_bytes: None,
            disk_bytes: None,
            agreements: vec![],
        };
        let cancel = AtomicBool::new(false);
        let env = InstallEnv {
            fetcher: &f,
            cache: &cache,
            runtimes_dir: &dir.path().join("rt"),
            instance_root: &root,
            cancel: &cancel,
        };
        execute(&plan, &env, &|_| {}).await.unwrap();
        assert_eq!(std::fs::read_to_string(root.join("Server.exe")).unwrap(), "exe");
        assert_eq!(std::fs::read_to_string(root.join("sub/a.dll")).unwrap(), "dll");
        assert!(!root.join("server").exists(), "other platforms are not unpacked");
        assert!(!root.join("s.zip").exists(), "archive is removed");
        assert!(!root.join(".ugsm/extract").exists(), "scratch is removed");

        // A missing subfolder is a clear error, not an empty server.
        let bad = InstallPlan {
            steps: vec![
                plan.steps[0].clone(),
                InstallStep::ExtractLocal {
                    archive: "s.zip".into(),
                    subdir: Some("1461/Mac".into()),
                    dest: ".".into(),
                },
            ],
            ..plan
        };
        assert!(matches!(
            execute(&bad, &env, &|_| {}).await,
            Err(InstallError::NotAvailable(_))
        ));
    }

    #[tokio::test]
    async fn cancel_stops_before_next_step() {
        let dir = tempfile::tempdir().unwrap();
        let f = FakeFetcher::default();
        let cache = DownloadCache::new(dir.path().join("cache"));
        let plan = InstallPlan {
            steps: vec![InstallStep::WriteFile {
                path: "a".into(),
                contents: "x".into(),
            }],
            download_bytes: None,
            disk_bytes: None,
            agreements: vec![],
        };
        let cancel = AtomicBool::new(true);
        let env = InstallEnv {
            fetcher: &f,
            cache: &cache,
            runtimes_dir: dir.path(),
            instance_root: dir.path(),
            cancel: &cancel,
        };
        assert!(matches!(execute(&plan, &env, &|_| {}).await, Err(InstallError::Cancelled)));
    }
}
