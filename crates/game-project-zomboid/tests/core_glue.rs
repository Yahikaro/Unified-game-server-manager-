//! Project Zomboid through the core's generic services: mods (plan, apply with backup, history,
//! undo, load order), backups targets and diagnostics. Synthetic server folders only; the
//! Workshop backend is a fake that "downloads" prepared items into the cache.

use game_project_zomboid::ProjectZomboid;
use game_project_zomboid::workshop::{self, WorkshopBackend, WorkshopDetails};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use ugsm_core::adapter::{GameAdapter, ModContext, ModPlatform, Registry, capabilities_of};
use ugsm_core::instance::InstanceManifest;
use ugsm_core::mods::model::*;
use ugsm_core::mods::service::{self, ApplyOutcome, ModEnv};
use ugsm_core::storage::Database;

const INI: &str = "# Комментарий на языке интерфейса\r\nPublic=false\r\nMods=ZombieBuddy;Gear\r\nWorkshopItems=100;200\r\nMap=Muldraugh, KY\r\nMaxPlayers=8\r\n";

fn write(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// B42 layout: `<content>/<wid>/mods/<folder>/42/mod.info` (+ `common/`).
fn workshop_mod(content: &Path, wid: u64, folder: &str, info: &str, map: Option<&str>) {
    let base = content.join(wid.to_string()).join("mods").join(folder);
    write(&base.join("42").join("mod.info"), info);
    std::fs::create_dir_all(base.join("common")).unwrap();
    if let Some(m) = map {
        std::fs::create_dir_all(base.join("42").join("media").join("maps").join(m)).unwrap();
    }
}

/// (folder, mod.info, map)
type FakeMod = (&'static str, &'static str, Option<&'static str>);

#[derive(Default)]
struct FakeSteam {
    items: Vec<(u64, Vec<FakeMod>)>,
    downloads: Mutex<Vec<u64>>,
    time_updated: u64,
}

impl WorkshopBackend for FakeSteam {
    fn download(&self, item: u64, cache_root: &Path) -> game_project_zomboid::Result<PathBuf> {
        self.downloads.lock().unwrap().push(item);
        let Some((_, mods)) = self.items.iter().find(|(i, _)| *i == item) else {
            return Err(game_project_zomboid::Error::Workshop(format!(
                "ERROR! Download item {item} failed (Failure)."
            )));
        };
        let content = workshop::content_dir(cache_root);
        for (folder, info, map) in mods {
            workshop_mod(&content, item, folder, info, *map);
        }
        Ok(workshop::downloaded_item_dir(cache_root, item))
    }
    fn details(&self, items: &[u64]) -> game_project_zomboid::Result<Vec<WorkshopDetails>> {
        Ok(items
            .iter()
            .map(|&id| WorkshopDetails {
                id,
                result: 1,
                title: Some(format!("Item {id}")),
                time_updated: Some(self.time_updated),
                file_size: Some(1),
                consumer_app_id: Some(108600),
                banned: false,
                tags: vec![],
            })
            .collect())
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    backups: PathBuf,
    cache: PathBuf,
    db: Database,
    reg: Registry,
    steam: Arc<FakeSteam>,
}

fn manifest() -> serde_json::Value {
    json!({"schema_version":1,"id":"pz1","game_id":"project-zomboid","name":"PZ","created_at":"now",
           "project_zomboid": {"server_name": "ugsm"}})
}

impl Fx {
    fn new(steam: FakeSteam) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("srv");
        write(&root.join(".ugsm/instance.json"), &manifest().to_string());
        write(&root.join("data/Server/ugsm.ini"), INI);
        write(&root.join("data/version.txt"), "42.22.2\n");
        let content = root.join("server/steamapps/workshop/content/108600");
        workshop_mod(
            &content,
            100,
            "ZombieBuddy",
            "name=Zombie Buddy\r\nid=ZombieBuddy\r\njavaJarFile=media/java/zb.jar\r\n",
            None,
        );
        workshop_mod(
            &content,
            200,
            "Gear",
            "name=Black Division Gear\r\nid=Gear\r\nrequire=\\ZombieBuddy\r\nloadModAfter=\\ZombieBuddy\r\nmodversion=1.4\r\n",
            None,
        );
        workshop_mod(
            &content,
            200,
            "GearExtra",
            "name=Gear Extra\r\nid=GearExtra\r\nrequire=\\Gear\r\n",
            None,
        );
        write(
            &root.join("server/steamapps/workshop/appworkshop_108600.acf"),
            "\"AppWorkshop\"\n{\n\t\"WorkshopItemsInstalled\"\n\t{\n\t\t\"200\"\n\t\t{\n\t\t\t\"size\"\t\t\"10\"\n\t\t\t\"timeupdated\"\t\t\"1700000000\"\n\t\t\t\"manifest\"\t\t\"1\"\n\t\t}\n\t}\n}\n",
        );
        let db = Database::open_in_memory().unwrap();
        db.conn()
            .execute(
                "INSERT INTO servers(id, game_id, name, root_path, created_at) VALUES ('pz1','project-zomboid','PZ',?1,'now')",
                [root.to_string_lossy()],
            )
            .unwrap();
        let steam = Arc::new(steam);
        let mut reg = Registry::new();
        reg.register(Arc::new(ProjectZomboid::with_workshop(steam.clone())));
        Self {
            backups: dir.path().join("backups"),
            cache: dir.path().join("temp"),
            root,
            db,
            reg,
            steam,
            _dir: dir,
        }
    }
    fn env(&self) -> ModEnv<'_> {
        ModEnv {
            registry: &self.reg,
            conn: self.db.conn(),
            backups_dir: &self.backups,
            cache_dir: &self.cache,
            fail_after_ops: None,
        }
    }
    fn ini(&self) -> String {
        std::fs::read_to_string(self.root.join("data/Server/ugsm.ini")).unwrap()
    }
    fn ctx(&self) -> ModContext {
        ModContext {
            instance_root: self.root.clone(),
            manifest: serde_json::from_value(manifest()).unwrap(),
            cache_dir: self.cache.join("mods"),
        }
    }
}

fn ws(project: &str) -> ModKey {
    ModKey {
        source: ModSourceId::new("steam-workshop"),
        project: project.into(),
    }
}

fn install(project: &str) -> ModChange {
    ModChange::Install {
        r#ref: ModRef {
            source: ModSourceId::new("steam-workshop"),
            project: project.into(),
            version: None,
        },
    }
}

