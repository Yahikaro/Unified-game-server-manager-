//! Steam Workshop access for Project Zomboid mods: item metadata and downloads.
//!
//! Two things UGSM needs from the Workshop, and how it gets them:
//! * **What is inside an item** (Mod IDs, `require=`, maps). Only the item's files say that, so the
//!   item is downloaded with SteamCMD `workshop_download_item 108600 <id>` (anonymous login) into
//!   the shared mod cache, **not** into the server. The server still downloads `WorkshopItems=`
//!   itself on start, exactly as the game intends; UGSM only edits the ini.
//! * **Whether an item changed** (`time_updated`). The public
//!   `ISteamRemoteStorage/GetPublishedFileDetails/v1` (POST, no API key) returns it. The server's
//!   own `appworkshop_108600.acf` stores `timeupdated` of the copy on disk.
//!
//! The `GetPublishedFileDetails` answer was checked against the live API (2026-12-05: numbers as
//! JSON numbers, a missing item has `result: 9`). The SteamCMD `workshop_download_item` output
//! lines are NOT verified yet (no SteamCMD where it could be tried); they follow widely used tools.
//! Parsing is tolerant, and anything unexpected becomes an error the user sees, never a guess.

use crate::Error;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Metadata of one Workshop item.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WorkshopDetails {
    pub id: u64,
    /// Steam `EResult`; 1 = OK. 9 = not found (deleted or private).
    pub result: u32,
    pub title: Option<String>,
    /// Unix seconds of the last update.
    pub time_updated: Option<u64>,
    pub file_size: Option<u64>,
    /// Game the item belongs to; must be 108600 for Project Zomboid.
    pub consumer_app_id: Option<u32>,
    pub banned: bool,
    pub tags: Vec<String>,
}

impl WorkshopDetails {
    pub fn is_usable(&self) -> bool {
        self.result == 1 && !self.banned && self.consumer_app_id.is_none_or(|a| a == crate::GAME_APP_ID)
    }
}

pub const DETAILS_URL: &str = "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";

/// Form body for [`DETAILS_URL`].
pub fn details_form(ids: &[u64]) -> Vec<(String, String)> {
    let mut f = vec![("itemcount".to_string(), ids.len().to_string())];
    for (i, id) in ids.iter().enumerate() {
        f.push((format!("publishedfileids[{i}]"), id.to_string()));
    }
    f
}

