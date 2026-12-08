//! Server instances: create, install, configure and start. The app shell
//! keeps live connections to hosts; this module holds the logic so it can be
//! tested without a UI.

use crate::adapter::install::{InstallOptions, InstallPlan, InstallRequest};
use crate::adapter::lifecycle::LaunchContext;
use crate::adapter::{GameAdapter, Registry};
use crate::host_client::spawn_host;
use crate::host_protocol::HostSpec;
use crate::install::{InstallEnv, InstallProgress, execute};
use crate::instance::{INSTANCE_SCHEMA_VERSION, InstanceManifest};
use crate::net::Fetcher;
use crate::paths::AppPaths;
use crate::storage::{Database, RuntimeRow, ServerRow};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateRequest {
    pub game_id: String,
    pub name: String,
    pub version: Option<String>,
    pub variant: Option<String>,
    /// Initial values for config fields (ids from the adapter's schema).
    #[serde(default)]
    pub config: BTreeMap<String, Value>,
    #[serde(default)]
    pub accepted_agreements: Vec<String>,
    /// Custom folder; default is `<servers_dir>/<name>`.
    pub root: Option<PathBuf>,
}

/// File that exists while a server is not fully installed.
pub fn install_marker(root: &Path) -> PathBuf {
    root.join(crate::instance::MANIFEST_DIR).join("installing.json")
}

/// The request of an unfinished installation, if the server has one.
pub fn pending_install(root: &Path) -> Option<CreateRequest> {
    serde_json::from_slice(&std::fs::read(install_marker(root)).ok()?).ok()
}

/// Whether the server folder carries the "not fully installed" marker.
pub fn is_incomplete(root: &Path) -> bool {
    install_marker(root).is_file()
}

/// Sortable unique id (time + randomness), safe for file and pipe names.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let millis = time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000;
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(time::OffsetDateTime::now_utc().unix_timestamp_nanos() as u128);
    h.write_u32(std::process::id());
    format!("{:012x}{:08x}", millis as u64, h.finish() as u32)
}

/// Folder name from a user-chosen server name: keeps letters (any script),
/// digits, spaces, `-` and `_`; replaces the rest.
pub fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' })
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']).to_string();
    // Windows reserved names.
    let upper = cleaned.to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || (upper.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT")) && upper.as_bytes()[3].is_ascii_digit());
    if cleaned.is_empty() || reserved {
        format!("server-{cleaned}")
    } else {
        cleaned.chars().take(64).collect()
    }
}

fn unique_dir(base: &Path, name: &str) -> PathBuf {
    let first = base.join(folder_name(name));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| base.join(format!("{} ({n})", folder_name(name))))
        .find(|p| !p.exists())
        .expect("infinite iterator")
}

fn now() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

pub struct ServerManager {
    pub registry: Registry,
    pub fetcher: Arc<dyn Fetcher>,
}

pub struct Prepared {
    pub instance: InstanceManifest,
    pub root: PathBuf,
    pub plan: InstallPlan,
}

impl ServerManager {
    fn adapter(&self, game_id: &str) -> Result<&Arc<dyn GameAdapter>> {
        self.registry.get(game_id)
    }

    /// Validate the request and compute the install plan. Nothing is written.
    pub async fn prepare(&self, paths: &AppPaths, req: &CreateRequest) -> Result<Prepared> {
        self.prepare_with(paths, req, None).await
    }

    /// Like [`Self::prepare`] for an interrupted installation: the server
    /// keeps its id and folder, and the folder may already hold files.
    pub async fn prepare_resume(&self, paths: &AppPaths, req: &CreateRequest, id: &str, root: &Path) -> Result<Prepared> {
        self.prepare_with(paths, req, Some((id, root))).await
    }

