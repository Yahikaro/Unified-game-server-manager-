//! Installed-module layout:
//!
//! ```text
//! <modules_dir>/monitor/
//!   current.txt          active version, e.g. "0.1.0"
//!   <version>/ugsm-monitor.exe
//!   data/                history, module config, module log
//!   .download/           temporary downloads
//! ```

use crate::{EXE_NAME, Version};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const CURRENT: &str = "current.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub version: Version,
    pub dir: PathBuf,
    pub exe: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// `modules_dir` is `AppPaths::modules_dir`; the module lives in `monitor/` under it.
    pub fn new(modules_dir: &Path) -> Self {
        Self {
            root: modules_dir.join("monitor"),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn download_dir(&self) -> PathBuf {
        self.root.join(".download")
    }

    pub fn version_dir(&self, v: Version) -> PathBuf {
        self.root.join(v.to_string())
    }

    pub fn exe_path(&self, v: Version) -> PathBuf {
        self.version_dir(v).join(EXE_NAME)
    }

    /// The active installation, if `current.txt` names a version whose exe exists.
    pub fn current(&self) -> io::Result<Option<Installed>> {
        let text = match fs::read_to_string(self.root.join(CURRENT)) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let Ok(version) = text.trim().parse::<Version>() else {
            return Ok(None);
        };
        let exe = self.exe_path(version);
        if !exe.is_file() {
            return Ok(None);
        }
        Ok(Some(Installed {
            version,
            dir: self.version_dir(version),
            exe,
        }))
    }

    /// Version directories present on disk, oldest first.
    pub fn versions(&self) -> io::Result<Vec<Version>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            if let Some(v) = entry.file_name().to_str().and_then(|n| n.parse::<Version>().ok()) {
                out.push(v);
            }
        }
        out.sort();
        Ok(out)
    }

    /// Atomically points `current.txt` at `v` (write a temp file, then rename).
    pub fn set_current(&self, v: Version) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        let tmp = self.root.join("current.txt.tmp");
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(v.to_string().as_bytes())?;
            f.sync_all()?;
        }
        fs::rename(&tmp, self.root.join(CURRENT))
    }

    /// Deletes every version directory except `keep`, plus leftover `*.tmp`
    /// directories. Keeps going on errors (a running exe is locked on Windows)
    /// and returns the first one.
    pub fn remove_other_versions(&self, keep: Version) -> io::Result<()> {
        let mut first_err = None;
        for v in self.versions()? {
            if v != keep
                && let Err(e) = fs::remove_dir_all(self.version_dir(v))
            {
                first_err.get_or_insert(e);
            }
        }
        for entry in fs::read_dir(&self.root)?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".tmp")
                && entry.file_type().is_ok_and(|t| t.is_dir())
                && let Err(e) = fs::remove_dir_all(entry.path())
            {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }

    /// Removes the module. `current.txt` goes first so a partly removed
    /// module reads as "not installed". The module must not be running;
    /// locked files are retried for a few seconds.
    pub fn uninstall(&self, keep_data: bool) -> io::Result<()> {
        if !self.root.exists() {
            return Ok(());
        }
        remove_file_if_exists(&self.root.join(CURRENT))?;
        let mut last_err = None;
        for attempt in 0..20 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(200));
            }
            last_err = None;
            for entry in fs::read_dir(&self.root)? {
                let entry = entry?;
                if keep_data && entry.file_name() == "data" {
                    continue;
                }
                let r = if entry.file_type()?.is_dir() {
                    fs::remove_dir_all(entry.path())
                } else {
                    fs::remove_file(entry.path())
                };
                if let Err(e) = r
                    && e.kind() != io::ErrorKind::NotFound
                {
                    last_err = Some(e);
                }
            }
            if last_err.is_none() {
                break;
            }
        }
        if let Some(e) = last_err {
            return Err(e);
        }
        if !keep_data {
            // Empty now; a failure here (e.g. Explorer has it open) is harmless.
            let _ = fs::remove_dir(&self.root);
        }
        Ok(())
    }
}

fn remove_file_if_exists(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_exe(s: &Store, v: Version) {
        fs::create_dir_all(s.version_dir(v)).unwrap();
        fs::write(s.exe_path(v), b"exe").unwrap();
    }

    #[test]
    fn layout_and_current() {
        let tmp = tempfile::tempdir().unwrap();
        let s = Store::new(tmp.path());
        assert_eq!(s.root(), tmp.path().join("monitor"));
        assert_eq!(s.current().unwrap(), None);
        assert!(s.versions().unwrap().is_empty());

        let v1 = Version::new(0, 1, 0);
        let v2 = Version::new(0, 10, 0);
        put_exe(&s, v1);
        put_exe(&s, v2);
        fs::create_dir_all(s.root().join("junk")).unwrap();
        fs::create_dir_all(s.root().join("0.11.0.tmp")).unwrap();
        assert_eq!(s.versions().unwrap(), vec![v1, v2]);

        s.set_current(v1).unwrap();
        assert_eq!(s.current().unwrap().unwrap().version, v1);
        s.set_current(v2).unwrap();
        let cur = s.current().unwrap().unwrap();
        assert_eq!(cur.exe, s.exe_path(v2));
        assert!(!s.root().join("current.txt.tmp").exists());

        s.remove_other_versions(v2).unwrap();
        assert_eq!(s.versions().unwrap(), vec![v2]);
        assert!(!s.root().join("0.11.0.tmp").exists());
        assert!(s.root().join("junk").exists());
    }

    #[test]
    fn current_requires_valid_version_and_exe() {
        let tmp = tempfile::tempdir().unwrap();
        let s = Store::new(tmp.path());
        fs::create_dir_all(s.root()).unwrap();
        fs::write(s.root().join("current.txt"), "garbage").unwrap();
        assert_eq!(s.current().unwrap(), None);
        fs::write(s.root().join("current.txt"), "1.2.3\r\n").unwrap();
        assert_eq!(s.current().unwrap(), None, "exe missing");
        put_exe(&s, Version::new(1, 2, 3));
        assert_eq!(s.current().unwrap().unwrap().version, Version::new(1, 2, 3));
    }

    #[test]
    fn uninstall_keeps_or_removes_data() {
        let tmp = tempfile::tempdir().unwrap();
        let s = Store::new(tmp.path());
        let v = Version::new(0, 1, 0);
        put_exe(&s, v);
        s.set_current(v).unwrap();
        fs::create_dir_all(s.data_dir()).unwrap();
        fs::write(s.data_dir().join("history.bin"), b"h").unwrap();

        s.uninstall(true).unwrap();
        assert_eq!(s.current().unwrap(), None);
        assert!(!s.version_dir(v).exists());
        assert!(s.data_dir().join("history.bin").exists());

        put_exe(&s, v);
        s.set_current(v).unwrap();
        s.uninstall(false).unwrap();
        assert!(!s.root().exists());
        s.uninstall(false).unwrap();
    }
}
