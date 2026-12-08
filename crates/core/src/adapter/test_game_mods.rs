//! `MODS` for the fake `test-game`: exercises the generic mod infrastructure
//! end to end (plan → backup → apply → rollback → history) without a real game.
//!
//! A test-game mod is a JSON file `<server>/mods/<id>.mod.json` (disabled:
//! `<id>.mod.json.disabled`) describing itself. The only source is `local`:
//! the project id of a local mod is the absolute path of such a file. The game
//! has a load order, stored in `<server>/mods/load-order.txt`, one id per line.

use super::mods::{ModContext, ModPlatform};
use super::test_game::TestGame;
use crate::mods::model::*;
use crate::mods::side;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

const MODS_DIR: &str = "mods";
const EXT: &str = ".mod.json";
const DISABLED: &str = ".disabled";
const ORDER_FILE: &str = "mods/load-order.txt";

/// Contents of a test-game mod file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestModFile {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub client: Option<EnvSupport>,
    #[serde(default)]
    pub server: Option<EnvSupport>,
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub incompatible: Vec<String>,
    #[serde(default)]
    pub load_after: Vec<String>,
}

fn local() -> ModSourceId {
    ModSourceId::new(ModSourceId::LOCAL)
}

fn mod_error(code: &'static str, message: impl Into<String>) -> Error {
    Error::Mods {
        code,
        message: message.into(),
    }
}

fn read_mod_file(path: &Path) -> Result<TestModFile> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Json {
        path: path.to_path_buf(),
        source: e,
    })
}

fn to_installed(f: &TestModFile, file_name: &str, enabled: bool, project: String) -> InstalledMod {
    let side = side::classify(&SideEvidence {
        client: f.client,
        server: f.server,
        ..Default::default()
    });
    let dep = |id: &String, kind| Dependency {
        target: ModRef {
            source: local(),
            project: id.clone(),
            version: None,
        },
        kind,
    };
    let mut deps: Vec<Dependency> = f.requires.iter().map(|d| dep(d, DependencyKind::Required)).collect();
    deps.extend(f.incompatible.iter().map(|d| dep(d, DependencyKind::Incompatible)));
    InstalledMod {
        r#ref: ModRef {
            source: local(),
            project,
            version: Some(f.version.clone()),
        },
        display_name: f.name.clone(),
        version_label: Some(f.version.clone()),
        files: vec![InstalledFile {
            path: format!("{MODS_DIR}/{file_name}"),
            sha256: String::new(),
            size: 0,
        }],
        side,
        client_delivery: side::client_delivery(side, false),
        enabled,
        deps,
        origin: Origin::FoundOnDisk,
        load_after: f.load_after.clone(),
        load_before: Vec::new(),
    }
}