    async fn prepare_with(&self, paths: &AppPaths, req: &CreateRequest, resume: Option<(&str, &Path)>) -> Result<Prepared> {
        let name = req.name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(Error::InvalidInput {
                field: "name",
                reason: "1–64 characters".into(),
            });
        }
        let adapter = self.adapter(&req.game_id)?;
        let installer = adapter.installer().ok_or_else(|| Error::InvalidInput {
            field: "game",
            reason: "this game cannot be installed".into(),
        })?;
        let root = match &req.root {
            _ if resume.is_some() => resume.map(|(_, r)| r.to_path_buf()).unwrap_or_default(),
            Some(r) if !r.is_absolute() => {
                return Err(Error::InvalidInput {
                    field: "root",
                    reason: "must be an absolute path".into(),
                });
            }
            Some(r) if r.exists() && std::fs::read_dir(r).map(|mut d| d.next().is_some()).unwrap_or(true) => {
                return Err(Error::InvalidInput {
                    field: "root",
                    reason: "folder is not empty".into(),
                });
            }
            Some(r) => r.clone(),
            None => unique_dir(&paths.servers_dir, name),
        };
        let options = InstallOptions {
            variant: req.variant.clone(),
            accepted_agreements: req.accepted_agreements.clone(),
        };
        let install_req = InstallRequest {
            version: req.version.clone(),
            instance_root: root.clone(),
        };
        let plan = installer.plan_async(&install_req, &options, self.fetcher.as_ref()).await?;
        let mut instance = InstanceManifest {
            schema_version: INSTANCE_SCHEMA_VERSION,
            id: resume.map(|(i, _)| i.to_string()).unwrap_or_else(new_id),
            game_id: req.game_id.clone(),
            name: name.to_string(),
            created_at: now(),
            version: crate::instance::VersionInfo {
                game: req.version.clone(),
                loader: None,
            },
            config: Default::default(),
            autostart: false,
            notes: String::new(),
            extra: Default::default(),
        };
        if let Some(mem) = req.config.get("memory_mb") {
            instance.config.basic.insert("memory_mb".into(), mem.clone());
        }
        installer.init_instance(&mut instance, &plan, &options);
        // Reject settings the server would refuse before anything is downloaded.
        if !req.config.is_empty()
            && let Some(schema) = adapter.config()
        {
            schema.plan_write(&instance, &root, &req.config)?;
        }
        Ok(Prepared { instance, root, plan })
    }

    /// Write the manifest, add the server to the database and mark it as
    /// "installing". Done before the command returns, so the server is in the
    /// list as soon as the caller knows its id. The marker holds the request so
    /// an interrupted installation can be continued.
    pub fn register(&self, db: &std::sync::Mutex<Database>, prepared: &Prepared, request: &CreateRequest) -> Result<()> {
        let Prepared { instance, root, .. } = prepared;
        std::fs::create_dir_all(root).map_err(|e| Error::io(root, e))?;
        instance.save(root)?;
        let marker = install_marker(root);
        let json = serde_json::to_vec(request).map_err(|e| Error::InvalidInput {
            field: "request",
            reason: e.to_string(),
        })?;
        crate::fsutil::write_atomic(&marker, &json)?;
        let db = db.lock().unwrap_or_else(|p| p.into_inner());
        if db.server(&instance.id)?.is_none() {
            db.insert_server(&ServerRow {
                id: instance.id.clone(),
                game_id: instance.game_id.clone(),
                name: instance.name.clone(),
                root_path: root.display().to_string(),
                created_at: instance.created_at.clone(),
            })?;
        }
        Ok(())
    }

    /// Write the manifest, register the server, run the install plan and
    /// apply the initial configuration. On failure the server stays
    /// registered so the user can retry or remove it.
    pub async fn install(
        &self,
        db: &std::sync::Mutex<Database>,
        paths: &AppPaths,
        prepared: &Prepared,
        initial_config: &BTreeMap<String, Value>,
        cancel: &AtomicBool,
        report: &(dyn Fn(InstallProgress) + Send + Sync),
    ) -> Result<()> {
        let Prepared { instance, root, plan } = prepared;
        std::fs::create_dir_all(root).map_err(|e| Error::io(root, e))?;
        instance.save(root)?;
        {
            let db = db.lock().unwrap_or_else(|p| p.into_inner());
            if db.server(&instance.id)?.is_none() {
                db.insert_server(&ServerRow {
                    id: instance.id.clone(),
                    game_id: instance.game_id.clone(),
                    name: instance.name.clone(),
                    root_path: root.display().to_string(),
                    created_at: instance.created_at.clone(),
                })?;
            }
        }
        tracing::info!(topic = "install", server = %instance.id, msg_key = "install.started", game = %instance.game_id, "installation started");
        let cache = crate::install::cache::DownloadCache::for_paths(paths);
        let env = InstallEnv {
            fetcher: self.fetcher.as_ref(),
            cache: &cache,
            runtimes_dir: &paths.runtimes_dir,
            instance_root: root,
            cancel,
        };
        if let Err(e) = execute(plan, &env, report).await {
            tracing::error!(topic = "install", server = %instance.id, msg_key = e.code(), error = %e, "installation failed");
            return Err(e.into());
        }
        self.apply_config(instance, root, initial_config)?;
        let _ = std::fs::remove_file(install_marker(root));
        tracing::info!(topic = "install", server = %instance.id, msg_key = "install.finished", "installation finished");
        Ok(())
    }

    /// Write config values through the adapter's schema (file fields) and the
    /// manifest (instance fields such as memory).
    pub fn apply_config(&self, instance: &InstanceManifest, root: &Path, values: &BTreeMap<String, Value>) -> Result<()> {
        let adapter = self.adapter(&instance.game_id)?;
        let Some(schema) = adapter.config() else { return Ok(()) };
        let plan = schema.plan_write(instance, root, values)?;
        for change in plan.files {
            crate::fsutil::write_atomic(&root.join(&change.path), change.after.as_bytes())?;
        }
        let mut m = InstanceManifest::load(root)?;
        let mut touched = false;
        for f in schema.fields(&m)? {
            if matches!(
                f.location,
                crate::adapter::config::FieldLocation::LaunchArgument | crate::adapter::config::FieldLocation::Instance
            ) && let Some(v) = values.get(&f.id)
            {
                m.config.basic.insert(f.id.clone(), v.clone());
                touched = true;
            }
        }
        if touched {
            m.save(root)?;
        }
        Ok(())
    }

    /// Start the server in a new host process. Returns the host PID.
    pub fn start(&self, db: &std::sync::Mutex<Database>, paths: &AppPaths, host_exe: &Path, server_id: &str) -> Result<u32> {
        let row = db
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .server(server_id)?
            .ok_or_else(|| Error::UnknownGame(server_id.into()))?;
        let root = PathBuf::from(&row.root_path);
        let instance = InstanceManifest::load(&root)?;
        let adapter = self.adapter(&instance.game_id)?;
        let lifecycle = adapter.lifecycle();
        let ctx = LaunchContext {
            instance_root: root.clone(),
            runtimes_dir: paths.runtimes_dir.clone(),
        };
        let spec = HostSpec {
            server_id: instance.id.clone(),
            launch: lifecycle.launch_spec(&instance, &ctx)?,
            stop: lifecycle.stop_strategy(&instance),
            readiness: lifecycle.readiness(&instance),
            priority: instance.config.advanced.priority,
            affinity: instance.config.advanced.affinity.clone(),
            console_log_dir: paths.logs_dir.join("servers").join(&instance.id),
            backlog_lines: 5000,
        };
        let spec_file = root.join(crate::instance::MANIFEST_DIR).join("host-spec.json");
        let pid = spawn_host(host_exe, &spec, &spec_file).map_err(|e| Error::io(host_exe, e))?;
        db.lock().unwrap_or_else(|p| p.into_inner()).set_runtime(&RuntimeRow {
            server_id: instance.id.clone(),
            host_pid: pid,
            host_started_at: now(),
        })?;
        tracing::info!(topic = "lifecycle", server = %instance.id, msg_key = "lifecycle.start", pid, "server start requested");
        Ok(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_safe() {
        assert_eq!(folder_name("Выживание с друзьями"), "Выживание с друзьями");
        assert_eq!(folder_name("a/b:c*?"), "a_b_c__");
        assert_eq!(folder_name("  ..CON.. "), "server-CON");
        assert_eq!(folder_name("com1"), "server-com1");
        assert_eq!(folder_name(""), "server-");
    }

    #[test]
    fn ids_are_unique_and_sortable() {
        let a = new_id();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = new_id();
        assert_ne!(a, b);
        assert!(a < b);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
