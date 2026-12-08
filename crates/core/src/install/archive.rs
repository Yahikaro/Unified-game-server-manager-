//! Safe archive extraction (zip and tar.gz). Entries that would escape the
//! destination (`..`, absolute paths) are rejected.

use std::path::{Component, Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    #[error("archive entry escapes the destination: {0}")]
    UnsafePath(String),
    #[error("archive error: {0}")]
    Format(String),
    #[error("file error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn safe_join(dest: &Path, entry: &Path) -> Result<PathBuf, ArchiveError> {
    let mut out = dest.to_path_buf();
    for c in entry.components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return Err(ArchiveError::UnsafePath(entry.display().to_string())),
        }
    }
    Ok(out)
}

pub fn extract(archive: &Path, dest: &Path) -> Result<(), ArchiveError> {
    let name = archive.to_string_lossy().to_ascii_lowercase();
    let io = |p: &Path| {
        let p = p.to_path_buf();
        move |source| ArchiveError::Io { path: p, source }
    };
    std::fs::create_dir_all(dest).map_err(io(dest))?;
    let file = std::fs::File::open(archive).map_err(io(archive))?;
    if name.ends_with(".zip") || name.ends_with(".zip.part") {
        let mut zip = zip::ZipArchive::new(file).map_err(|e| ArchiveError::Format(e.to_string()))?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| ArchiveError::Format(e.to_string()))?;
            let rel = PathBuf::from(entry.name().map_err(|e| ArchiveError::Format(e.to_string()))?.into_owned());
            let out = safe_join(dest, &rel)?;
            if entry.is_dir() {
                std::fs::create_dir_all(&out).map_err(io(&out))?;
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            let mut f = std::fs::File::create(&out).map_err(io(&out))?;
            std::io::copy(&mut entry, &mut f).map_err(io(&out))?;
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
            }
        }
        Ok(())
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in tar.entries().map_err(|e| ArchiveError::Format(e.to_string()))? {
            let mut entry = entry.map_err(|e| ArchiveError::Format(e.to_string()))?;
            let rel = entry.path().map_err(|e| ArchiveError::Format(e.to_string()))?.into_owned();
            let out = safe_join(dest, &rel)?;
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            entry.unpack(&out).map_err(io(&out))?;
        }
        Ok(())
    } else {
        Err(ArchiveError::Format(format!(
            "unsupported archive type: {}",
            archive.display()
        )))
    }
}

/// Unpack only the entries of a zip under `subdir/`, without that prefix.
/// Returns the number of files written. Unsafe paths are rejected.
pub fn extract_zip_subdir(archive: &Path, subdir: &str, dest: &Path) -> Result<usize, ArchiveError> {
    let io = |p: &Path| {
        let p = p.to_path_buf();
        move |source| ArchiveError::Io { path: p, source }
    };
    let prefix = format!("{}/", subdir.trim_matches('/'));
    std::fs::create_dir_all(dest).map_err(io(dest))?;
    let file = std::fs::File::open(archive).map_err(io(archive))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| ArchiveError::Format(e.to_string()))?;
    let mut written = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| ArchiveError::Format(e.to_string()))?;
        let name = entry
            .name()
            .map_err(|e| ArchiveError::Format(e.to_string()))?
            .replace('\\', "/");
        let Some(rel) = name.strip_prefix(&prefix) else { continue };
        if rel.is_empty() {
            continue;
        }
        let out = safe_join(dest, Path::new(rel))?;
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(io(&out))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let mut f = std::fs::File::create(&out).map_err(io(&out))?;
        std::io::copy(&mut entry, &mut f).map_err(io(&out))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode));
        }
        written += 1;
    }
    if written == 0 {
        return Err(ArchiveError::Format(format!(
            "no files under {prefix} in {}",
            archive.display()
        )));
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, body) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn extracts_nested_files() {
        let dir = tempfile::tempdir().unwrap();
        let z = dir.path().join("a.zip");
        make_zip(&z, &[("jdk/bin/java.exe", b"x"), ("jdk/release", b"JAVA_VERSION=21")]);
        extract(&z, &dir.path().join("out")).unwrap();
        assert_eq!(std::fs::read(dir.path().join("out/jdk/release")).unwrap(), b"JAVA_VERSION=21");
    }

    #[test]
    fn extracts_only_a_subfolder_without_its_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let z = dir.path().join("pack.zip");
        make_zip(
            &z,
            &[
                ("manifest.json", b"{}"),
                ("Pack/winhttp.dll", b"w"),
                ("Pack/BepInEx/core/BepInEx.dll", b"b"),
            ],
        );
        let out = dir.path().join("server");
        assert_eq!(extract_zip_subdir(&z, "Pack", &out).unwrap(), 2);
        assert_eq!(std::fs::read(out.join("BepInEx/core/BepInEx.dll")).unwrap(), b"b");
        assert!(!out.join("manifest.json").exists());
        assert!(extract_zip_subdir(&z, "Missing", &out).is_err());
    }

    #[test]
    fn rejects_path_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let z = dir.path().join("evil.zip");
        make_zip(&z, &[("../evil.txt", b"x")]);
        assert!(matches!(
            extract(&z, &dir.path().join("out")),
            Err(ArchiveError::UnsafePath(_))
        ));
        assert!(!dir.path().join("evil.txt").exists());
    }
}
