//! Finding the newest module release on GitHub.

use crate::http::Fetcher;
use crate::{Error, Result, Version};
use serde::Deserialize;

pub const REPO: &str = "Yahikaro/Unified-game-server-manager-";
pub const TAG_PREFIX: &str = "monitor-v";

pub fn releases_url() -> String {
    format!("https://api.github.com/repos/{REPO}/releases?per_page=30")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    /// RFC 3339, as GitHub reports it.
    pub published_at: String,
    pub html_url: String,
    pub zip: Asset,
    pub sha256: Asset,
    pub minisig: Asset,
}

/// Asset names of a version: (zip, checksum, signature).
pub fn asset_names(v: Version) -> (String, String, String) {
    let zip = format!("ugsm-monitor-{v}-x64.zip");
    (zip.clone(), format!("{zip}.sha256"), format!("{zip}.minisig"))
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Picks the highest published `monitor-v<semver>` release that has all
/// three assets from the GitHub `releases` JSON.
pub fn pick_latest(json: &str) -> Result<Option<Release>> {
    let list: Vec<GhRelease> =
        serde_json::from_str(json).map_err(|e| Error::Network(format!("unexpected GitHub response: {e}")))?;
    let mut best: Option<Release> = None;
    for r in list {
        if r.draft || r.prerelease {
            continue;
        }
        let Some(version) = r.tag_name.strip_prefix(TAG_PREFIX).and_then(|v| v.parse::<Version>().ok()) else {
            continue;
        };
        if best.as_ref().is_some_and(|b| b.version >= version) {
            continue;
        }
        let (zip, sha, sig) = asset_names(version);
        let find = |name: &str| {
            r.assets.iter().find(|a| a.name == name).map(|a| Asset {
                name: a.name.clone(),
                url: a.browser_download_url.clone(),
                size: a.size,
            })
        };
        let (Some(zip), Some(sha256), Some(minisig)) = (find(&zip), find(&sha), find(&sig)) else {
            continue;
        };
        best = Some(Release {
            version,
            tag: r.tag_name.clone(),
            published_at: r.published_at.clone().unwrap_or_default(),
            html_url: r.html_url.clone(),
            zip,
            sha256,
            minisig,
        });
    }
    Ok(best)
}

/// Asks GitHub for the newest release. `Ok(None)` if there is none.
pub fn latest_release(fetcher: &dyn Fetcher) -> Result<Option<Release>> {
    pick_latest(&fetcher.get_text(&releases_url())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rel(tag: &str, draft: bool, pre: bool, assets: &[&str]) -> serde_json::Value {
        json!({
            "tag_name": tag, "draft": draft, "prerelease": pre,
            "published_at": "2026-12-01T10:00:00Z",
            "html_url": format!("https://github.com/{REPO}/releases/tag/{tag}"),
            "assets": assets.iter().map(|a| json!({
                "name": a, "size": 1234, "browser_download_url": format!("https://example.invalid/{a}"),
                "content_type": "application/zip"
            })).collect::<Vec<_>>(),
            "body": "ignored"
        })
    }

    fn full(v: &str) -> Vec<String> {
        let z = format!("ugsm-monitor-{v}-x64.zip");
        vec![z.clone(), format!("{z}.sha256"), format!("{z}.minisig")]
    }

    fn refs(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }

    #[test]
    fn picks_highest_complete_published_monitor_release() {
        let list = json!([
            rel("v0.3.0", false, false, &refs(&full("0.3.0"))),               // app release
            rel("monitor-v0.9.0", true, false, &refs(&full("0.9.0"))),        // draft
            rel("monitor-v0.8.0", false, true, &refs(&full("0.8.0"))),        // prerelease
            rel("monitor-v0.7.0", false, false, &refs(&full("0.7.0")[..2])),  // no signature
            rel("monitor-v0.10.0-rc1", false, false, &refs(&full("0.10.0"))), // not semver
            rel("monitor-v0.2.0", false, false, &refs(&full("0.2.0"))),
            rel("monitor-v0.6.1", false, false, &refs(&full("0.6.1"))),
            rel("monitor-v0.6.0", false, false, &refs(&full("0.6.0"))),
        ]);
        let r = pick_latest(&list.to_string()).unwrap().unwrap();
        assert_eq!(r.version, Version::new(0, 6, 1));
        assert_eq!(r.tag, "monitor-v0.6.1");
        assert_eq!(r.zip.name, "ugsm-monitor-0.6.1-x64.zip");
        assert_eq!(r.zip.size, 1234);
        assert_eq!(r.minisig.url, "https://example.invalid/ugsm-monitor-0.6.1-x64.zip.minisig");
        assert_eq!(r.published_at, "2026-12-01T10:00:00Z");
    }

    #[test]
    fn none_when_no_monitor_release() {
        assert_eq!(pick_latest("[]").unwrap(), None);
        let list = json!([rel("v0.1.0", false, false, &[])]);
        assert_eq!(pick_latest(&list.to_string()).unwrap(), None);
    }

    /// Hits the real GitHub API: `cargo test -p ugsm-monitor-client -- --ignored live`.
    #[test]
    #[ignore = "network"]
    fn live_lookup() {
        let f = crate::http::HttpFetcher::new(concat!("ugsm/", env!("CARGO_PKG_VERSION")));
        println!("latest monitor release: {:?}", latest_release(&f));
    }

    #[test]
    fn garbage_is_a_network_error() {
        let e = pick_latest(r#"{"message":"API rate limit exceeded"}"#).unwrap_err();
        assert_eq!(e.code(), "network");
    }
}
