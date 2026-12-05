//! Shared Java runtimes (Eclipse Temurin JRE via the Adoptium API), one per
//! major version, so users never install Java themselves and servers that
//! need different versions do not conflict.

use super::InstallError;
use super::archive;
use super::cache::{Checksum, DownloadCache};
use crate::net::{Fetcher, Progress, get_json};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
struct Asset {
    binary: Binary,
    release_name: String,
}

#[derive(Debug, Deserialize)]
struct Binary {
    package: Package,
}

#[derive(Debug, Deserialize)]
struct Package {
    link: String,
    checksum: String,
    name: String,
}

pub fn adoptium_assets_url(major: u32) -> String {
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    format!("https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture=x64&image_type=jre&os={os}&vendor=eclipse")
}

const JAVA_EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };

pub struct JavaRuntimes {
    dir: PathBuf,
}

impl JavaRuntimes {
    /// `dir` is `<runtimes>/java`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Path to `java(.exe)` for an installed major version.
    pub fn find(&self, major: u32) -> Option<PathBuf> {
        find_java(&self.dir.join(major.to_string()))
    }

    /// Newest installed major version, if any.
    pub fn newest(&self) -> Option<u32> {
        std::fs::read_dir(&self.dir)
            .ok()?
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter(|m| self.find(*m).is_some())
            .max()
    }

    pub async fn ensure(
        &self,
        major: u32,
        fetcher: &dyn Fetcher,
        cache: &DownloadCache,
        progress: Progress<'_>,
    ) -> Result<PathBuf, InstallError> {
        if let Some(p) = self.find(major) {
            return Ok(p);
        }
        let assets: Vec<Asset> = get_json(fetcher, &adoptium_assets_url(major)).await?;
        let asset = assets
            .into_iter()
            .next()
            .ok_or_else(|| InstallError::NotAvailable(format!("Java {major}")))?;
        let archive_path = cache
            .fetch(
                fetcher,
                &asset.binary.package.link,
                Some(&Checksum::Sha256(asset.binary.package.checksum)),
                &asset.binary.package.name,
                progress,
            )
            .await?;
        // Extract next to the target, then rename, so a half-extracted runtime is never used.
        let target = self.dir.join(major.to_string());
        let staging = self.dir.join(format!("{major}.staging"));
        let _ = std::fs::remove_dir_all(&staging);
        // The cached name keeps the original extension for format detection.
        archive::extract(&archive_path, &staging)?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target).map_err(|e| InstallError::io(&target, e))?;
        tracing::info!(topic = "install", msg_key = "install.java_installed", major, release = %asset.release_name, "Java runtime installed");
        find_java(&target).ok_or_else(|| InstallError::NotAvailable(format!("java executable in {}", target.display())))
    }
}

/// Look for `bin/java` up to two levels deep (archives contain a top folder).
fn find_java(root: &Path) -> Option<PathBuf> {
    let direct = root.join("bin").join(JAVA_EXE);
    if direct.is_file() {
        return Some(direct);
    }
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let p = entry.path().join("bin").join(JAVA_EXE);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fake::FakeFetcher;
    use sha2::Digest;
    use std::io::Write;

    #[tokio::test]
    async fn downloads_verifies_and_extracts_once() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("jre.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            w.start_file(
                format!("jdk-21.0.5+11-jre/bin/{JAVA_EXE}"),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            w.write_all(b"bin").unwrap();
            w.finish().unwrap();
        }
        let bytes = std::fs::read(&zip_path).unwrap();
        let sum = hex::encode(sha2::Sha256::digest(&bytes));
        let api = format!(
            r#"[{{"binary":{{"package":{{"link":"https://dl/jre.zip","checksum":"{sum}","name":"OpenJDK21U-jre_x64.zip"}}}},"release_name":"jdk-21.0.5+11"}}]"#
        );
        let f = FakeFetcher::default()
            .with(&adoptium_assets_url(21), api)
            .with("https://dl/jre.zip", bytes);
        let rt = JavaRuntimes::new(dir.path().join("java"));
        let cache = DownloadCache::new(dir.path().join("cache"));
        let java = rt.ensure(21, &f, &cache, &|_, _| {}).await.unwrap();
        assert!(java.ends_with(format!("jdk-21.0.5+11-jre/bin/{JAVA_EXE}")));
        let hits = f.hits.lock().unwrap().len();
        rt.ensure(21, &f, &cache, &|_, _| {}).await.unwrap();
        assert_eq!(f.hits.lock().unwrap().len(), hits, "already installed: no network");
    }
}