fn num(v: Option<&Value>) -> Option<u64> {
    match v? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

/// Parse the JSON answer of [`DETAILS_URL`].
pub fn parse_details(json: &str) -> crate::Result<Vec<WorkshopDetails>> {
    let v: Value = serde_json::from_str(json).map_err(|e| Error::parse("GetPublishedFileDetails", e.to_string()))?;
    let list = v
        .pointer("/response/publishedfiledetails")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::parse("GetPublishedFileDetails", "no response.publishedfiledetails"))?;
    let mut out = Vec::with_capacity(list.len());
    for d in list {
        let Some(id) = num(d.get("publishedfileid")) else {
            continue;
        };
        out.push(WorkshopDetails {
            id,
            result: num(d.get("result")).unwrap_or(0) as u32,
            title: d.get("title").and_then(Value::as_str).map(str::to_string),
            time_updated: num(d.get("time_updated")),
            file_size: num(d.get("file_size")),
            consumer_app_id: num(d.get("consumer_app_id")).map(|a| a as u32),
            banned: num(d.get("banned")).unwrap_or(0) != 0 || d.get("banned").and_then(Value::as_bool).unwrap_or(false),
            tags: d
                .get("tags")
                .and_then(Value::as_array)
                .map(|t| {
                    t.iter()
                        .filter_map(|x| x.get("tag").and_then(Value::as_str).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    Ok(out)
}

/// SteamCMD arguments to download one item into `<dir>/steamapps/workshop/content/108600/<id>`.
/// `force_install_dir` must come before `login`.
pub fn download_args(dir: &Path, item: u64) -> Vec<String> {
    vec![
        "+@ShutdownOnFailedCommand".into(),
        "1".into(),
        "+@NoPromptForPassword".into(),
        "1".into(),
        "+force_install_dir".into(),
        dir.display().to_string(),
        "+login".into(),
        "anonymous".into(),
        "+workshop_download_item".into(),
        crate::GAME_APP_ID.to_string(),
        item.to_string(),
        "+quit".into(),
    ]
}

/// Where [`download_args`] puts an item.
pub fn downloaded_item_dir(dir: &Path, item: u64) -> PathBuf {
    content_dir(dir).join(item.to_string())
}

/// `<dir>/steamapps/workshop/content/108600`.
pub fn content_dir(dir: &Path) -> PathBuf {
    dir.join("steamapps")
        .join("workshop")
        .join("content")
        .join(crate::GAME_APP_ID.to_string())
}

/// `<dir>/steamapps/workshop/appworkshop_108600.acf`.
pub fn acf_path(dir: &Path) -> PathBuf {
    dir.join("steamapps")
        .join("workshop")
        .join(format!("appworkshop_{}.acf", crate::GAME_APP_ID))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    /// `Success. Downloaded item 123 to "C:\...\123" (4567 bytes)`
    Success { item: u64, path: Option<String> },
    /// `ERROR! Download item 123 failed (Failure).` / `ERROR! Timeout downloading item 123`
    Failed { message: String },
}

pub fn parse_download_line(line: &str) -> Option<DownloadEvent> {
    let l = line.trim();
    if let Some(rest) = l.strip_prefix("Success. Downloaded item ") {
        let item = rest.split_whitespace().next()?.parse().ok()?;
        let path = rest
            .split_once('"')
            .and_then(|(_, p)| p.split_once('"'))
            .map(|(p, _)| p.to_string());
        return Some(DownloadEvent::Success { item, path });
    }
    if l.starts_with("ERROR!") || l.starts_with("Error!") || l.contains("FAILED (") {
        return Some(DownloadEvent::Failed { message: l.to_string() });
    }
    None
}

/// What the adapter needs from Steam. Injected so tests and offline use work without network.
pub trait WorkshopBackend: Send + Sync {
    /// Download `item` into `<cache_root>/steamapps/workshop/content/108600/<item>` and return that
    /// directory. Must not touch any server directory.
    fn download(&self, item: u64, cache_root: &Path) -> crate::Result<PathBuf>;
    /// Metadata of items (any order; missing items may be absent or have `result != 1`).
    fn details(&self, items: &[u64]) -> crate::Result<Vec<WorkshopDetails>>;
}

/// No Steam access: everything works from what is already on disk.
#[derive(Debug, Default)]
pub struct OfflineWorkshop;

impl WorkshopBackend for OfflineWorkshop {
    fn download(&self, item: u64, _: &Path) -> crate::Result<PathBuf> {
        Err(Error::Workshop(format!("Workshop item {item}: no Steam access configured")))
    }
    fn details(&self, _: &[u64]) -> crate::Result<Vec<WorkshopDetails>> {
        Err(Error::Workshop("Workshop details: no Steam access configured".into()))
    }
}

#[cfg(feature = "net")]
pub use system::SystemWorkshop;

#[cfg(feature = "net")]
mod system {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Details are cached briefly: the update check asks once per mod, many mods share an item.
    const DETAILS_TTL: Duration = Duration::from_secs(300);

    /// Real Steam access: SteamCMD from UGSM's runtimes folder and the public Web API.
    pub struct SystemWorkshop {
        steamcmd_dir: PathBuf,
        cache: Mutex<HashMap<u64, (Instant, WorkshopDetails)>>,
        /// One SteamCMD at a time: it locks its own folder.
        run_lock: Mutex<()>,
    }

    impl SystemWorkshop {
        /// `steamcmd_dir` is `<runtimes>/steamcmd`, the shared copy the installer sets up.
        pub fn new(steamcmd_dir: impl Into<PathBuf>) -> Self {
            Self {
                steamcmd_dir: steamcmd_dir.into(),
                cache: Mutex::new(HashMap::new()),
                run_lock: Mutex::new(()),
            }
        }

        fn exe(&self) -> PathBuf {
            self.steamcmd_dir
                .join(if cfg!(windows) { "steamcmd.exe" } else { "steamcmd.sh" })
        }
    }

    impl WorkshopBackend for SystemWorkshop {
        fn download(&self, item: u64, cache_root: &Path) -> crate::Result<PathBuf> {
            let exe = self.exe();
            if !exe.is_file() {
                return Err(Error::Workshop(format!(
                    "SteamCMD not found at {} (it is set up when a Steam server is installed)",
                    exe.display()
                )));
            }
            std::fs::create_dir_all(cache_root).map_err(|e| Error::io(cache_root, e))?;
            let _guard = self.run_lock.lock().unwrap_or_else(|p| p.into_inner());
            let mut cmd = Command::new(&exe);
            cmd.args(download_args(cache_root, item))
                .current_dir(&self.steamcmd_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            let mut child = cmd.spawn().map_err(|e| Error::io(&exe, e))?;
            let mut outcome = None;
            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    tracing_line(&line);
                    if let Some(ev) = parse_download_line(&line) {
                        outcome = Some(ev);
                    }
                }
            }
            let _ = child.wait();
            let dir = downloaded_item_dir(cache_root, item);
            match outcome {
                Some(DownloadEvent::Success { .. }) if dir.is_dir() => Ok(dir),
                Some(DownloadEvent::Failed { message }) => Err(Error::Workshop(format!("Workshop item {item}: {message}"))),
                _ => Err(Error::Workshop(format!(
                    "Workshop item {item}: SteamCMD finished without reporting a download"
                ))),
            }
        }

        fn details(&self, items: &[u64]) -> crate::Result<Vec<WorkshopDetails>> {
            let now = Instant::now();
            let mut out = Vec::new();
            let mut missing = Vec::new();
            {
                let cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
                for id in items {
                    match cache.get(id) {
                        Some((t, d)) if now.duration_since(*t) < DETAILS_TTL => out.push(d.clone()),
                        _ => missing.push(*id),
                    }
                }
            }
            if missing.is_empty() {
                return Ok(out);
            }
            let agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(20)))
                .user_agent(concat!("UnifiedGameServerManager/", env!("CARGO_PKG_VERSION")))
                .build()
                .new_agent();
            let form = details_form(&missing);
            let body = agent
                .post(DETAILS_URL)
                .send_form(form.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                .map_err(|e| Error::Workshop(format!("Steam Web API: {e}")))?
                .body_mut()
                .read_to_string()
                .map_err(|e| Error::Workshop(format!("Steam Web API: {e}")))?;
            let fresh = parse_details(&body)?;
            let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
            for d in fresh {
                cache.insert(d.id, (now, d.clone()));
                out.push(d);
            }
            Ok(out)
        }
    }

    fn tracing_line(_line: &str) {
        // The adapter crate has no logging dependency; SteamCMD output is only parsed here.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_and_args() {
        assert_eq!(
            details_form(&[1, 22]),
            vec![
                ("itemcount".into(), "2".into()),
                ("publishedfileids[0]".into(), "1".into()),
                ("publishedfileids[1]".into(), "22".into())
            ]
        );
        let a = download_args(Path::new("/cache/sw"), 2392709985);
        let fid = a.iter().position(|x| x == "+force_install_dir").unwrap();
        let login = a.iter().position(|x| x == "+login").unwrap();
        assert!(fid < login);
        let w = a.iter().position(|x| x == "+workshop_download_item").unwrap();
        assert_eq!(&a[w + 1..w + 3], &["108600".to_string(), "2392709985".to_string()]);
        assert_eq!(a.last().unwrap(), "+quit");
        assert!(downloaded_item_dir(Path::new("/c"), 5).ends_with("steamapps/workshop/content/108600/5"));
    }

    #[test]
    fn details_parsing() {
        // Shape of the documented response; numbers as numbers and as strings both occur.
        let j = r#"{"response":{"result":1,"resultcount":3,"publishedfiledetails":[
          {"publishedfileid":"2392709985","result":1,"creator":"x","creator_app_id":108600,"consumer_app_id":108600,
           "file_size":"123456","title":"Mod Manager","time_created":1612000000,"time_updated":1733000000,
           "visibility":0,"banned":0,"ban_reason":"","tags":[{"tag":"Build 42"},{"tag":"Misc"}]},
          {"publishedfileid":"1","result":9},
          {"publishedfileid":"7","result":1,"consumer_app_id":"892970","title":"Valheim thing","time_updated":"5"}]}}"#;
        let d = parse_details(j).unwrap();
        assert_eq!(d.len(), 3);
        assert_eq!(d[0].id, 2392709985);
        assert_eq!(d[0].time_updated, Some(1733000000));
        assert_eq!(d[0].file_size, Some(123456));
        assert_eq!(d[0].tags, vec!["Build 42", "Misc"]);
        assert!(d[0].is_usable());
        assert!(!d[1].is_usable(), "not found");
        assert!(!d[2].is_usable(), "other game");
        assert!(parse_details("{}").is_err());
        assert!(parse_details("nope").is_err());
    }

    #[test]
    fn download_lines() {
        assert_eq!(
            parse_download_line(
                r#"Success. Downloaded item 2392709985 to "C:\steam\steamapps\workshop\content\108600\2392709985" (123 bytes) "#
            ),
            Some(DownloadEvent::Success {
                item: 2392709985,
                path: Some(r"C:\steam\steamapps\workshop\content\108600\2392709985".into())
            })
        );
        assert!(matches!(
            parse_download_line("ERROR! Download item 1 failed (Failure)."),
            Some(DownloadEvent::Failed { .. })
        ));
        assert_eq!(parse_download_line("Logging in user 'anonymous' to Steam Public...OK"), None);
    }
}
