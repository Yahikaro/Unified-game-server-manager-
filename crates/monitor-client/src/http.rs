//! HTTP access, behind a trait so install logic can be tested offline.

use crate::{Error, Result};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Largest text response we accept (release list, checksum, signature).
const MAX_TEXT: u64 = 8 * 1024 * 1024;

pub trait Fetcher: Send + Sync {
    /// GET a small text resource.
    fn get_text(&self, url: &str) -> Result<String>;

    /// GET `url` into `out`. `progress(done, total)` is called as data
    /// arrives; `cancel` aborts with [`Error::Cancelled`]. Returns the size.
    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<u64>;
}

/// Copies `src` to `out` with progress reports and cancellation.
pub fn copy_with_progress(
    src: &mut dyn Read,
    out: &mut dyn Write,
    total: Option<u64>,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<u64> {
    const REPORT_EVERY: u64 = 256 * 1024;
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0u64;
    let mut reported = 0u64;
    progress(0, total);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let n = match src.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(Error::Network(e.to_string())),
        };
        out.write_all(&buf[..n])?;
        done += n as u64;
        if done - reported >= REPORT_EVERY {
            reported = done;
            progress(done, total);
        }
    }
    if let Some(t) = total
        && t != done
    {
        return Err(Error::Network(format!("download truncated: {done} of {t} bytes")));
    }
    progress(done, total);
    Ok(done)
}

/// Real HTTPS client. Honours `HTTPS_PROXY`/`NO_PROXY`; trusts the OS
/// certificate store (works behind TLS-inspecting corporate proxies).
pub struct HttpFetcher {
    agent: ureq::Agent,
}

impl HttpFetcher {
    /// `user_agent` is e.g. `ugsm/0.1.0`.
    pub fn new(user_agent: &str) -> Self {
        let provider = if cfg!(windows) {
            ureq::tls::TlsProvider::NativeTls
        } else {
            ureq::tls::TlsProvider::Rustls
        };
        let tls = ureq::tls::TlsConfig::builder()
            .provider(provider)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .user_agent(user_agent)
            .tls_config(tls)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_recv_body(Some(Duration::from_secs(600)))
            .build()
            .new_agent();
        Self { agent }
    }

    fn get(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>> {
        self.agent
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(net)
    }
}

fn net(e: ureq::Error) -> Error {
    Error::Network(match e {
        ureq::Error::StatusCode(code) => format!("HTTP {code}"),
        other => other.to_string(),
    })
}

impl Fetcher for HttpFetcher {
    fn get_text(&self, url: &str) -> Result<String> {
        self.get(url)?
            .into_body()
            .with_config()
            .limit(MAX_TEXT)
            .read_to_string()
            .map_err(net)
    }

    fn download(
        &self,
        url: &str,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64, Option<u64>),
        cancel: &AtomicBool,
    ) -> Result<u64> {
        let resp = self
            .agent
            .get(url)
            .header("Accept", "application/octet-stream")
            .call()
            .map_err(net)?;
        let mut body = resp.into_body();
        let total = body.content_length();
        let mut reader = body.with_config().limit(u64::MAX).reader();
        copy_with_progress(&mut reader, out, total, progress, cancel)
    }
}
