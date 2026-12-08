//! Checks against a real Project Zomboid install, read-only.
//!
//! Skipped unless `PZ_REAL_DATA` (a copy of a `Zomboid` data folder) and/or `PZ_REAL_INSTALL`
//! (a copy of a game/server install folder) are set. Real user files are never committed to the
//! repository; run locally with e.g.
//! `PZ_REAL_DATA=/copy/of/Zomboid PZ_REAL_SERVER=servertest1 cargo test --test real_install -- --nocapture`

use game_project_zomboid::{ini::IniDocument, launch, mods, paths, sandbox::SandboxDocument, vdf, version::PzVersion};
use std::path::PathBuf;

fn env_path(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).map(PathBuf::from).filter(|p| p.exists())
}

#[test]
fn real_data_folder() {
    let Some(root) = env_path("PZ_REAL_DATA") else {
        eprintln!("PZ_REAL_DATA not set, skipping");
        return;
    };
    let name = std::env::var("PZ_REAL_SERVER").unwrap_or_else(|_| "servertest".into());
    let data = paths::DataLayout::new(&root, paths::ServerName::new(&name).unwrap());
    let version = std::fs::read_to_string(data.version_file())
        .ok()
        .and_then(|t| PzVersion::from_version_file(&t));
    eprintln!("version: {version:?}");

    let ini_text = std::fs::read_to_string(data.ini()).unwrap();
    let ini = IniDocument::parse(&ini_text);
    assert_eq!(ini.render(), ini_text, "ini must round-trip byte-exact");
    let (set, bad) = mods::ModSet::from_ini(&ini);
    assert!(bad.is_empty(), "bad workshop ids: {bad:?}");
    eprintln!(
        "workshop items: {}, mods: {}, maps: {:?}",
        set.workshop_items.len(),
        set.mods.len(),
        set.maps
    );
    let plan = set.plan_write(&ini, version).unwrap();
    assert!(
        plan.is_empty(),
        "re-writing the same mod set must be a no-op: {:?}",
        plan.changes
    );
    eprintln!("ini keys: {}, duplicates: {:?}", ini.keys().count(), ini.duplicate_keys());
    for (k, v) in ini.entries() {
        if let Err(e) = game_project_zomboid::schema::validate(&k, &v) {
            eprintln!("schema mismatch: {k}={v} ({e})");
        }
    }

    if let Ok(sb_text) = std::fs::read_to_string(data.sandbox_vars()) {
        let sb = SandboxDocument::parse(&sb_text).expect("SandboxVars must parse");
        let (changes, out) = sb.plan_set(&[]).unwrap();
        assert!(changes.is_empty());
        assert_eq!(out, sb_text, "SandboxVars must round-trip byte-exact");
        eprintln!("sandbox options: {}", sb.paths().count());
    }
}

#[test]
fn real_install_folder() {
    let Some(root) = env_path("PZ_REAL_INSTALL") else {
        eprintln!("PZ_REAL_INSTALL not set, skipping");
        return;
    };
    let install = paths::InstallLayout::new(&root);
    if let Ok(bat) = std::fs::read_to_string(install.start_bat()) {
        let t = launch::template_from_bat(&bat).expect("server bat must parse");
        eprintln!("jvm template: {t:?}");
    }
    if let Ok(acf) = std::fs::read_to_string(install.workshop_acf()) {
        let items = vdf::workshop_items_from_acf(&acf).unwrap();
        assert!(!items.is_empty());
        eprintln!("acf items: {}", items.len());
    }
    let version = std::env::var("PZ_REAL_VERSION").ok().and_then(|v| PzVersion::parse(&v));
    let cat = mods::ModCatalog::scan(&install.workshop_content(), &[], version);
    eprintln!("mods on disk: {}, broken: {:?}", cat.mods.len(), cat.broken);
    for m in &cat.mods {
        eprintln!(
            "  {} [{:?}] delivery={:?} require={:?} maps={:?}",
            m.info.id, m.origin, m.client_delivery, m.info.require, m.maps
        );
    }
}

/// Copy the parts of a Workshop folder the adapter reads (`mod.info`, map folder names, Lua scope
/// folders) into `dst`. Only reads `src`.
fn skeleton_copy(src: &std::path::Path, dst: &std::path::Path, depth: usize) -> usize {
    let mut n = 0;
    let Ok(rd) = std::fs::read_dir(src) else { return 0 };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name();
        let to = dst.join(&name);
        if p.is_dir() {
            if depth > 12 {
                continue;
            }
            let parent = src.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            // Directories under media/maps and media/lua are needed by name only.
            if parent == "maps" || parent == "lua" {
                std::fs::create_dir_all(&to).unwrap();
                continue;
            }
            n += skeleton_copy(&p, &to, depth + 1);
        } else if name == "mod.info" {
            std::fs::create_dir_all(dst).unwrap();
            std::fs::copy(&p, &to).unwrap();
            n += 1;
        }
    }
    n
}

