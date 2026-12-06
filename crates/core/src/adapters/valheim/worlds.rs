//! Valheim worlds on disk and a consistent copy of a world while the server runs.
//!
//! Two formats exist in `<savedir>/worlds_local` (and the older `worlds`):
//! * before 1.0: `<World>.fwl` + `<World>.db` (+ `.old` copies);
//! * 1.0 and later: a folder `<World>/` with numbered saves `_main.<N>.fwl2`,
//!   `_main.<N>.db2`, chunk files, and `_main.<N>.ok` written last to commit
//!   save N. A save without its `.ok` is incomplete.
//!
//! The game also keeps its own rotating backups named `<World>_backup_…`;
//! those are not worlds.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorldFormat {
    Legacy,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldInfo {
    pub name: String,
    pub format: WorldFormat,
    /// Relative to the save folder.
    pub files: Vec<PathBuf>,
}

pub const WORLD_DIRS: [&str; 2] = ["worlds_local", "worlds"];

fn is_game_backup(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match lower.find("_backup_") {
        Some(i) => {
            let rest = &lower[i + "_backup_".len()..];
            rest.starts_with("auto-") || rest.chars().next().is_some_and(|c| c.is_ascii_digit())
        }
        None => false,
    }
}

/// Worlds in a save folder, both formats, game backups excluded. Read-only.
pub fn list_worlds(savedir: &Path) -> Vec<WorldInfo> {
    let mut found: BTreeMap<String, WorldInfo> = BTreeMap::new();
    for sub in WORLD_DIRS {
        let dir = savedir.join(sub);
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            if is_game_backup(&name) {
                continue;
            }
            if path.is_dir() {
                let has_fwl2 = std::fs::read_dir(&path)
                    .map(|rd| rd.flatten().any(|f| f.file_name().to_string_lossy().ends_with(".fwl2")))
                    .unwrap_or(false);
                if has_fwl2 {
                    found.entry(name.to_lowercase()).or_insert(WorldInfo {
                        name: name.clone(),
                        format: WorldFormat::Folder,
                        files: vec![PathBuf::from(sub).join(&name)],
                    });
                }
            } else if let Some(stem) = name.strip_suffix(".fwl") {
                let mut files = vec![PathBuf::from(sub).join(&name)];
                let db = format!("{stem}.db");
                if dir.join(&db).is_file() {
                    files.push(PathBuf::from(sub).join(db));
                }
                found.entry(stem.to_lowercase()).or_insert(WorldInfo {
                    name: stem.to_string(),
                    format: WorldFormat::Legacy,
                    files,
                });
            }
        }
    }
    found.into_values().collect()
}

pub fn find_world(savedir: &Path, name: &str) -> Option<WorldInfo> {
    list_worlds(savedir).into_iter().find(|w| w.name.eq_ignore_ascii_case(name))
}

/// Number of the newest committed save in a 1.0 world folder.
pub fn latest_complete_save(world_dir: &Path) -> Option<u64> {
    let rd = std::fs::read_dir(world_dir).ok()?;
    rd.flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_prefix("_main.")?.strip_suffix(".fwl2")?.parse::<u64>().ok()
        })
        .filter(|n| world_dir.join(format!("_main.{n}.ok")).is_file())
        .max()
}

type Signature = Vec<(PathBuf, u64, Option<SystemTime>)>;

/// Size and modification time of every file of a world, sorted.
fn signature(savedir: &Path, world: &WorldInfo) -> std::io::Result<Signature> {
    let mut out = Vec::new();
    for rel in &world.files {
        let p = savedir.join(rel);
        if p.is_dir() {
            walk(savedir, &p, &mut out)?;
        } else {
            let m = std::fs::metadata(&p)?;
            out.push((rel.clone(), m.len(), m.modified().ok()));
        }
    }
    out.sort();
    Ok(out)
}

fn walk(base: &Path, dir: &Path, out: &mut Signature) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if p.is_dir() {
            walk(base, &p, out)?;
        } else {
            let m = e.metadata()?;
            let rel = p.strip_prefix(base).unwrap_or(&p).to_path_buf();
            out.push((rel, m.len(), m.modified().ok()));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotReport {
    pub world: String,
    pub format: WorldFormat,
    /// Save number captured (1.0 worlds).
    pub save: Option<u64>,
    pub files: usize,
    pub bytes: u64,
    /// Attempts needed (a save landed during the earlier ones).
    pub attempts: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("world {0} not found")]
    NotFound(String),
    #[error("world {0} has no complete save yet")]
    NoCompleteSave(String),
    #[error("the server kept saving during the copy; try again later")]
    Unstable,
    #[error("file error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Copy one world from `savedir` into `dest` (same relative layout) so the
/// copy is one consistent save even while the server is running: the world's
/// files are fingerprinted before and after the copy, and the copy is redone
/// when the game saved in between. For 1.0 worlds only the newest committed
/// save is kept in the copy; incomplete saves are dropped.
///
/// Valheim cannot be told to save on demand from outside, so a running
/// server's copy holds its last autosave (or the save on shutdown).
pub fn copy_world_consistent(
    savedir: &Path,
    world_name: &str,
    dest: &Path,
    max_attempts: u32,
) -> Result<SnapshotReport, SnapshotError> {
    let io = |p: &Path| {
        let p = p.to_path_buf();
        move |source| SnapshotError::Io { path: p, source }
    };
    for attempt in 1..=max_attempts.max(1) {
        let world = find_world(savedir, world_name).ok_or_else(|| SnapshotError::NotFound(world_name.into()))?;
        let before = signature(savedir, &world).map_err(io(savedir))?;
        let save = match world.format {
            WorldFormat::Folder => Some(
                latest_complete_save(&savedir.join(&world.files[0]))
                    .ok_or_else(|| SnapshotError::NoCompleteSave(world.name.clone()))?,
            ),
            WorldFormat::Legacy => None,
        };
        if dest.exists() {
            std::fs::remove_dir_all(dest).map_err(io(dest))?;
        }
        let mut files = 0;
        let mut bytes = 0;
        for (rel, _, _) in &before {
            if let (Some(n), Some(file)) = (save, rel.file_name().map(|f| f.to_string_lossy().into_owned())) {
                // Keep only the committed save's numbered files; chunk files are shared.
                if let Some(num) = file
                    .strip_prefix("_main.")
                    .and_then(|r| r.split('.').next())
                    .and_then(|x| x.parse::<u64>().ok())
                    && num != n
                {
                    continue;
                }
            }
            let src = savedir.join(rel);
            let dst = dest.join(rel);
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            match std::fs::copy(&src, &dst) {
                Ok(n) => {
                    files += 1;
                    bytes += n;
                }
                // The game deletes the previous save right after committing a new one.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(SnapshotError::Io { path: src, source: e }),
            }
        }
        let after = signature(savedir, &world).map_err(io(savedir))?;
        if before == after {
            return Ok(SnapshotReport {
                world: world.name,
                format: world.format,
                save,
                files,
                bytes,
                attempts: attempt,
            });
        }
    }
    let _ = std::fs::remove_dir_all(dest);
    Err(SnapshotError::Unstable)
}