fn codes(p: &ApplyPlan) -> Vec<&str> {
    p.issues.iter().map(|i| i.code.as_str()).collect()
}

#[test]
fn capabilities_include_mods_backups_diagnostics() {
    let a = ProjectZomboid::new();
    let c = capabilities_of(&a);
    assert!(c.names().contains(&"MODS"), "{:?}", c.names());
    assert!(c.names().contains(&"DIAGNOSTICS"), "{:?}", c.names());
    assert!(a.backups().is_some());
    assert!(a.mods().unwrap().supports_load_order());
}

#[test]
fn installed_reads_ini_and_workshop() {
    let fx = Fx::new(FakeSteam::default());
    let view = service::installed(&fx.env(), "pz1").unwrap();
    let keys: Vec<(&str, bool)> = view.mods.iter().map(|m| (m.r#ref.project.as_str(), m.enabled)).collect();
    assert_eq!(
        keys,
        vec![("100/ZombieBuddy", true), ("200/Gear", true), ("200/GearExtra", false)]
    );
    let zb = &view.mods[0];
    assert_eq!(zb.side, Side::Both);
    assert_eq!(
        zb.client_delivery,
        ClientDelivery::Manual,
        "Java mod: players install the loader by hand"
    );
    let gear = &view.mods[1];
    assert_eq!(gear.client_delivery, ClientDelivery::Automatic);
    assert_eq!(gear.version_label.as_deref(), Some("1.4"));
    assert_eq!(gear.r#ref.version.as_deref(), Some("1700000000"), "acf timeupdated");
    assert_eq!(gear.deps[0].target.key(), ws("100/ZombieBuddy"));
    assert_eq!(gear.load_after, vec!["100/ZombieBuddy"]);
    let codes: Vec<&str> = view.issues.iter().map(|i| i.code.as_str()).collect();
    assert!(codes.contains(&"players_must_install"), "{codes:?}");
    assert!(!codes.contains(&"missing_dependency"), "{codes:?}");
}

#[test]
fn install_downloads_into_cache_and_plans_ini_only() {
    let fx = Fx::new(FakeSteam {
        items: vec![(
            300,
            vec![(
                "Bedford",
                "name=Bedford Falls\r\nid=BedfordFalls\r\nrequire=\\Gear\r\n",
                Some("Bedford Falls"),
            )],
        )],
        ..Default::default()
    });
    let before = fx.ini();
    let plan = service::plan(
        &fx.env(),
        "pz1",
        &[install("https://steamcommunity.com/sharedfiles/filedetails/?id=300")],
    )
    .unwrap();
    assert_eq!(fx.ini(), before, "planning never writes");
    assert_eq!(*fx.steam.downloads.lock().unwrap(), vec![300]);
    assert!(
        fx.cache
            .join("mods/steam-workshop/steamapps/workshop/content/108600/300")
            .is_dir(),
        "downloaded into the cache"
    );
    assert!(
        !fx.root.join("server/steamapps/workshop/content/108600/300").exists(),
        "server folder untouched"
    );
    assert!(!plan.is_blocked(), "{:?}", plan.issues);
    assert_eq!(plan.ops.len(), 1);
    let FileOp::WriteText { path, contents } = &plan.ops[0] else {
        panic!("{:?}", plan.ops)
    };
    assert_eq!(path, "data/Server/ugsm.ini");
    assert!(contents.contains("WorkshopItems=100;200;300\r\n"), "{contents}");
    assert!(contents.contains("Mods=ZombieBuddy;Gear;BedfordFalls\r\n"), "{contents}");
    assert!(
        contents.contains("Map=Bedford Falls;Muldraugh, KY\r\n"),
        "map before vanilla: {contents}"
    );
    assert!(
        contents.contains("# Комментарий на языке интерфейса\r\nPublic=false\r\n"),
        "rest kept"
    );
    assert!(codes(&plan).contains(&"pz.downloads_on_start"), "{:?}", codes(&plan));
    let bf = plan.result.iter().find(|m| m.r#ref.project == "300/BedfordFalls").unwrap();
    assert!(bf.enabled);

    // Apply through the core: backup, write, history.
    let out = service::apply(&fx.env(), "pz1", &[install("300")]).unwrap();
    assert!(matches!(out, ApplyOutcome::Applied { .. }), "{out:?}");
    assert!(fx.ini().contains("Mods=ZombieBuddy;Gear;BedfordFalls\r\n"));
    assert_eq!(fx.steam.downloads.lock().unwrap().len(), 1, "second plan reuses the cache");
    let view = service::installed(&fx.env(), "pz1").unwrap();
    let bf = view.mods.iter().find(|m| m.r#ref.project == "300/BedfordFalls").unwrap();
    assert_eq!(bf.origin, Origin::Ugsm);
    let hist = service::history(&fx.env(), "pz1", 10).unwrap();
    assert!(!hist.is_empty());
    let backup = hist[0].backup_path.clone().expect("undo available");
    service::undo(&fx.env(), "pz1", Path::new(&backup)).unwrap();
    assert_eq!(fx.ini(), before, "undo restores the ini byte for byte");
}

#[test]
fn dependency_is_enabled_and_ordered() {
    let fx = Fx::new(FakeSteam::default());
    // GearExtra requires Gear; enabling it needs nothing else.
    let plan = service::plan(
        &fx.env(),
        "pz1",
        &[ModChange::SetEnabled {
            key: ws("200/GearExtra"),
            enabled: true,
        }],
    )
    .unwrap();
    let FileOp::WriteText { contents, .. } = &plan.ops[0] else {
        panic!()
    };
    assert!(contents.contains("Mods=ZombieBuddy;Gear;GearExtra\r\n"), "{contents}");
    assert!(!plan.is_blocked(), "{:?}", plan.issues);

    // Disabling ZombieBuddy breaks Gear: the core blocks it.
    let plan = service::plan(
        &fx.env(),
        "pz1",
        &[ModChange::SetEnabled {
            key: ws("100/ZombieBuddy"),
            enabled: false,
        }],
    )
    .unwrap();
    assert!(plan.is_blocked());
    assert!(codes(&plan).contains(&"dependency_disabled"), "{:?}", codes(&plan));
}

#[test]
fn item_with_several_mods_asks_which() {
    let fx = Fx::new(FakeSteam {
        items: vec![(
            400,
            vec![
                ("AZ", "name=Authentic Z\r\nid=Authentic Z - Current\r\n", None),
                ("AZLite", "name=Authentic Z Lite\r\nid=AuthenticZLite\r\n", None),
            ],
        )],
        ..Default::default()
    });
    let plan = service::plan(&fx.env(), "pz1", &[install("400")]).unwrap();
    assert!(codes(&plan).contains(&"pz.choose_mods"), "{:?}", codes(&plan));
    let FileOp::WriteText { contents, .. } = &plan.ops[0] else {
        panic!()
    };
    assert!(contents.contains("WorkshopItems=100;200;400\r\n"));
    assert!(contents.contains("Mods=ZombieBuddy;Gear\r\n"), "nothing enabled by guess");
    let az: Vec<_> = plan.result.iter().filter(|m| m.r#ref.project.starts_with("400/")).collect();
    assert_eq!(az.len(), 2);
    assert!(az.iter().all(|m| !m.enabled));

    // Picking one by key, with a space in the Mod ID.
    let plan = service::plan(&fx.env(), "pz1", &[install("400/Authentic Z - Current")]).unwrap();
    let FileOp::WriteText { contents, .. } = &plan.ops[0] else {
        panic!()
    };
    assert!(
        contents.contains("Mods=ZombieBuddy;Gear;Authentic Z - Current\r\n"),
        "{contents}"
    );
}

#[test]
fn failed_download_blocks() {
    let fx = Fx::new(FakeSteam::default());
    let plan = service::plan(&fx.env(), "pz1", &[install("999")]).unwrap();
    assert!(plan.is_blocked());
    assert!(codes(&plan).contains(&"pz.workshop_download_failed"));
    assert!(plan.ops.is_empty());
}

#[test]
fn remove_item_and_disable_keep_lists_consistent() {
    let fx = Fx::new(FakeSteam::default());
    // Disable: the item stays listed, so the mod stays visible as disabled.
    let ctx = fx.ctx();
    let a = ProjectZomboid::new();
    let p = a.plan(&ctx, &[], &[ModChange::Remove { key: ws("200/Gear") }]).unwrap();
    let FileOp::WriteText { contents, .. } = &p.ops[0] else {
        panic!()
    };
    assert!(contents.contains("Mods=ZombieBuddy\r\n"));
    assert!(
        contents.contains("WorkshopItems=100\r\n"),
        "no enabled mod left in 200: {contents}"
    );

    let p = a
        .plan(
            &ctx,
            &[],
            &[ModChange::SetEnabled {
                key: ws("200/Gear"),
                enabled: false,
            }],
        )
        .unwrap();
    let FileOp::WriteText { contents, .. } = &p.ops[0] else {
        panic!()
    };
    assert!(contents.contains("Mods=ZombieBuddy\r\n"));
    assert!(contents.contains("WorkshopItems=100;200\r\n"));

    // Update: nothing to write, the server updates on start.
    let p = a
        .plan(
            &ctx,
            &[],
            &[ModChange::Update {
                key: ws("200/Gear"),
                to: None,
            }],
        )
        .unwrap();
    assert!(p.ops.is_empty());
    assert!(p.issues.iter().any(|i| i.code == "pz.updates_on_restart"));
}

#[test]
fn load_order_writes_mods_line() {
    let fx = Fx::new(FakeSteam::default());
    // Wrong order (Gear needs ZombieBuddy first): the core flags it but it is the user's call.
    let p = service::plan_load_order(&fx.env(), "pz1", &[ws("200/Gear"), ws("100/ZombieBuddy")]).unwrap();
    let FileOp::WriteText { contents, .. } = &p.ops[0] else {
        panic!()
    };
    assert!(contents.contains("Mods=Gear;ZombieBuddy\r\n"));
    assert!(codes(&p).contains(&"load_order_violation"), "{:?}", codes(&p));
    // Must list every enabled mod.
    assert!(service::plan_load_order(&fx.env(), "pz1", &[ws("200/Gear")]).is_err());
}

#[test]
fn updates_compare_workshop_time() {
    let fx = Fx::new(FakeSteam {
        time_updated: 1800000000,
        ..Default::default()
    });
    let ups = service::updates(&fx.env(), "pz1", false).unwrap_or_else(|e| panic!("{e}"));
    let keys: Vec<&str> = ups.iter().map(|u| u.key.project.as_str()).collect();
    // ZombieBuddy (item 100) has no acf entry; Gear and GearExtra are older than Steam's.
    assert!(keys.contains(&"200/Gear"), "{keys:?}");
    let fx = Fx::new(FakeSteam {
        time_updated: 1700000000,
        ..Default::default()
    });
    let ups = service::updates(&fx.env(), "pz1", false).unwrap();
    assert!(!ups.iter().any(|u| u.key.project == "200/Gear"), "same time = up to date");
}

#[test]
fn ini_missing_before_first_start() {
    let fx = Fx::new(FakeSteam::default());
    std::fs::remove_file(fx.root.join("data/Server/ugsm.ini")).unwrap();
    let view = service::installed(&fx.env(), "pz1").unwrap();
    assert!(view.mods.is_empty());
    let p = service::plan(
        &fx.env(),
        "pz1",
        &[ModChange::SetEnabled {
            key: ws("100/ZombieBuddy"),
            enabled: true,
        }],
    )
    .unwrap();
    assert!(codes(&p).contains(&"pz.ini_before_first_start"));
    let FileOp::WriteText { contents, .. } = &p.ops[0] else {
        panic!()
    };
    assert!(contents.contains("Mods=ZombieBuddy"));
}

#[test]
fn backup_targets_and_diagnostics() {
    let fx = Fx::new(FakeSteam::default());
    let m: InstanceManifest = serde_json::from_value(manifest()).unwrap();
    let a = ProjectZomboid::new();
    let t = a.backups().unwrap().targets(&m);
    assert_eq!(t[0].id, "world");
    assert!(t[0].include.contains(&PathBuf::from("data/Saves/Multiplayer/ugsm")));
    assert!(t[0].include.contains(&PathBuf::from("data/db/ugsm.db")));
    assert_eq!(t[1].id, "server");
    assert!(t[1].before_changes);
    assert_eq!(t[1].include, vec![PathBuf::from("data")]);
    assert!(t[1].exclude.contains(&PathBuf::from("data/Logs")));
    assert!(
        !t[1].include.iter().any(|p| p.starts_with("server")),
        "game files are reinstallable"
    );

    let d = a.diagnostics().unwrap();
    let ports = d.ports(&m, &fx.root);
    assert_eq!(
        ports.iter().map(|p| (p.port, p.udp)).collect::<Vec<_>>(),
        vec![(16261, true), (16262, true)]
    );
    assert_eq!(ports[0].setting.as_ref().unwrap().key, "DefaultPort");
    let req = d.required_paths(&m);
    assert!(
        req.iter()
            .any(|r| r.path == Path::new("server/projectzomboid.jar") && !r.creatable)
    );

    write(
        &fx.root.join("data/server-console.txt"),
        "LOG  : General      f:0 st:1> java.lang.OutOfMemoryError: Java heap space\n",
    );
    let f = d.extra_checks(&m, &fx.root);
    let codes: Vec<&str> = f.iter().map(|x| x.code.as_str()).collect();
    assert!(codes.contains(&"pz.crash_out_of_memory"), "{codes:?}");
    assert!(codes.contains(&"pz.mods.java_mod_client_manual"), "{codes:?}");
    assert!(
        !codes
            .iter()
            .any(|c| c.contains("missing_game_jar") || c.contains("port_busy")),
        "core does those"
    );
    assert!(codes.iter().all(|c| c.starts_with("pz.")));
}
