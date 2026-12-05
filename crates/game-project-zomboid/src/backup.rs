//! What to back up and how to do it safely for a Project Zomboid server.
//!
//! PZ has no `save-off` (unlike Minecraft): after `save` the server keeps writing chunks when
//! players move or when `SaveWorldEveryMinutes` fires. So a live backup is:
//! `save` → wait for [`crate::output::OutputEvent::SaveFinished`] → copy → compare a size/mtime
//! snapshot taken before and after the copy → retry (max 3) → otherwise mark "may be inconsistent".
//! A backup of a stopped server is always consistent.
//!
//! The game's own backups (`BackupsOnStart`, `<cachedir>/backups/{startup,version}/backup_N.zip`)
//! are listed read-only; UGSM never deletes or rotates them, they belong to the game.

use crate::paths::DataLayout;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetKind {
    /// World + accounts DB + this server's configs. Small enough to run on a schedule.
    World,
    /// Whole data dir except logs and the game's own backups (before mod changes / updates).
    ServerData,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupTarget {
    pub kind: TargetKind,
    pub root: PathBuf,
    /// Paths relative to `root` (files or directories).
    pub include: Vec<PathBuf>,
    /// Relative paths (prefix match) to skip.
    pub exclude: Vec<PathBuf>,
}

pub fn target(data: &DataLayout, kind: TargetKind) -> BackupTarget {
    let n = data.name.as_str();
    match kind {
        TargetKind::World => BackupTarget {
            kind,
            root: data.root.clone(),
            include: vec![
                PathBuf::from("Saves").join("Multiplayer").join(n),
                PathBuf::from("db").join(format!("{n}.db")),
                PathBuf::from("Server").join(format!("{n}.ini")),
                PathBuf::from("Server").join(format!("{n}_SandboxVars.lua")),
                PathBuf::from("Server").join(format!("{n}_spawnregions.lua")),
                PathBuf::from("Server").join(format!("{n}_spawnpoints.lua")),
            ],
            exclude: vec![],
        },
        TargetKind::ServerData => BackupTarget {
            kind,
            root: data.root.clone(),
            include: vec![PathBuf::from(".")],
            exclude: vec![
                PathBuf::from("Logs"),
                PathBuf::from("backups"),
                PathBuf::from("server-console.txt"),
                PathBuf::from(".ugsm").join("backups"),
            ],
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Strategy {
    /// Server is stopped: plain copy.
    Offline,
    /// Server is running: `save`, wait for the save marker, copy, verify stability.
    SaveThenVerify {
        save_timeout: Duration,
        max_attempts: u8,
    },
}

pub fn strategy(running: bool) -> Strategy {
    if running {
        Strategy::SaveThenVerify {
            save_timeout: Duration::from_secs(120),
            max_attempts: 3,
        }
    } else {
        Strategy::Offline
    }
}

/// Size + mtime of every file of a target, used to detect writes during the copy.
pub type Snapshot = BTreeMap<PathBuf, (u64, SystemTime)>;

fn excluded(rel: &Path, t: &BackupTarget) -> bool {
    t.exclude.iter().any(|e| rel.starts_with(e))
}

fn walk(root: &Path, rel: &Path, t: &BackupTarget, out: &mut Snapshot) -> std::io::Result<()> {
    let abs = root.join(rel);
    let meta = match std::fs::symlink_metadata(&abs) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if excluded(rel, t) || meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        for e in std::fs::read_dir(&abs)? {
            let e = e?;
            let child = if rel == Path::new(".") {
                PathBuf::from(e.file_name())
            } else {
                rel.join(e.file_name())
            };
            walk(root, &child, t, out)?;
        }
    } else if meta.is_file() {
        out.insert(rel.to_path_buf(), (meta.len(), meta.modified()?));
    }
    Ok(())
}

/// List files of a target with size/mtime. Missing include paths are skipped (e.g. no spawnpoints file).
pub fn snapshot(t: &BackupTarget) -> crate::Result<Snapshot> {
    let mut out = Snapshot::new();
    for inc in &t.include {
        walk(&t.root, inc, t, &mut out).map_err(|e| crate::Error::io(t.root.join(inc), e))?;
    }
    Ok(out)
}

/// Files that changed between two snapshots (added, removed or modified).
pub fn changed_files(before: &Snapshot, after: &Snapshot) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = before
        .iter()
        .filter(|(p, m)| after.get(*p) != Some(m))
        .map(|(p, _)| p.clone())
        .chain(after.keys().filter(|p| !before.contains_key(*p)).cloned())
        .collect();
    v.sort();
    v.dedup();
    v
}

pub fn total_size(s: &Snapshot) -> u64 {
    s.values().map(|(len, _)| len).sum()
}

/// One of the game's own backup archives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuiltinBackup {
    /// `startup` (BackupsOnStart), `version` (BackupsOnVersionChange) or `period`.
    pub kind: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

pub fn list_builtin_backups(data: &DataLayout) -> Vec<BuiltinBackup> {
    let root = data.builtin_backups();
    let mut out = Vec::new();
    for kind_dir in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        if !kind_dir.path().is_dir() {
            continue;
        }
        let kind = kind_dir.file_name().to_string_lossy().to_string();
        for f in std::fs::read_dir(kind_dir.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let p = f.path();
            if p.extension().and_then(|e| e.to_str()) == Some("zip") {
                let m = f.metadata().ok();
                out.push(BuiltinBackup {
                    kind: kind.clone(),
                    path: p,
                    size: m.as_ref().map(|m| m.len()).unwrap_or(0),
                    modified: m.and_then(|m| m.modified().ok()),
                });
            }
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.modified));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::ServerName;
    use std::fs;

    fn setup() -> (tempfile::TempDir, DataLayout) {
        let d = tempfile::tempdir().unwrap();
        let data = DataLayout::new(d.path(), ServerName::new("s1").unwrap());
        fs::create_dir_all(data.save_dir().join("map")).unwrap();
        fs::write(data.save_dir().join("map_meta.bin"), b"abc").unwrap();
        fs::write(data.save_dir().join("map").join("0_0.bin"), b"x").unwrap();
        fs::create_dir_all(d.path().join("db")).unwrap();
        fs::write(data.user_db(), b"db").unwrap();
        fs::create_dir_all(d.path().join("Server")).unwrap();
        fs::write(data.ini(), b"PVP=true").unwrap();
        fs::create_dir_all(d.path().join("Logs")).unwrap();
        fs::write(d.path().join("Logs").join("a.txt"), b"log").unwrap();
        fs::create_dir_all(d.path().join("backups").join("startup")).unwrap();
        fs::write(
            d.path()
                .join("backups")
                .join("startup")
                .join("backup_1.zip"),
            b"zip",
        )
        .unwrap();
        // another server's save must not be included in World target
        fs::create_dir_all(d.path().join("Saves").join("Multiplayer").join("other")).unwrap();
        fs::write(
            d.path()
                .join("Saves")
                .join("Multiplayer")
                .join("other")
                .join("x.bin"),
            b"o",
        )
        .unwrap();
        (d, data)
    }

    #[test]
    fn world_target_files() {
        let (_d, data) = setup();
        let s = snapshot(&target(&data, TargetKind::World)).unwrap();
        let names: Vec<String> = s
            .keys()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            names,
            vec![
                "Saves/Multiplayer/s1/map/0_0.bin",
                "Saves/Multiplayer/s1/map_meta.bin",
                "Server/s1.ini",
                "db/s1.db"
            ]
        );
        assert_eq!(total_size(&s), 1 + 3 + 8 + 2);
    }

    #[test]
    fn server_data_excludes_logs_and_builtin() {
        let (_d, data) = setup();
        let s = snapshot(&target(&data, TargetKind::ServerData)).unwrap();
        assert!(s
            .keys()
            .all(|p| !p.starts_with("Logs") && !p.starts_with("backups")));
        assert!(s.keys().any(|p| p.starts_with("Saves/Multiplayer/other")));
    }

    #[test]
    fn detects_changes() {
        let (_d, data) = setup();
        let t = target(&data, TargetKind::World);
        let a = snapshot(&t).unwrap();
        fs::write(data.save_dir().join("map_meta.bin"), b"abcd").unwrap();
        fs::write(data.save_dir().join("new.bin"), b"n").unwrap();
        let b = snapshot(&t).unwrap();
        let c = changed_files(&a, &b);
        assert_eq!(c.len(), 2);
        assert_eq!(strategy(false), Strategy::Offline);
    }

    #[test]
    fn builtin_listing() {
        let (_d, data) = setup();
        let b = list_builtin_backups(&data);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].kind, "startup");
    }
}
