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
    /// Download a `.zip` into the shared cache and unpack it into `dest`.
    /// With `subdir`, only entries under that archive folder are unpacked,
    /// with the folder prefix removed (e.g. `BepInExPack_Valheim/`).
    Extract {
        url: String,
        sha256: Option<String>,
        subdir: Option<String>,
        dest: PathBuf,
    },
    /// Unpack an archive that an earlier step placed in the server folder,
    /// then delete it. With `subdir`, only that folder of the archive is
    /// taken and its contents land in `dest`.
    ExtractLocal {
        archive: PathBuf,
        subdir: Option<PathBuf>,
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

/// Choices from the creation wizard that adapters may need beyond the version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct InstallOptions {
    /// Server flavour, e.g. `paper` or `fabric` for Minecraft.
    pub variant: Option<String>,
    /// `label_key`s of agreements the user accepted in the wizard.
    pub accepted_agreements: Vec<String>,
}

pub trait Installer: Send + Sync {
    /// Plan without network access (for adapters whose plan is static).
    fn plan(&self, request: &InstallRequest) -> crate::Result<InstallPlan>;

    /// Plan with network access, e.g. to resolve download URLs and checksums.
    /// Defaults to [`Installer::plan`].
    #[cfg(feature = "net")]
    fn plan_async<'a>(
        &'a self,
        request: &'a InstallRequest,
        _options: &'a InstallOptions,
        _fetcher: &'a dyn crate::net::Fetcher,
    ) -> crate::net::BoxFuture<'a, crate::Result<InstallPlan>> {
        Box::pin(async move { self.plan(request) })
    }

    /// Fill adapter-specific data in a new instance manifest after planning
    /// (e.g. which Java version or jar the server uses). Default: nothing.
    fn init_instance(&self, _instance: &mut crate::instance::InstanceManifest, _plan: &InstallPlan, _options: &InstallOptions) {}
}