impl TestGame {
    fn scan(&self, root: &Path) -> Result<Vec<InstalledMod>> {
        let dir = root.join(MODS_DIR);
        let mut mods = Vec::new();
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(mods),
            Err(e) => return Err(Error::io(&dir, e)),
        };
        for entry in entries {
            let entry = entry.map_err(|e| Error::io(&dir, e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let enabled = name.ends_with(EXT);
            if !enabled && !name.ends_with(&format!("{EXT}{DISABLED}")) {
                continue;
            }
            let f = read_mod_file(&entry.path())?;
            let id = f.id.clone();
            mods.push(to_installed(&f, &name, enabled, id));
        }
        // Current load order: listed ids first in file order, the rest by id.
        let order: Vec<String> = std::fs::read_to_string(root.join(ORDER_FILE))
            .map(|s| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
            .unwrap_or_default();
        mods.sort_by_key(|m| {
            (
                order.iter().position(|o| *o == m.r#ref.project).unwrap_or(usize::MAX),
                m.r#ref.project.clone(),
            )
        });
        Ok(mods)
    }

    fn order_op(mods: &[InstalledMod]) -> FileOp {
        let mut contents: String = mods
            .iter()
            .filter(|m| m.enabled)
            .map(|m| format!("{}\n", m.r#ref.project))
            .collect();
        if contents.is_empty() {
            contents.push('\n');
        }
        FileOp::WriteText {
            path: ORDER_FILE.into(),
            contents,
        }
    }
}

fn find<'a>(mods: &'a mut [InstalledMod], key: &ModKey) -> Result<&'a mut InstalledMod> {
    mods.iter_mut()
        .find(|m| m.r#ref.key() == *key)
        .ok_or_else(|| mod_error("mods_not_installed", key.project.clone()))
}

impl ModPlatform for TestGame {
    fn sources(&self) -> Vec<ModSourceId> {
        vec![local()]
    }

    fn supports_load_order(&self) -> bool {
        true
    }

    fn installed(&self, ctx: &ModContext) -> Result<Vec<InstalledMod>> {
        self.scan(&ctx.instance_root)
    }

    fn plan(&self, _ctx: &ModContext, installed: &[InstalledMod], changes: &[ModChange]) -> Result<ApplyPlan> {
        let mut result = installed.to_vec();
        let mut ops = Vec::new();
        for change in changes {
            match change {
                ModChange::Install { r#ref } => {
                    if r#ref.source.as_str() != ModSourceId::LOCAL {
                        return Err(Error::Unsupported("mods.source"));
                    }
                    let from = Path::new(&r#ref.project);
                    // Collections keep only the mod id for local mods; without
                    // the original file there is nothing to install from.
                    if !from.is_absolute() || !from.is_file() {
                        return Err(mod_error("mods_source_missing", r#ref.project.clone()));
                    }
                    let f = read_mod_file(from)?;
                    if result.iter().any(|m| m.r#ref.project == f.id) {
                        return Err(mod_error("mods_already_installed", f.id));
                    }
                    let file_name = format!("{}{EXT}", f.id);
                    let sha256 = crate::mods::transaction::sha256_file(from)?;
                    ops.push(FileOp::Put {
                        from: from.to_path_buf(),
                        to: format!("{MODS_DIR}/{file_name}"),
                        sha256,
                    });
                    let id = f.id.clone();
                    result.push(to_installed(&f, &file_name, true, id));
                }
                ModChange::Update { .. } => return Err(Error::Unsupported("mods.update")),
                ModChange::Remove { key } => {
                    let m = find(&mut result, key)?;
                    for f in &m.files {
                        ops.push(FileOp::Remove { path: f.path.clone() });
                    }
                    let key = key.clone();
                    result.retain(|m| m.r#ref.key() != key);
                }
                ModChange::SetEnabled { key, enabled } => {
                    let m = find(&mut result, key)?;
                    if m.enabled == *enabled {
                        continue;
                    }
                    let base = format!("{MODS_DIR}/{}{EXT}", m.r#ref.project);
                    let disabled = format!("{base}{DISABLED}");
                    let (from, to) = if *enabled { (disabled, base) } else { (base, disabled) };
                    ops.push(FileOp::Rename { from, to: to.clone() });
                    m.enabled = *enabled;
                    m.files = vec![InstalledFile {
                        path: to,
                        sha256: String::new(),
                        size: 0,
                    }];
                }
            }
        }
        if !ops.is_empty() {
            ops.push(Self::order_op(&result));
        }
        Ok(ApplyPlan {
            ops,
            result,
            issues: Vec::new(),
        })
    }

    fn plan_load_order(&self, _ctx: &ModContext, installed: &[InstalledMod], order: &[ModKey]) -> Result<ApplyPlan> {
        let mut result: Vec<InstalledMod> = Vec::with_capacity(installed.len());
        for key in order {
            if let Some(m) = installed.iter().find(|m| m.r#ref.key() == *key) {
                result.push(m.clone());
            }
        }
        for m in installed {
            if !result.iter().any(|r| r.r#ref.key() == m.r#ref.key()) {
                result.push(m.clone());
            }
        }
        Ok(ApplyPlan {
            ops: vec![Self::order_op(&result)],
            result,
            issues: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::InstanceManifest;

    pub(crate) fn write_mod(dir: &Path, id: &str, extra: serde_json::Value) -> std::path::PathBuf {
        let mut v = serde_json::json!({"id": id, "name": format!("Mod {id}"), "version": "1.0.0"});
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        let p = dir.join(format!("{id}{EXT}"));
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p
    }

    fn ctx(root: &Path) -> ModContext {
        let manifest: InstanceManifest = serde_json::from_value(serde_json::json!({
            "schema_version": 1, "id": "s1", "game_id": "test-game", "name": "S", "created_at": "now"
        }))
        .unwrap();
        ModContext {
            instance_root: root.to_path_buf(),
            manifest,
            cache_dir: root.join("cache"),
        }
    }

    #[test]
    fn scan_reads_mods_sides_and_order() {
        let d = tempfile::tempdir().unwrap();
        let mods = d.path().join("mods");
        write_mod(&mods, "b", serde_json::json!({"client": "required", "server": "required"}));
        write_mod(&mods, "a", serde_json::json!({}));
        std::fs::write(mods.join("load-order.txt"), "b\na\n").unwrap();
        let got = TestGame::new().installed(&ctx(d.path())).unwrap();
        assert_eq!(got.iter().map(|m| m.r#ref.project.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(got[0].side, Side::Both);
        // No evidence → honest Unknown, not "server".
        assert_eq!(got[1].side, Side::Unknown);
    }

    #[test]
    fn plan_install_disable_remove_does_not_touch_disk() {
        let d = tempfile::tempdir().unwrap();
        let catalog = d.path().join("catalog");
        let src = write_mod(&catalog, "new", serde_json::json!({}));
        let root = d.path().join("srv");
        write_mod(&root.join("mods"), "old", serde_json::json!({}));
        let g = TestGame::new();
        let c = ctx(&root);
        let installed = g.installed(&c).unwrap();
        let before = std::fs::read_dir(root.join("mods")).unwrap().count();
        let old = installed[0].r#ref.key();
        let plan = g
            .plan(
                &c,
                &installed,
                &[
                    ModChange::Install {
                        r#ref: ModRef {
                            source: local(),
                            project: src.to_string_lossy().into_owned(),
                            version: None,
                        },
                    },
                    ModChange::SetEnabled {
                        key: old.clone(),
                        enabled: false,
                    },
                ],
            )
            .unwrap();
        assert_eq!(std::fs::read_dir(root.join("mods")).unwrap().count(), before);
        assert!(matches!(plan.ops[0], FileOp::Put { .. }));
        assert!(matches!(plan.ops[1], FileOp::Rename { .. }));
        assert_eq!(plan.result.len(), 2);
        assert!(!plan.result.iter().find(|m| m.r#ref.key() == old).unwrap().enabled);
        let rm = g.plan(&c, &installed, &[ModChange::Remove { key: old }]).unwrap();
        assert!(matches!(&rm.ops[0], FileOp::Remove { path } if path == "mods/old.mod.json"));
        assert!(rm.result.is_empty());
    }
}
