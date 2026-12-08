use super::declarative::DeclarativeAdapter;
use super::package::*;
use super::store::*;
use super::*;
use crate::adapter::install::InstallStep;
use crate::adapter::lifecycle::{LaunchContext, Readiness, StopStrategy};
use crate::adapter::{Capabilities, GameAdapter, capabilities_of};
use crate::instance::InstanceManifest;
use crate::net::fake::FakeFetcher;
use serde_json::json;

pub const TERRARIA_PACKAGE: &str = include_str!("../../../../catalog/packages/terraria/1.0.1.json");

/// Glyph names `ui/src/components/GameGlyph.svelte` draws. Keep in sync.
pub const GLYPHS: &[&str] = &[
    "cube",
    "axe",
    "skull",
    "tree",
    "paw",
    "gear",
    "ghost",
    "crosshair",
    "flame",
    "pickaxe",
    "mask",
    "sword",
    "rocket",
    "planet",
    "anchor",
    "wheel",
    "truck",
    "flask",
    "shield",
    "leaf",
];

fn terraria() -> GamePackage {
    GamePackage::parse(TERRARIA_PACKAGE.as_bytes()).unwrap()
}

fn manifest() -> InstanceManifest {
    serde_json::from_value(json!({
        "schema_version": 1, "id": "s1", "game_id": "terraria", "name": "T", "created_at": "now"
    }))
    .unwrap()
}

#[test]
fn bundled_catalog_is_valid_and_lists_many_games() {
    let c = Catalog::bundled();
    assert!(c.games.len() >= 40, "the library shows a wide catalog");
    for id in ["minecraft-java", "valheim", "project-zomboid", "terraria"] {
        assert!(c.game(id).is_some(), "{id} is in the catalog");
    }
    for g in &c.games {
        assert!(GLYPHS.contains(&g.glyph.as_str()), "{}: unknown glyph {}", g.id, g.glyph);
    }
}

/// Packages are pinned by hash in the catalog. Editing a published package
/// file breaks every app that has the old hash, so a change needs a new
/// version file; this test catches edits.
#[test]
fn bundled_package_hashes_match_repository_files() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    const PREFIX: &str = "https://raw.githubusercontent.com/Yahikaro/Unified-game-server-manager-/main/";
    for g in Catalog::bundled().games {
        let Support::Package(p) = g.support else { continue };
        let rel = p.url.strip_prefix(PREFIX).expect("packages are served from this repository");
        let bytes = std::fs::read(repo.join(rel)).unwrap();
        let sha = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&bytes));
        assert_eq!(sha, p.sha256, "{rel}: sha256 in catalog.json is stale");
        assert_eq!(bytes.len() as u64, p.size, "{rel}: size in catalog.json is stale");
        let pkg = GamePackage::parse(&bytes).unwrap();
        assert_eq!((pkg.id.as_str(), pkg.version.as_str()), (g.id.as_str(), p.version.as_str()));
        let mut oses: Vec<Os> = pkg.platforms.keys().copied().collect();
        oses.sort();
        let mut listed = p.platforms.clone();
        listed.sort();
        assert_eq!(oses, listed, "{rel}: platforms in catalog.json differ from the package");
    }
}

