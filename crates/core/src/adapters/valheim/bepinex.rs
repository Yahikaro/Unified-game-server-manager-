//! BepInEx, the mod loader every Valheim mod needs (Thunderstore package
//! `denikson-BepInExPack_Valheim`).
//!
//! The pack is extracted into the server folder. It loads through Unity
//! Doorstop: on Windows `winhttp.dll` + `doorstop_config.ini` next to
//! `valheim_server.exe` are picked up by the game itself; on Linux Doorstop is
//! a preload library that only loads when the environment names it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Folder inside the Thunderstore archive that holds the files for the game folder.
pub const PACK_SUBDIR: &str = "BepInExPack_Valheim";
pub const CORE_DLL: &str = "BepInEx/core/BepInEx.dll";
pub const PRELOADER: &str = "BepInEx/core/BepInEx.Preloader.dll";
pub const LOG_FILE: &str = "BepInEx/LogOutput.log";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoaderState {
    /// No BepInEx files.
    Absent,
    /// Everything needed for this OS is present.
    Ready,
    /// Some files exist but the loader cannot start (lists what is missing).
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoaderStatus {
    pub state: LoaderState,
    pub missing: Vec<String>,
}

fn required(windows: bool) -> &'static [&'static str] {
    if windows {
        &[CORE_DLL, PRELOADER, "winhttp.dll", "doorstop_config.ini"]
    } else {
        &[CORE_DLL, PRELOADER, "doorstop_libs/libdoorstop_x64.so"]
    }
}

/// Inspect the server folder. Read-only.
pub fn status(server_dir: &Path, windows: bool) -> LoaderStatus {
    let req = required(windows);
    let missing: Vec<String> = req
        .iter()
        .filter(|p| !server_dir.join(p).is_file())
        .map(|p| p.to_string())
        .collect();
    let any = server_dir.join("BepInEx").is_dir() || server_dir.join("winhttp.dll").is_file();
    let state = if missing.is_empty() {
        LoaderState::Ready
    } else if any {
        LoaderState::Broken
    } else {
        LoaderState::Absent
    };
    LoaderStatus { state, missing }
}

/// Environment for launching with BepInEx on Linux. Empty on Windows, where
/// the pack's `winhttp.dll` proxy loads it. `LD_PRELOAD` gets only the file
/// name and the folder goes to `LD_LIBRARY_PATH`, because `LD_PRELOAD` splits
/// on spaces and server paths often contain them.
pub fn linux_env(server_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("DOORSTOP_ENABLED".into(), "1".into());
    env.insert(
        "DOORSTOP_TARGET_ASSEMBLY".into(),
        server_dir.join(PRELOADER).display().to_string(),
    );
    env.insert("LD_PRELOAD".into(), "libdoorstop_x64.so".into());
    env
}

/// Count error lines BepInEx wrote to its log and name the sources
/// (`[Error  : SomePlugin] …`). Read-only; `None` when there is no log.
pub fn log_errors(server_dir: &Path) -> Option<(usize, Vec<String>)> {
    let text = std::fs::read_to_string(server_dir.join(LOG_FILE)).ok()?;
    let mut count = 0;
    let mut sources: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim_start();
        if !(t.starts_with("[Error") || t.starts_with("[Fatal")) {
            continue;
        }
        count += 1;
        if let Some(src) = t
            .split_once(':')
            .and_then(|(_, r)| r.split_once(']'))
            .map(|(s, _)| s.trim().to_string())
            && !src.is_empty()
            && !sources.contains(&src)
        {
            sources.push(src);
        }
    }
    Some((count, sources))
}
