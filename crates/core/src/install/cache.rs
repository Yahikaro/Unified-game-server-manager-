//! Download cache with integrity checks. Files are stored once per machine
//! and reused by every server (ТЗ: avoid duplicating server files).

use crate::net::{Fetcher, NetError, Progress};
use sha1::Digest as _;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "algo", content = "hex", rename_all = "lowercase")]
pub enum Checksum {
    Sha1(String),
    Sha256(String),
}

impl Checksum {
    fn algo(&self) -> &'static str {
        match self {
            Checksum::Sha1(_) => "sha1",
            Checksum::Sha256(_) => "sha256",
        }
    }
    fn hex(&self) -> String {
        match self {
            Checksum::Sha1(h) | Checksum::Sha256(h) => h.to_ascii_lowercase(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error(transparent)]
    Net(#[from] NetError),
    #[error("checksum mismatch for {url}: expected {expected}, got {actual}")]
    Mismatch { url: String, expected: String, actual: String },
    #[error("file error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> CacheError + '_ {
    move |source| CacheError::Io {
        path: path.into(),
        source,
    }
}

pub fn file_digest(path: &Path, algo: &str) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut buf = vec![0u8; 1 << 16];
    macro_rules! hash_with {
        ($h:expr) => {{
            let mut h = $h;
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            hex::encode(h.finalize())
        }};
    }
    Ok(match algo {
        "sha1" => hash_with!(sha1::Sha1::new()),
        _ => hash_with!(sha2::Sha256::new()),
    })
}

/// Make a URL safe to use as a file name component.
fn url_key(url: &str) -> String {
    hex::encode(sha2::Sha256::digest(url.as_bytes()))[..32].to_string()
}

pub struct DownloadCache {
    dir: PathBuf,
}

impl DownloadCache {
    /// The machine-wide cache under the temp/cache directory from settings.
    pub fn for_paths(paths: &crate::paths::AppPaths) -> Self {
        Self::new(paths.temp_dir.join("downloads"))
    }

    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Return a local path for `url`, downloading it if needed. With a checksum
    /// the file is verified (also when reused from cache); without one it is
    /// cached by URL and logged as unverified.
    pub async fn fetch(
        &self,
        fetcher: &dyn Fetcher,
        url: &str,
        checksum: Option<&Checksum>,
        file_name: &str,
        progress: Progress<'_>,
    ) -> Result<PathBuf, CacheError> {
        let (sub, key) = match checksum {
            Some(c) => (c.algo(), c.hex()),
            None => ("url", url_key(url)),
        };
        let dir = self.dir.join(sub);
        std::fs::create_dir_all(&dir).map_err(io(&dir))?;
        let safe_name: String = file_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || ".-_+".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let target = dir.join(format!("{key}-{safe_name}"));

        if target.exists() {
            match checksum {
                Some(c) if file_digest(&target, c.algo()).map_err(io(&target))? == c.hex() => return Ok(target),
                Some(_) => {
                    // Corrupted cache entry: drop it and download again.
                    std::fs::remove_file(&target).map_err(io(&target))?;
                }
                None => return Ok(target),
            }
        }

        let part = target.with_extension("part");
        fetcher.download(url, &part, progress).await?;
        if let Some(c) = checksum {
            let actual = file_digest(&part, c.algo()).map_err(io(&part))?;
            if actual != c.hex() {
                let _ = std::fs::remove_file(&part);
                return Err(CacheError::Mismatch {
                    url: url.into(),
                    expected: c.hex(),
                    actual,
                });
            }
        } else {
            tracing::info!(
                topic = "install",
                msg_key = "install.unverified_download",
                url,
                "downloaded without a published checksum"
            );
        }
        std::fs::rename(&part, &target).map_err(io(&target))?;
        Ok(target)
    }

    /// Remove everything. Called from the maintenance settings.
    pub fn clear(&self) -> std::io::Result<u64> {
        let mut freed = 0;
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for sub in rd.flatten() {
                for f in std::fs::read_dir(sub.path())?.flatten() {
                    freed += f.metadata().map(|m| m.len()).unwrap_or(0);
                    let _ = std::fs::remove_file(f.path());
                }
            }
        }
        Ok(freed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::fake::FakeFetcher;

    fn sha1_hex(b: &[u8]) -> String {
        hex::encode(sha1::Sha1::digest(b))
    }

    #[tokio::test]
    async fn verifies_and_reuses() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DownloadCache::new(dir.path());
        let f = FakeFetcher::default().with("https://x/server.jar", b"jar-bytes".to_vec());
        let sum = Checksum::Sha1(sha1_hex(b"jar-bytes"));
        let p1 = cache
            .fetch(&f, "https://x/server.jar", Some(&sum), "server.jar", &|_, _| {})
            .await
            .unwrap();
        let p2 = cache
            .fetch(&f, "https://x/server.jar", Some(&sum), "server.jar", &|_, _| {})
            .await
            .unwrap();
        assert_eq!(p1, p2);
        assert_eq!(f.hits.lock().unwrap().len(), 1, "second call served from cache");
        assert_eq!(std::fs::read(p1).unwrap(), b"jar-bytes");
    }

    #[tokio::test]
    async fn mismatch_is_rejected_and_not_cached() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DownloadCache::new(dir.path());
        let f = FakeFetcher::default().with("https://x/a", b"tampered".to_vec());
        let sum = Checksum::Sha256("00".repeat(32));
        let err = cache.fetch(&f, "https://x/a", Some(&sum), "a", &|_, _| {}).await.unwrap_err();
        assert!(matches!(err, CacheError::Mismatch { .. }));
        assert_eq!(std::fs::read_dir(dir.path().join("sha256")).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn corrupted_cache_entry_is_redownloaded() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DownloadCache::new(dir.path());
        let f = FakeFetcher::default().with("https://x/a", b"good".to_vec());
        let sum = Checksum::Sha1(sha1_hex(b"good"));
        let p = cache.fetch(&f, "https://x/a", Some(&sum), "a", &|_, _| {}).await.unwrap();
        std::fs::write(&p, b"bad").unwrap();
        let p = cache.fetch(&f, "https://x/a", Some(&sum), "a", &|_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(p).unwrap(), b"good");
    }
}
