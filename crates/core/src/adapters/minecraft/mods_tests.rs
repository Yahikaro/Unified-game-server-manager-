//! Minecraft mods on recorded Modrinth responses (`mods/modrinth/fixtures`).
//! The jar bytes behind download URLs are synthetic, so the recorded file
//! hashes are replaced with the hashes of those bytes; everything else
//! (projects, versions, dependencies, loaders, sides) is as Modrinth sent it.

use super::*;
use crate::instance::InstanceManifest;
use crate::mods::modrinth::tests as fx;
use crate::mods::transaction::{self, TxOptions};
use crate::net::fake::FakeFetcher;
use sha2::Digest;
use std::io::Write;

const API: &str = "https://api.modrinth.com/v2";

fn versions_url(project: &str, loaders: &[&str]) -> String {
    format!(
        "{API}/project/{project}/version?loaders={}&game_versions=%5B%221.21.1%22%5D",
        modrinth::encode_component(&serde_json::to_string(loaders).unwrap())
    )
}

/// Recorded version list with file hashes swapped for those of synthetic bytes.
fn with_synthetic_files(json: &str, fetcher: FakeFetcher) -> (String, FakeFetcher) {
    let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
    let mut fetcher = fetcher;
    let list = if v.is_array() {
        v.as_array_mut().unwrap().clone()
    } else {
        vec![v.clone()]
    };
    let mut out = Vec::new();
    for mut ver in list {
        for f in ver["files"].as_array_mut().unwrap() {
            let body = format!("synthetic {}", f["filename"].as_str().unwrap()).into_bytes();
            f["hashes"]["sha1"] = hex::encode(sha1::Sha1::digest(&body)).into();
            f["hashes"]["sha512"] = hex::encode(sha2::Sha512::digest(&body)).into();
            f["size"] = body.len().into();
            fetcher = fetcher.with(f["url"].as_str().unwrap(), body);
        }
        out.push(ver);
    }
    if v.is_array() {
        v = serde_json::Value::Array(out);
    } else {
        v = out.remove(0);
    }
    (v.to_string(), fetcher)
}

/// Fake Modrinth with Chunky + Fabric API for Fabric 1.21.1.
fn fabric_modrinth() -> FakeFetcher {
    let f = FakeFetcher::default()
        .with(&format!("{API}/project/chunky"), fx::PROJECT_CHUNKY)
        .with(&format!("{API}/project/fALzjamp"), fx::PROJECT_CHUNKY)
        .with(&format!("{API}/project/P7dR8mSH"), fx::PROJECT_FABRIC_API);
    let (chunky, f) = with_synthetic_files(fx::VERSIONS_CHUNKY_FABRIC, f);
    let (api, f) = with_synthetic_files(fx::VERSIONS_FABRIC_API_FABRIC, f);
    f.with(&versions_url("fALzjamp", &["fabric"]), chunky)
        .with(&versions_url("P7dR8mSH", &["fabric"]), api)
}

fn ctx(root: &Path, loader: Option<&str>) -> ModContext {
    let mut m = serde_json::json!({
        "schema_version": 1, "id": "s1", "game_id": "minecraft-java", "name": "S", "created_at": "now",
        "version": {"game": "1.21.1"}
    });
    if let Some(l) = loader {
        m["version"]["loader"] = serde_json::json!({"kind": l, "version": "x"});
    }
    let manifest: InstanceManifest = serde_json::from_value(m).unwrap();
    ModContext {
        instance_root: root.to_path_buf(),
        manifest,
        cache_dir: root.parent().unwrap().join("cache"),
    }
}

fn setup(loader: Option<&str>, fetcher: FakeFetcher) -> (tempfile::TempDir, ModContext, MinecraftMods, Arc<FakeFetcher>) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("srv");
    std::fs::create_dir_all(&root).unwrap();
    let c = ctx(&root, loader);
    let fetcher = Arc::new(fetcher);
    let p = MinecraftMods::with_client(Arc::new(Modrinth::new(fetcher.clone())));
    (d, c, p, fetcher)
}

fn install(project: &str, version: Option<&str>) -> ModChange {
    ModChange::Install {
        r#ref: ModRef {
            source: modrinth::source_id(),
            project: project.into(),
            version: version.map(str::to_owned),
        },
    }
}

fn apply(c: &ModContext, plan: &ApplyPlan) {
    let opts = TxOptions {
        backup_root: c.instance_root.parent().unwrap().join("backups"),
        fail_after_ops: None,
    };
    transaction::apply(&c.instance_root, &plan.ops, &opts).unwrap();
}

fn puts(plan: &ApplyPlan) -> Vec<&str> {
    plan.ops
        .iter()
        .filter_map(|o| match o {
            FileOp::Put { to, .. } => Some(to.as_str()),
            _ => None,
        })
        .collect()
}