/// The core glue (ModPlatform, diagnostics, backup targets) on a copy of a real server:
/// `PZ_REAL_DATA` = Zomboid data folder (only `Server/<name>.ini` and `version.txt` are read),
/// `PZ_REAL_SERVER` = server name, `PZ_REAL_STEAM` = Steam library root holding
/// `steamapps/workshop/content/108600`. Everything is copied into a temp folder first; the
/// real folders are only read.
#[test]
fn real_server_through_core() {
    use game_project_zomboid::ProjectZomboid;
    use ugsm_core::adapter::{GameAdapter, ModContext};
    use ugsm_core::mods::model::{FileOp, ModChange};

    let (Some(data_src), Some(steam)) = (env_path("PZ_REAL_DATA"), env_path("PZ_REAL_STEAM")) else {
        eprintln!("PZ_REAL_DATA / PZ_REAL_STEAM not set, skipping");
        return;
    };
    let name = std::env::var("PZ_REAL_SERVER").unwrap_or_else(|_| "servertest".into());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("inst");
    let ini_src = data_src.join("Server").join(format!("{name}.ini"));
    let ini_text = std::fs::read_to_string(&ini_src).unwrap();
    std::fs::create_dir_all(root.join("data/Server")).unwrap();
    std::fs::write(root.join(format!("data/Server/{name}.ini")), &ini_text).unwrap();
    if let Ok(v) = std::fs::read_to_string(data_src.join("version.txt")) {
        std::fs::write(root.join("data/version.txt"), v).unwrap();
    }
    let ws_src = steam.join("steamapps/workshop");
    let ws_dst = root.join("server/steamapps/workshop");
    let copied = skeleton_copy(&ws_src.join("content/108600"), &ws_dst.join("content/108600"), 0);
    let _ = std::fs::copy(ws_src.join("appworkshop_108600.acf"), ws_dst.join("appworkshop_108600.acf"));
    eprintln!("copied mod.info files: {copied}");

    let manifest: ugsm_core::instance::InstanceManifest = serde_json::from_value(serde_json::json!({
        "schema_version": 1, "id": "real", "game_id": "project-zomboid", "name": "real", "created_at": "now",
        "project_zomboid": {"server_name": name}
    }))
    .unwrap();
    let ctx = ModContext {
        instance_root: root.clone(),
        manifest: manifest.clone(),
        cache_dir: tmp.path().join("cache"),
    };
    let pz = ProjectZomboid::new();
    let platform = pz.mods().unwrap();
    let t0 = std::time::Instant::now();
    let installed = platform.installed(&ctx).unwrap();
    let enabled: Vec<_> = installed.iter().filter(|m| m.enabled).collect();
    eprintln!(
        "installed(): {} mods ({} enabled) in {:?}",
        installed.len(),
        enabled.len(),
        t0.elapsed()
    );
    let manual: Vec<&str> = enabled
        .iter()
        .filter(|m| m.client_delivery == ugsm_core::mods::model::ClientDelivery::Manual)
        .map(|m| m.display_name.as_str())
        .collect();
    eprintln!("players install by hand: {manual:?}");
    let unknown: Vec<&str> = enabled
        .iter()
        .filter(|m| !m.r#ref.project.contains('/') && m.r#ref.source.as_str() == "steam-workshop")
        .map(|m| m.r#ref.project.as_str())
        .collect();
    eprintln!("enabled Mod IDs without a downloaded item: {unknown:?}");

    // Same order back = no change.
    let order: Vec<_> = enabled.iter().map(|m| m.r#ref.key()).collect();
    let p = platform.plan_load_order(&ctx, &installed, &order);
    match &p {
        Ok(p) => {
            assert!(p.ops.is_empty(), "same order must not write: {:?}", p.ops.len());
            let mut codes: Vec<&str> = p.issues.iter().map(|i| i.code.as_str()).collect();
            codes.sort();
            codes.dedup();
            eprintln!("pz issues on the real set: {codes:?}");
        }
        Err(e) => eprintln!("plan_load_order refused (duplicates in Mods=?): {e}"),
    }

    // Turning the last enabled mod off touches only the Mods= line (and maybe Map=).
    if let Some(last) = enabled.last() {
        let p = platform
            .plan(
                &ctx,
                &installed,
                &[ModChange::SetEnabled {
                    key: last.r#ref.key(),
                    enabled: false,
                }],
            )
            .unwrap();
        let FileOp::WriteText { contents, .. } = &p.ops[0] else {
            panic!("{:?}", p.ops)
        };
        let before: Vec<&str> = ini_text.lines().collect();
        let after: Vec<&str> = contents.lines().collect();
        assert_eq!(before.len(), after.len(), "no lines added or removed");
        let changed: Vec<&str> = before
            .iter()
            .zip(&after)
            .filter(|(a, b)| a != b)
            .map(|(a, _)| a.split('=').next().unwrap_or(""))
            .collect();
        eprintln!("disable {:?} changes keys: {changed:?}", last.display_name);
        assert!(changed.iter().all(|k| *k == "Mods" || *k == "Map"), "{changed:?}");
        assert_eq!(ini_text.contains("\r\n"), contents.contains("\r\n"), "line endings kept");
    }
    assert_eq!(std::fs::read_to_string(&ini_src).unwrap(), ini_text, "real ini untouched");

    let diag = pz.diagnostics().unwrap();
    let f = diag.extra_checks(&manifest, &root);
    let mut codes: Vec<String> = f.iter().map(|x| format!("{:?}:{}", x.severity, x.code)).collect();
    codes.sort();
    codes.dedup();
    eprintln!("diagnostics: {codes:?}");
    eprintln!(
        "ports: {:?}",
        diag.ports(&manifest, &root).iter().map(|p| p.port).collect::<Vec<_>>()
    );
    eprintln!(
        "backup targets: {:?}",
        pz.backups()
            .unwrap()
            .targets(&manifest)
            .iter()
            .map(|t| &t.id)
            .collect::<Vec<_>>()
    );
}