#[test]
fn catalog_validation_rejects_bad_entries() {
    let mut c = Catalog::bundled();
    c.games.push(c.games[0].clone());
    assert!(matches!(c.validate(), Err(CatalogError::Entry { reason, .. }) if reason == "duplicate id"));

    let mut c = Catalog::bundled();
    if let Some(Support::Package(p)) = c
        .games
        .iter_mut()
        .map(|g| &mut g.support)
        .find(|s| matches!(s, Support::Package(_)))
    {
        p.url = "http://example.com/p.json".into();
    }
    assert!(c.validate().is_err(), "plain http is refused");
    assert!(matches!(
        Catalog::parse(br#"{"schema":2,"sequence":1,"games":[]}"#),
        Err(CatalogError::Schema(2))
    ));
}

#[test]
fn versions_compare_numerically() {
    assert!(version_cmp("1.10.0", "1.9.9").is_gt());
    assert!(version_cmp("1.0", "1.0.0").is_eq());
    assert!(version_cmp("0.1.0", "0.2.0").is_lt());
    assert!(parse_version("1.x").is_none());
}

#[test]
fn tile_states_are_honest() {
    let c = Catalog::bundled();
    let builtin = vec!["minecraft-java".to_string()];
    let none = std::collections::BTreeMap::new();
    let ctx = |installed, os, app| TileContext {
        builtin: &builtin,
        installed,
        os,
        app_version: app,
    };
    let state = |tiles: &[LibraryTile], id: &str| tiles.iter().find(|t| t.id == id).unwrap().state;

    let t = tiles(&c, &[], &ctx(&none, Os::Windows, "0.1.0"));
    assert_eq!(state(&t, "minecraft-java"), TileState::Ready);
    // Valheim is listed as built-in, but this build does not have it: no fake button.
    assert_eq!(state(&t, "valheim"), TileState::Planned);
    assert_eq!(state(&t, "terraria"), TileState::Available);
    assert_eq!(state(&t, "palworld"), TileState::Planned);
    assert_eq!(
        t.iter().find(|x| x.id == "terraria").unwrap().download_size,
        Some(TERRARIA_PACKAGE.len() as u64)
    );

    assert_eq!(
        state(&tiles(&c, &[], &ctx(&none, Os::Linux, "0.1.0")), "terraria"),
        TileState::UnsupportedPlatform
    );
    assert_eq!(
        state(&tiles(&c, &[], &ctx(&none, Os::Windows, "0.0.9")), "terraria"),
        TileState::NeedsAppUpdate
    );

    let old: std::collections::BTreeMap<_, _> = [("terraria".to_string(), "0.9.0".to_string())].into();
    assert_eq!(
        state(&tiles(&c, &[], &ctx(&old, Os::Windows, "0.1.0")), "terraria"),
        TileState::UpdateAvailable
    );
    let cur: std::collections::BTreeMap<_, _> = [("terraria".to_string(), "1.0.1".to_string())].into();
    assert_eq!(
        state(&tiles(&c, &[], &ctx(&cur, Os::Windows, "0.1.0")), "terraria"),
        TileState::Installed
    );

    // An installed package the catalog no longer lists stays in the library.
    let gone: std::collections::BTreeMap<_, _> = [("old-game".to_string(), "1.0.0".to_string())].into();
    let extra = CatalogGame {
        id: "old-game".into(),
        title: LocalizedText {
            en: "Old".into(),
            ru: None,
        },
        accent: "#123456".into(),
        glyph: String::new(),
        tags: vec![],
        support: Support::Planned,
    };
    let t = tiles(&c, &[extra], &ctx(&gone, Os::Windows, "0.1.0"));
    assert_eq!(state(&t, "old-game"), TileState::Installed);
}

#[test]
fn package_validation_refuses_unsafe_packages() {
    let base: serde_json::Value = serde_json::from_str(TERRARIA_PACKAGE).unwrap();
    let check = |patch: &dyn Fn(&mut serde_json::Value), needle: &str| {
        let mut v = base.clone();
        patch(&mut v);
        let err = GamePackage::parse(v.to_string().as_bytes()).unwrap_err();
        assert!(err.0.contains(needle), "expected '{needle}' in '{}'", err.0);
    };
    check(
        &|v| v["platforms"]["windows"]["executable"] = json!("../../Windows/System32/cmd.exe"),
        "executable",
    );
    check(&|v| v["platforms"]["windows"]["executable"] = json!("C:/x.exe"), "executable");
    check(
        &|v| v["platforms"]["windows"]["install"][0]["url"] = json!("http://terraria.org/x.zip"),
        "https",
    );
    check(&|v| v["platforms"]["windows"]["install"][0]["sha256"] = json!(""), "sha256");
    check(
        &|v| v["platforms"]["windows"]["install"][1]["archive"] = json!("other.zip"),
        "not downloaded",
    );
    check(&|v| v["platforms"]["windows"]["args"][0] = json!("{env:PATH}"), "placeholder");
    check(&|v| v["config"]["files"][0]["path"] = json!("../evil.txt"), "unsafe path");
    check(&|v| v["console"]["stdin"] = json!(false), "stdin");
    check(&|v| v["schema"] = json!(2), "schema");
    // Unknown keys are refused rather than ignored: a newer schema must bump `schema`.
    check(&|v| v["run_script"] = json!("x.ps1"), "unknown field");
}

#[test]
fn declarative_adapter_plans_launches_and_edits_config() {
    let a = DeclarativeAdapter::for_os(terraria(), Os::Windows);
    let caps = capabilities_of(&a);
    assert!(caps.contains(Capabilities::INSTALL | Capabilities::CONFIG | Capabilities::CONSOLE_INPUT | Capabilities::VERSIONS));
    assert!(!caps.intersects(Capabilities::SAFE_SAVE | Capabilities::MODS | Capabilities::RCON));
    assert_eq!(a.descriptor().title_key, "games.terraria.title");
    assert_eq!(a.descriptor().limitations[0].key, "games.terraria.limitations.vanilla_only");

    let plan = a.installer().unwrap().plan(&crate::adapter::install::InstallRequest {
        version: None,
        instance_root: "/srv".into(),
    });
    let plan = plan.unwrap();
    assert!(matches!(&plan.steps[0], InstallStep::Download { sha256: Some(s), .. } if s.len() == 64));
    assert!(matches!(&plan.steps[1], InstallStep::ExtractLocal { subdir: Some(d), .. } if d.to_str() == Some("1461/Windows")));
    assert!(matches!(&plan.steps[2], InstallStep::WriteFile { path, .. } if path.to_str() == Some("ugsm-serverconfig.txt")));
    assert_eq!(plan.download_bytes, Some(57_392_309));

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let InstallStep::WriteFile { contents, .. } = &plan.steps[2] else {
        unreachable!()
    };
    std::fs::write(root.join("ugsm-serverconfig.txt"), contents).unwrap();

    let cfg = a.config().unwrap();
    let values = cfg.read(&manifest(), root).unwrap();
    assert_eq!(values["port"], json!(7777));
    assert_eq!(values["world_size"], json!("2"));
    assert_eq!(values["password"], json!(""));

    let change = cfg
        .plan_write(
            &manifest(),
            root,
            &[("port".to_string(), json!(7790)), ("motd".to_string(), json!("Привет: всем"))].into(),
        )
        .unwrap();
    assert_eq!(change.files.len(), 1);
    assert!(change.files[0].after.contains("port=7790\n") && change.files[0].after.contains("motd=Привет: всем\n"));
    assert!(
        change.files[0].after.starts_with("# Terraria server settings"),
        "comments survive"
    );
    // Values that would inject extra lines or break ranges are refused.
    assert!(
        cfg.plan_write(&manifest(), root, &[("motd".to_string(), json!("x\nmaxplayers=255"))].into())
            .is_err()
    );
    assert!(
        cfg.plan_write(&manifest(), root, &[("max_players".to_string(), json!(999))].into())
            .is_err()
    );
    assert!(
        cfg.plan_write(&manifest(), root, &[("world_size".to_string(), json!("9"))].into())
            .is_err()
    );

    let ctx = LaunchContext {
        instance_root: root.to_path_buf(),
        runtimes_dir: root.join("rt"),
    };
    let spec = a.lifecycle().launch_spec(&manifest(), &ctx).unwrap();
    assert_eq!(spec.program, root.join("TerrariaServer.exe"));
    assert_eq!(spec.args[..3], ["-config", "ugsm-serverconfig.txt", "-world"]);
    assert_eq!(spec.args[3], format!("{}/worlds/world.wld", root.display()));
    assert!(matches!(a.lifecycle().stop_strategy(&manifest()), StopStrategy::StdinCommand { command, .. } if command == "exit"));
    assert!(matches!(a.lifecycle().readiness(&manifest()), Readiness::OutputContains { text } if text == "Server started"));
    assert_eq!(
        a.console().unwrap().suggested_commands()[0].label_key,
        "games.terraria.commands.0"
    );

    // Every UI string the adapter refers to exists in both languages.
    let pkg = terraria();
    for lang in ["en", "ru"] {
        let s = &pkg.strings[lang];
        let mut keys = vec!["title".to_string()];
        keys.extend(pkg.limitations.iter().map(|l| format!("limitations.{l}")));
        keys.extend(pkg.config.fields.iter().map(|f| format!("fields.{}", f.id)));
        keys.extend((0..pkg.console.commands.len()).map(|i| format!("commands.{i}")));
        for f in &pkg.config.fields {
            if let crate::adapter::config::FieldKind::Choice { options } = &f.kind {
                keys.extend(options.iter().map(|o| format!("fields.{}_options.{o}", f.id)));
            }
        }
        for k in keys {
            assert!(s.contains_key(&k), "{lang}: missing {k}");
        }
    }
}

#[test]
fn package_without_this_os_cannot_install() {
    let a = DeclarativeAdapter::for_os(terraria(), Os::Linux);
    assert!(a.installer().is_none());
    let ctx = LaunchContext {
        instance_root: "/x".into(),
        runtimes_dir: "/rt".into(),
    };
    assert_eq!(
        a.lifecycle().launch_spec(&manifest(), &ctx).unwrap_err().code(),
        "install.not_available"
    );
}

fn terraria_entry() -> CatalogGame {
    Catalog::bundled().game("terraria").unwrap().clone()
}

const PKG_URL: &str =
    "https://raw.githubusercontent.com/Yahikaro/Unified-game-server-manager-/main/catalog/packages/terraria/1.0.1.json";

#[tokio::test]
async fn install_verifies_hash_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = CatalogStore::new(dir.path(), None);

    // Tampered package: refused, nothing saved.
    let evil = TERRARIA_PACKAGE.replace("TerrariaServer.exe", "TerrariaServer.bat");
    let f = FakeFetcher::default().with(PKG_URL, evil);
    let e = store.install(&f, &terraria_entry(), Os::Windows).await.unwrap_err();
    assert_eq!(e.code(), "catalog.checksum");
    assert!(store.installed().is_empty());

    // Not for this OS: refused before any download.
    let f = FakeFetcher::default().with(PKG_URL, TERRARIA_PACKAGE);
    assert_eq!(
        store.install(&f, &terraria_entry(), Os::Linux).await.unwrap_err().code(),
        "catalog.not_installable"
    );
    assert!(f.hits.lock().unwrap().is_empty());

    let pkg = store.install(&f, &terraria_entry(), Os::Windows).await.unwrap();
    assert_eq!(pkg.id, "terraria");
    assert_eq!(store.installed()["terraria"].version, "1.0.1");

    // Next start: loaded from disk, offline.
    let again = CatalogStore::new(dir.path(), None);
    assert_eq!(again.load_installed().len(), 1);

    // A package file edited on disk is skipped, not half-loaded.
    std::fs::write(dir.path().join("packages/terraria.json"), evil_bytes()).unwrap();
    assert!(again.load_installed().is_empty());

    again.remove("terraria").unwrap();
    assert!(again.installed().is_empty());
    assert!(!dir.path().join("packages/terraria.json").exists());
    again.remove("terraria").unwrap();
}