fn has_issue(plan: &ApplyPlan, code: &str) -> bool {
    plan.issues.iter().any(|i| i.code == code)
}

fn write_jar(path: &Path, entries: &[(&str, &str)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        for (name, body) in entries {
            w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap();
    }
    let bytes = buf.into_inner();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, &bytes).unwrap();
    bytes
}

#[test]
fn fabric_install_pulls_required_dependency_and_touches_nothing() {
    let (_d, c, p, _) = setup(Some("fabric"), fabric_modrinth());
    let plan = p.plan(&c, &[], &[install("chunky", None)]).unwrap();
    assert_eq!(
        puts(&plan),
        ["mods/Chunky-Fabric-1.4.23.jar", "mods/fabric-api-0.116.19+1.21.1.jar"]
    );
    assert!(matches!(plan.ops.last(), Some(FileOp::WriteText { path, .. }) if path == "mods/.ugsm-modrinth.json"));
    assert!(has_issue(&plan, "dependency_added"));
    assert!(!plan.is_blocked());
    assert!(!c.instance_root.join("mods").exists(), "planning must not change the server");
    let chunky = plan.result.iter().find(|m| m.display_name == "Chunky").unwrap();
    assert_eq!(chunky.r#ref.project, "fALzjamp", "slug resolved to the project id");
    assert_eq!(chunky.r#ref.version.as_deref(), Some("RVFHfo1D"));
    assert_eq!(chunky.side, Side::Server);
    assert_eq!(chunky.client_delivery, ClientDelivery::NotNeeded);
    assert_eq!(chunky.deps[0].target.project, "P7dR8mSH");
}

#[test]
fn installed_after_apply_then_disable_and_remove() {
    let (_d, c, p, fetcher) = setup(Some("fabric"), fabric_modrinth());
    let plan = p.plan(&c, &[], &[install("chunky", None)]).unwrap();
    apply(&c, &plan);
    let mods = p.installed(&c).unwrap();
    assert_eq!(mods.len(), 2);
    assert!(mods.iter().all(|m| m.r#ref.source.as_str() == "modrinth" && m.enabled));
    let api = mods.iter().find(|m| m.r#ref.project == "P7dR8mSH").unwrap();
    assert_eq!(api.version_label.as_deref(), Some("0.116.19+1.21.1"));

    // Turning off and removing work offline.
    let calls = fetcher.hits.lock().unwrap().len();
    let key = mods.iter().find(|m| m.r#ref.project == "fALzjamp").unwrap().r#ref.key();
    let off = p
        .plan(
            &c,
            &mods,
            &[ModChange::SetEnabled {
                key: key.clone(),
                enabled: false,
            }],
        )
        .unwrap();
    assert_eq!(
        off.ops,
        [FileOp::Rename {
            from: "mods/Chunky-Fabric-1.4.23.jar".into(),
            to: "mods/Chunky-Fabric-1.4.23.jar.disabled".into()
        }]
    );
    apply(&c, &off);
    let mods = p.installed(&c).unwrap();
    let chunky = mods.iter().find(|m| m.r#ref.key() == key).unwrap();
    assert!(!chunky.enabled, "still recognised as the Modrinth mod while disabled");

    let rm = p.plan(&c, &mods, &[ModChange::Remove { key: key.clone() }]).unwrap();
    assert!(matches!(&rm.ops[0], FileOp::Remove { path } if path == "mods/Chunky-Fabric-1.4.23.jar.disabled"));
    let FileOp::WriteText { contents, .. } = rm.ops.last().unwrap() else {
        panic!("index rewritten")
    };
    assert!(!contents.contains("fALzjamp") && contents.contains("P7dR8mSH"));
    apply(&c, &rm);
    assert_eq!(p.installed(&c).unwrap().len(), 1);
    assert_eq!(fetcher.hits.lock().unwrap().len(), calls, "no network for disable/remove");
}

#[test]
fn paper_installs_plugins_into_plugins_folder() {
    let f = FakeFetcher::default().with(&format!("{API}/project/chunky"), fx::PROJECT_CHUNKY);
    let (versions, f) = with_synthetic_files(fx::VERSIONS_CHUNKY_PAPER, f);
    let f = f.with(fx::chunky_paper_versions_url(), versions);
    let (_d, c, p, _) = setup(Some("paper"), f);
    let plan = p.plan(&c, &[], &[install("chunky", None)]).unwrap();
    assert_eq!(puts(&plan), ["plugins/Chunky-Bukkit-1.4.40.jar"]);
    // Version environment is "unknown", but a Paper plugin only runs on the server.
    assert_eq!(plan.result[0].side, Side::Server);
    apply(&c, &plan);
    assert_eq!(p.installed(&c).unwrap()[0].r#ref.version.as_deref(), Some("P3y2MXnd"));
}

#[test]
fn neoforge_uses_neoforge_builds() {
    let f = FakeFetcher::default().with(&format!("{API}/project/chunky"), fx::PROJECT_CHUNKY);
    let (versions, f) = with_synthetic_files(fx::VERSIONS_CHUNKY_NEOFORGE, f);
    let f = f.with(&versions_url("fALzjamp", &["neoforge"]), versions);
    let (_d, c, p, _) = setup(Some("neoforge"), f);
    let plan = p.plan(&c, &[], &[install("chunky", None)]).unwrap();
    assert_eq!(puts(&plan), ["mods/Chunky-NeoForge-1.4.23.jar"]);
}

#[test]
fn vanilla_has_no_mods() {
    let (_d, c, p, _) = setup(None, FakeFetcher::default());
    assert!(p.installed(&c).unwrap().is_empty());
    for r in [
        p.plan(&c, &[], &[install("chunky", None)]).map(|_| ()),
        p.search(&c, &ModSearch::default()).map(|_| ()),
    ] {
        assert!(
            matches!(
                r,
                Err(Error::Mods {
                    code: "mods_no_loader",
                    ..
                })
            ),
            "{r:?}"
        );
    }
}

#[test]
fn dependency_installed_by_hand_is_not_installed_again() {
    let (_d, c, _, _) = setup(Some("fabric"), FakeFetcher::default());
    let bytes = write_jar(
        &c.instance_root.join("mods/fabric-api-manual.jar"),
        &[(
            "fabric.mod.json",
            r#"{"id":"fabric-api","name":"Fabric API","version":"0.116.19+1.21.1"}"#,
        )],
    );
    let sha1 = hex::encode(sha1::Sha1::digest(&bytes));
    let api_version = serde_json::from_str::<serde_json::Value>(fx::VERSIONS_FABRIC_API_FABRIC).unwrap()[0].to_string();
    let f = fabric_modrinth().with(&format!("{API}/version_file/{sha1}?algorithm=sha1"), api_version);
    let p = MinecraftMods::with_client(Arc::new(Modrinth::new(Arc::new(f))));
    let installed = p.installed(&c).unwrap();
    assert_eq!(installed[0].r#ref.source.as_str(), "local");
    assert_eq!(installed[0].display_name, "Fabric API");
    let plan = p.plan(&c, &installed, &[install("chunky", None)]).unwrap();
    assert_eq!(puts(&plan), ["mods/Chunky-Fabric-1.4.23.jar"]);
    assert!(!has_issue(&plan, "dependency_added"));
}

#[test]
fn pinned_version_for_another_loader_is_replaced_with_a_warning() {
    let neo = serde_json::from_str::<serde_json::Value>(fx::VERSIONS_CHUNKY_NEOFORGE).unwrap()[0].to_string();
    let f = fabric_modrinth().with(&format!("{API}/version/LuFhm4eU"), neo);
    let (_d, c, p, _) = setup(Some("fabric"), f);
    // A collection made on a NeoForge server, applied to a Fabric one.
    let plan = p.plan(&c, &[], &[install("fALzjamp", Some("LuFhm4eU"))]).unwrap();
    assert_eq!(puts(&plan)[0], "mods/Chunky-Fabric-1.4.23.jar");
    let w = plan.issues.iter().find(|i| i.code == "version_replaced").unwrap();
    assert_eq!(w.level, WarningLevel::Warning);
    assert_eq!(w.params["used"], "1.4.23");
}

#[test]
fn nothing_compatible_blocks_the_plan() {
    // Sodium has no Paper builds; the empty list stands in for that answer.
    let f = FakeFetcher::default()
        .with(&format!("{API}/project/sodium"), fx::PROJECT_SODIUM)
        .with(&versions_url("AANobbMI", &["paper", "spigot", "bukkit"]), "[]");
    let (_d, c, p, _) = setup(Some("paper"), f);
    let plan = p.plan(&c, &[], &[install("sodium", None)]).unwrap();
    assert!(plan.ops.is_empty());
    assert!(plan.is_blocked());
    assert!(has_issue(&plan, "no_compatible_version"));
}

#[test]
fn update_replaces_the_jar_and_keeps_it_tracked() {
    let (_d, c, p, _) = setup(Some("fabric"), fabric_modrinth());
    // An older Chunky installed earlier by UGSM (recorded version id dPliWter).
    let old = c.instance_root.join("mods/Chunky-1.4.16.jar");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, b"old jar").unwrap();
    let index = Index {
        mods: vec![IndexEntry {
            file: "Chunky-1.4.16.jar".into(),
            size: 7,
            project_id: "fALzjamp".into(),
            version_id: "dPliWter".into(),
            title: "Chunky".into(),
            version_number: "1.4.16".into(),
            side: SideEvidence::default(),
            deps: vec![],
        }],
    };
    std::fs::write(
        c.instance_root.join("mods").join(INDEX_FILE),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();
    let installed = p.installed(&c).unwrap();
    assert_eq!(installed[0].version_label.as_deref(), Some("1.4.16"));

    let ups = p.versions(&c, &installed[0].r#ref.key()).unwrap();
    let u = crate::mods::version::update_for(&installed[0], &ups, &c.target(), false).unwrap();
    assert_eq!(u.latest.version_label, "1.4.23");

    let plan = p
        .plan(
            &c,
            &installed,
            &[ModChange::Update {
                key: installed[0].r#ref.key(),
                to: None,
            }],
        )
        .unwrap();
    assert!(matches!(&plan.ops[0], FileOp::Remove { path } if path == "mods/Chunky-1.4.16.jar"));
    assert_eq!(
        puts(&plan),
        ["mods/Chunky-Fabric-1.4.23.jar", "mods/fabric-api-0.116.19+1.21.1.jar"]
    );
    apply(&c, &plan);
    let now = p.installed(&c).unwrap();
    let chunky = now.iter().find(|m| m.r#ref.project == "fALzjamp").unwrap();
    assert_eq!(chunky.r#ref.version.as_deref(), Some("RVFHfo1D"));
    assert!(!c.instance_root.join("mods/Chunky-1.4.16.jar").exists());
}

#[test]
fn search_is_filtered_to_the_server_and_classifies_sides() {
    let url = "https://api.modrinth.com/v2/search?query=chunky&facets=%5B%5B%22project_type%3Amod%22%5D%2C%5B%22categories%3Afabric%22%5D%2C%5B%22versions%3A1.21.1%22%5D%2C%5B%22server_side!%3Dunsupported%22%5D%5D&limit=20&offset=0";
    let (_d, c, p, _) = setup(Some("fabric"), FakeFetcher::default().with(url, fx::SEARCH_FABRIC_CHUNKY));
    let page = p
        .search(
            &c,
            &ModSearch {
                query: " chunky ".into(),
                offset: 0,
                limit: 0,
            },
        )
        .unwrap();
    assert_eq!(page.total, 5);
    assert_eq!(page.hits[0].r#ref.project, "fALzjamp");
    assert!(page.hits.iter().all(|h| h.side == Side::Server));
}

#[test]
fn jars_found_on_disk_use_their_own_metadata_only() {
    let (_d, c, p, _) = setup(Some("fabric"), FakeFetcher::default());
    let mods = c.instance_root.join("mods");
    write_jar(
        &mods.join("zoom.jar"),
        &[(
            "fabric.mod.json",
            r#"{"id":"zoom","name":"Zoom","version":"1.0","environment":"client"}"#,
        )],
    );
    write_jar(
        &mods.join("any.jar"),
        &[(
            "fabric.mod.json",
            r#"{"id":"any","name":"Any","version":"2.0","environment":"*"}"#,
        )],
    );
    write_jar(
        &mods.join("neo.jar.disabled"),
        &[(
            "META-INF/neoforge.mods.toml",
            "[[mods]]\nmodId=\"neo\"\nversion=\"${file.jarVersion}\"\ndisplayName=\"Neo Mod\"\n",
        )],
    );
    std::fs::write(mods.join("readme.txt"), "not a mod").unwrap();
    let got = p.installed(&c).unwrap();
    let by = |n: &str| got.iter().find(|m| m.display_name == n).unwrap();
    assert_eq!(got.len(), 3);
    assert_eq!(by("Zoom").side, Side::Client);
    assert_eq!(by("Any").side, Side::Unknown, "\"*\" says nothing about who needs it");
    let neo = by("Neo Mod");
    assert!(!neo.enabled);
    assert_eq!(neo.version_label, None, "unexpanded placeholder is not a version");
    assert_eq!(neo.r#ref.project, "neo.jar");

    let (_d2, c2, p2, _) = setup(Some("paper"), FakeFetcher::default());
    write_jar(
        &c2.instance_root.join("plugins/ess.jar"),
        &[("plugin.yml", "name: Essentials\nversion: '2.21'\nmain: x\n")],
    );
    let got = p2.installed(&c2).unwrap();
    assert_eq!(got[0].display_name, "Essentials");
    assert_eq!(got[0].version_label.as_deref(), Some("2.21"));
    assert_eq!(got[0].side, Side::Server);
}

#[test]
fn loader_comes_from_manifest_or_flavor() {
    let d = tempfile::tempdir().unwrap();
    let mut c = ctx(d.path(), None);
    assert_eq!(McLoader::of(&c), None);
    c.manifest.extra.insert(
        "minecraft".into(),
        serde_json::json!({"flavor": "fabric", "java_major": 21, "jar": "server.jar"}),
    );
    assert_eq!(McLoader::of(&c), Some(McLoader::Fabric));
}
