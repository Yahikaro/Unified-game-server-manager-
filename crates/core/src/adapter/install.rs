//! Installation is described declaratively by the adapter and executed by
//! generic installers (HTTP with cache, SteamCMD). Execution lands in Phase 3.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRequest {
    pub version: Option<String>,
    pub instance_root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum InstallStep {
    /// `steamcmd +force_install_dir <dir> +login anonymous +app_update <app_id> [-beta <branch>] validate`
    SteamCmd {
        app_id: u32,
        branch: Option<String>,
        dir: PathBuf,
    },
    /// Download a file into the shared cache, verify, then place it.
    Download {
        url: String,
        sha256: Option<String>,
        sha1: Option<String>,
        dest: PathBuf,
    },
    /// Ensure a shared runtime exists (e.g. Java 21).
    Runtime { kind: RuntimeKind, major: u32 },
    /// Run a program as part of installation (e.g. NeoForge `--installServer`).
    Run {
        program: PathBuf,
        args: Vec<String>,
        working_dir: PathBuf,
    },
    /// Write a text file (only files the adapter owns, never user config silently).
    WriteFile { path: PathBuf, contents: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Java,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlan {
    pub steps: Vec<InstallStep>,
    /// Rough download size for the confirmation screen.
    pub download_bytes: Option<u64>,
    pub disk_bytes: Option<u64>,
    /// Legal agreements the user must accept in the wizard (e.g. Minecraft EULA).
    pub agreements: Vec<Agreement>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agreement {
    pub label_key: String,
    pub url: String,
}

pub trait Installer: Send + Sync {
    fn plan(&self, request: &InstallRequest) -> crate::Result<InstallPlan>;
}
