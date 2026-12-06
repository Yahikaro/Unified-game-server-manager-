//! HTTP access behind a small trait, so installers can be tested with
//! recorded responses instead of the network.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Progress callback: (bytes done, total if known).
pub type Progress<'a> = &'a (dyn Fn(u64, Option<u64>) + Send + Sync);

#[derive(Debug, thiserror::Error)]
pub enum NetError {
    #[error("request to {url} failed: {message}")]
    Request { url: String, message: String },
    #[error("{url} answered HTTP {status}")]
    Status { url: String, status: u16 },
    #[error("unexpected response from {url}: {message}")]
    Decode { url: String, message: String },
    #[error("file error at {path}: {message}")]
    Io { path: String, message: String },
}

pub trait Fetcher: Send + Sync {
    fn get_bytes<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Vec<u8>, NetError>>;
    /// Stream `url` into `dest`, returning the number of bytes written.
    fn download<'a>(&'a self, url: &'a str, dest: &'a Path, progress: Progress<'a>) -> BoxFuture<'a, Result<u64, NetError>>;
}

pub async fn get_json<T: serde::de::DeserializeOwned>(f: &dyn Fetcher, url: &str) -> Result<T, NetError> {
    let bytes = f.get_bytes(url).await?;
    serde_json::from_slice(&bytes).map_err(|e| NetError::Decode {
        url: url.into(),
        message: e.to_string(),
    })
}

/// Identifies UGSM to API providers, as Modrinth and PaperMC require.
pub fn user_agent() -> String {
    format!(
        "Yahikaro/ugsm/{} (+https://github.com/Yahikaro/Unified-game-server-manager-)",
        env!("CARGO_PKG_VERSION")
    )
}

pub struct HttpFetcher {
    client: reqwest::Client,
}

impl HttpFetcher {
    pub fn new() -> Result<Self, NetError> {
        let client = reqwest::Client::builder()
            .user_agent(user_agent())
            .connect_timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|e| NetError::Request {
                url: String::new(),
                message: e.to_string(),
            })?;
        Ok(Self { client })
    }

    async fn send(&self, url: &str) -> Result<reqwest::Response, NetError> {
        let resp = self.client.get(url).send().await.map_err(|e| NetError::Request {
            url: url.into(),
            message: e.to_string(),
        })?;
        if !resp.status().is_success() {
            return Err(NetError::Status {
                url: url.into(),
                status: resp.status().as_u16(),
            });
        }
        Ok(resp)
    }
}

impl Fetcher for HttpFetcher {
    fn get_bytes<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Vec<u8>, NetError>> {
        Box::pin(async move {
            let resp = self.send(url).await?;
            let b = resp.bytes().await.map_err(|e| NetError::Request {
                url: url.into(),
                message: e.to_string(),
            })?;
            Ok(b.to_vec())
        })
    }

    fn download<'a>(&'a self, url: &'a str, dest: &'a Path, progress: Progress<'a>) -> BoxFuture<'a, Result<u64, NetError>> {
        Box::pin(async move {
            use futures_util::StreamExt;
            use tokio::io::AsyncWriteExt;
            let resp = self.send(url).await?;
            let total = resp.content_length();
            let io_err = |e: std::io::Error| NetError::Io {
                path: dest.display().to_string(),
                message: e.to_string(),
            };
            let mut file = tokio::fs::File::create(dest).await.map_err(io_err)?;
            let mut stream = resp.bytes_stream();
            let mut done = 0u64;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|e| NetError::Request {
                    url: url.into(),
                    message: e.to_string(),
                })?;
                file.write_all(&chunk).await.map_err(io_err)?;
                done += chunk.len() as u64;
                progress(done, total);
            }
            file.flush().await.map_err(io_err)?;
            file.sync_all().await.map_err(io_err)?;
            Ok(done)
        })
    }
}

/// In-memory fetcher for tests: URL → body.
#[cfg(test)]
pub mod fake {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct FakeFetcher {
        pub routes: HashMap<String, Vec<u8>>,
        pub hits: Mutex<Vec<String>>,
    }

    impl FakeFetcher {
        pub fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
            self.routes.insert(url.into(), body.into());
            self
        }
        fn lookup(&self, url: &str) -> Result<Vec<u8>, NetError> {
            self.hits.lock().unwrap().push(url.into());
            self.routes.get(url).cloned().ok_or(NetError::Status {
                url: url.into(),
                status: 404,
            })
        }
    }

    impl Fetcher for FakeFetcher {
        fn get_bytes<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Vec<u8>, NetError>> {
            Box::pin(async move { self.lookup(url) })
        }
        fn download<'a>(&'a self, url: &'a str, dest: &'a Path, progress: Progress<'a>) -> BoxFuture<'a, Result<u64, NetError>> {
            Box::pin(async move {
                let b = self.lookup(url)?;
                std::fs::write(dest, &b).map_err(|e| NetError::Io {
                    path: dest.display().to_string(),
                    message: e.to_string(),
                })?;
                progress(b.len() as u64, Some(b.len() as u64));
                Ok(b.len() as u64)
            })
        }
    }
}
