//! Checks against a real Project Zomboid install, read-only.
//!
//! Skipped unless `PZ_REAL_DATA` (a copy of a `Zomboid` data folder) and/or `PZ_REAL_INSTALL`
//! (a copy of a game/server install folder) are set. Real user files are never committed to the
//! repository; run locally with e.g.
//! `PZ_REAL_DATA=/copy/of/Zomboid PZ_REAL_SERVER=servertest1 cargo test --test real_install -- --nocapture`

use game_project_zomboid::{
    ini::IniDocument, launch, mods, paths, sandbox::SandboxDocument, vdf, version::PzVersion,
};
use std::path::PathBuf;

fn env_path(k: &str) -> Option<PathBuf> {
    std::env::var_os(k)
        .map(PathBuf::from)
        .filter(|p| p.exists())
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
    eprintln!(
        "ini keys: {}, duplicates: {:?}",
        ini.keys().count(),
        ini.duplicate_keys()
    );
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
    let version = std::env::var("PZ_REAL_VERSION")
        .ok()
        .and_then(|v| PzVersion::parse(&v));
    let cat = mods::ModCatalog::scan(&install.workshop_content(), &[], version);
    eprintln!("mods on disk: {}, broken: {:?}", cat.mods.len(), cat.broken);
    for m in &cat.mods {
        eprintln!(
            "  {} [{:?}] delivery={:?} require={:?} maps={:?}",
            m.info.id, m.origin, m.client_delivery, m.info.require, m.maps
        );
    }
}