fn evil_bytes() -> Vec<u8> {
    TERRARIA_PACKAGE.replace("exit", "quit").into_bytes()
}

fn signed(kp: &minisign::KeyPair, data: &[u8]) -> String {
    minisign::sign(Some(&kp.pk), &kp.sk, std::io::Cursor::new(data), None, None)
        .unwrap()
        .into_string()
}

fn catalog_with_sequence(seq: u64) -> Vec<u8> {
    let mut c = Catalog::bundled();
    c.sequence = seq;
    c.games.push(CatalogGame {
        id: "new-game".into(),
        title: LocalizedText {
            en: "New".into(),
            ru: None,
        },
        accent: "#112233".into(),
        glyph: "cube".into(),
        tags: vec![],
        support: Support::Planned,
    });
    serde_json::to_vec(&c).unwrap()
}

#[tokio::test]
async fn refresh_accepts_only_signed_newer_catalogs_and_works_offline() {
    const URL: &str = "https://example.test/catalog.json";
    let dir = tempfile::tempdir().unwrap();
    let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let pk = kp.pk.to_base64();
    let bundled_seq = Catalog::bundled().sequence;

    // Build without a key: online updates are off, and the bundled catalog is used.
    let off = CatalogStore::new(dir.path(), None);
    assert_eq!(
        off.refresh(&FakeFetcher::default(), URL).await.unwrap_err().code(),
        "catalog.signing_off"
    );
    assert!(!off.status().online_updates);

    let store = CatalogStore::new(dir.path(), Some(&pk));

    // Offline: error is recorded, the library still has its catalog.
    let e = store.refresh(&FakeFetcher::default(), URL).await.unwrap_err();
    assert_eq!(e.code(), "catalog.network");
    assert_eq!(store.status().last_error.as_deref(), Some("catalog.network"));
    assert_eq!(store.current().1, CatalogSource::Bundled);

    // Signed by someone else: refused.
    let newer = catalog_with_sequence(bundled_seq + 1);
    let other = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let f = FakeFetcher::default()
        .with(URL, newer.clone())
        .with(&format!("{URL}.minisig"), signed(&other, &newer));
    assert_eq!(store.refresh(&f, URL).await.unwrap_err().code(), "catalog.signature");

    // Valid signature, but the body was swapped after signing: refused.
    let swapped = catalog_with_sequence(bundled_seq + 5);
    let f = FakeFetcher::default()
        .with(URL, swapped)
        .with(&format!("{URL}.minisig"), signed(&kp, &newer));
    assert_eq!(store.refresh(&f, URL).await.unwrap_err().code(), "catalog.signature");

    // Properly signed and newer: accepted and used from now on.
    let f = FakeFetcher::default()
        .with(URL, newer.clone())
        .with(&format!("{URL}.minisig"), signed(&kp, &newer));
    assert_eq!(store.refresh(&f, URL).await.unwrap(), RefreshOutcome::Updated);
    let (c, src) = store.current();
    assert_eq!((src, c.sequence), (CatalogSource::Downloaded, bundled_seq + 1));
    assert!(c.game("new-game").is_some());
    let st = store.status();
    assert!(st.checked_at.is_some() && st.last_error.is_none());

    // Same sequence again: nothing to do.
    assert_eq!(store.refresh(&f, URL).await.unwrap(), RefreshOutcome::Unchanged);

    // An old (validly signed) catalog cannot replace a newer one.
    let older = catalog_with_sequence(bundled_seq);
    let f = FakeFetcher::default()
        .with(URL, older.clone())
        .with(&format!("{URL}.minisig"), signed(&kp, &older));
    assert_eq!(store.refresh(&f, URL).await.unwrap_err().code(), "catalog.rollback");
    assert_eq!(store.current().0.sequence, bundled_seq + 1);

    // A damaged cache falls back to the bundled catalog instead of failing.
    std::fs::write(dir.path().join("catalog.json"), b"{broken").unwrap();
    assert_eq!(store.current().1, CatalogSource::Bundled);
}

#[test]
fn terraria_declares_its_xna_requirement() {
    let p = terraria();
    assert_eq!(p.platforms[&Os::Windows].requires, ["xna40"]);
}
