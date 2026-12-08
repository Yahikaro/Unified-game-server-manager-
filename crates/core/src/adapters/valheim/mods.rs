//! `MODS` for Valheim: BepInEx plugins in `server/BepInEx/plugins`.
//!
//! What works: listing what is installed (with an honest server/client/both
//! side), removing a mod and turning it off/on. What does not yet: installing
//! and updating from Thunderstore through the mod screen. The package logic
//! (`thunderstore::install_package`, dependency strings, file layout) is
//! there, but the network client and dependency resolution for it are not
//! written, so `plan` answers `Unsupported` for those changes instead of
//! pretending. Mods can still be put into `plugins/` by hand and are found.
//!
//! Disabled = `Name.dll.disabled`: BepInEx loads only `*.dll`.

use super::layout::SERVER_DIR;
use super::thunderstore::{self, FoundPlugin, Side as TsSide};
use crate::adapter::mods::{ModContext, ModPlatform};
use crate::mods::model::*;
use crate::mods::side as mod_side;
use crate::{Error, Result};
use sha2::Digest;
use std::path::Path;

pub const SOURCE: &str = "thunderstore";
const DISABLED: &str = ".disabled";

pub fn source_id() -> ModSourceId {
    ModSourceId::new(SOURCE)
}

fn model_side(s: TsSide) -> Side {
    match s {
        TsSide::Server => Side::Server,
        TsSide::Client => Side::Client,
        TsSide::Both => Side::Both,
        TsSide::Unknown => Side::Unknown,
    }
}

fn rel(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn files_of(root: &Path, plugin: &FoundPlugin) -> Vec<InstalledFile> {
    let base = Path::new(SERVER_DIR).join("BepInEx").join("plugins").join(&plugin.entry);
    let mut out = Vec::new();
    collect(root, &base, &mut out, 0);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<InstalledFile>, depth: u32) {
    let abs = root.join(dir);
    if abs.is_file() {
        if let Ok(bytes) = std::fs::read(&abs) {
            out.push(InstalledFile {
                path: rel(dir),
                sha256: hex::encode(sha2::Sha256::digest(&bytes)),
                size: bytes.len() as u64,
            });
        }
        return;
    }
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(&abs) else { return };
    for e in rd.flatten() {
        collect(root, &dir.join(e.file_name()), out, depth + 1);
    }
}

fn to_installed(root: &Path, p: &FoundPlugin) -> InstalledMod {
    let (project, source) = match &p.id {
        Some(id) => (id.clone(), source_id()),
        None => (p.entry.clone(), ModSourceId::new(ModSourceId::LOCAL)),
    };
    let description = p.manifest.as_ref().map(|m| m.description.as_str()).unwrap_or("");
    let (side, _reason) = thunderstore::classify(&project, &[], description);
    let side = model_side(side);
    let files = files_of(root, p);
    let enabled = if p.entry.to_ascii_lowercase().ends_with(".dll") {
        true
    } else {
        // A folder is on when at least one DLL is not renamed.
        files.iter().any(|f| f.path.to_ascii_lowercase().ends_with(".dll")) || files.is_empty()
    };
    let deps = p
        .manifest
        .as_ref()
        .map(|m| {
            m.dependencies
                .iter()
                .filter_map(|d| thunderstore::DependencyString::parse(d))
                .filter(|d| !d.is_bepinex())
                .map(|d| Dependency {
                    target: ModRef {
                        source: source_id(),
                        project: d.id(),
                        version: Some(d.version),
                    },
                    kind: DependencyKind::Required,
                })
                .collect()
        })
        .unwrap_or_default();
    InstalledMod {
        r#ref: ModRef {
            source,
            project,
            version: p.manifest.as_ref().map(|m| m.version_number.clone()),
        },
        display_name: p.manifest.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| p.entry.clone()),
        version_label: p.manifest.as_ref().map(|m| m.version_number.clone()),
        files,
        side,
        // Valheim hands out no mods on join: players install them themselves.
        client_delivery: mod_side::client_delivery(side, false),
        enabled,
        deps,
        origin: Origin::FoundOnDisk,
        load_after: Vec::new(),
        load_before: Vec::new(),
    }
}

pub fn scan(ctx: &ModContext) -> Vec<InstalledMod> {
    thunderstore::scan_plugins(&ctx.instance_root.join(SERVER_DIR))
        .iter()
        .map(|p| to_installed(&ctx.instance_root, p))
        .collect()
}

impl ModPlatform for super::Valheim {
    fn sources(&self) -> Vec<ModSourceId> {
        vec![source_id(), ModSourceId::new(ModSourceId::LOCAL)]
    }

    fn installed(&self, ctx: &ModContext) -> Result<Vec<InstalledMod>> {
        Ok(scan(ctx))
    }

    fn plan(&self, ctx: &ModContext, installed: &[InstalledMod], changes: &[ModChange]) -> Result<ApplyPlan> {
        let _ = ctx;
        let mut result = installed.to_vec();
        let mut ops = Vec::new();
        let find = |result: &[InstalledMod], key: &ModKey| result.iter().position(|m| m.r#ref.key() == *key);
        for change in changes {
            match change {
                ModChange::Install { .. } => return Err(Error::Unsupported("mods.install")),
                ModChange::Update { .. } => return Err(Error::Unsupported("mods.update")),
                ModChange::Remove { key } => {
                    let i = find(&result, key).ok_or_else(|| Error::op("mods_not_installed", key.project.clone()))?;
                    let m = result.remove(i);
                    ops.extend(m.files.iter().map(|f| FileOp::Remove { path: f.path.clone() }));
                }
                ModChange::SetEnabled { key, enabled } => {
                    let i = find(&result, key).ok_or_else(|| Error::op("mods_not_installed", key.project.clone()))?;
                    let m = &mut result[i];
                    if m.enabled == *enabled {
                        continue;
                    }
                    for f in &mut m.files {
                        let lower = f.path.to_ascii_lowercase();
                        let to = if *enabled {
                            match f.path.strip_suffix(DISABLED) {
                                Some(p) => p.to_string(),
                                None => continue,
                            }
                        } else if lower.ends_with(".dll") {
                            format!("{}{DISABLED}", f.path)
                        } else {
                            continue;
                        };
                        ops.push(FileOp::Rename {
                            from: f.path.clone(),
                            to: to.clone(),
                        });
                        f.path = to;
                    }
                    m.enabled = *enabled;
                }
            }
        }
        Ok(ApplyPlan {
            ops,
            result,
            issues: Vec::new(),
        })
    }
}
