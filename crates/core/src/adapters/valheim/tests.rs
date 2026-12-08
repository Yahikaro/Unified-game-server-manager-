use super::maintenance::{self, Severity};
use super::thunderstore::{DependencyString, Manifest, Package, Side, SideReason, classify, destination};
use super::*;
use crate::net::fake::FakeFetcher;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

fn inst(name: &str, basic: &[(&str, Value)]) -> InstanceManifest {
    InstanceManifest {
        schema_version: 1,
        id: "v1".into(),
        game_id: GAME_ID.into(),
        name: name.into(),
        created_at: "2026-12-05T00:00:00Z".into(),
        version: Default::default(),
        config: crate::instance::InstanceConfig {
            basic: basic.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
            advanced: Default::default(),
        },
        autostart: false,
        notes: String::new(),
        extra: Default::default(),
    }
}

fn values(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, body) in entries {
        w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(body).unwrap();
    }
    w.finish().unwrap();
}

fn touch(p: &Path, body: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

// --------------------------------------------------------------------------
// Settings and arguments
// --------------------------------------------------------------------------

#[test]
fn password_rules_match_the_game() {
    let check = |pw: &str, public: bool| {
        Settings::from_values(
            "Viking",
            &values(&[
                ("server_name", json_str("Vikings")),
                ("world", json_str("Midgard")),
                ("password", json_str(pw)),
                ("public", Value::Bool(public)),
            ]),
        )
        .problems()
    };
    use settings::Problem::*;
    assert_eq!(check("1234", false), vec![PasswordTooShort]);
    assert_eq!(check("Vikings123", false), vec![PasswordContainsName]);
    assert_eq!(check("xMidgardx", false), vec![PasswordContainsWorld]);
    assert_eq!(check("", true), vec![PasswordRequiredPublic]);
    assert!(check("", false).is_empty(), "a private server may go without a password");
    assert!(check("секрет-42", true).is_empty());
    // Length counts characters, not bytes.
    assert_eq!(check("ключ", false), vec![PasswordTooShort]);
}

fn json_str(s: &str) -> Value {
    Value::String(s.into())
}

#[test]
fn world_and_port_rules() {
    use settings::Problem::*;
    let p = |pairs: &[(&str, Value)]| Settings::from_values("x", &values(pairs)).problems();
    assert!(p(&[("world", json_str("a/b"))]).contains(&WorldBadChars));
    assert!(p(&[("world", json_str("ThisWorldNameIsWayTooLong"))]).contains(&WorldTooLong));
    assert!(p(&[("world", json_str("  "))]).contains(&WorldEmpty));
    assert!(p(&[("server_name", json_str("Same")), ("world", json_str("Same"))]).contains(&NameEqualsWorld));
    assert!(p(&[("port", Value::from(65535))]).contains(&PortRange));
    assert!(
        p(&[
            ("save_interval_min", Value::from(200)),
            ("backup_short_min", Value::from(120))
        ])
        .contains(&SaveAfterBackup)
    );
    assert!(p(&[("backup_short_min", Value::from(800)), ("backup_long_min", Value::from(700))]).contains(&BackupOrder));
    assert!(p(&[]).is_empty(), "defaults must be valid");
}

#[test]
fn args_use_own_savedir_and_seconds() {
    let s = Settings::from_values(
        "Друзья",
        &values(&[
            ("password", json_str("hunter22")),
            ("crossplay", Value::Bool(true)),
            ("public", Value::Bool(true)),
            ("preset", json_str("hard")),
            ("modifier_raids", json_str("none")),
            ("modifier_combat", json_str(KEEP)),
            ("key_nomap", Value::Bool(true)),
        ]),
    );
    let save = PathBuf::from("/srv/v/save");
    let a = s.args(&save);
    let pos = |x: &str| {
        a.iter()
            .position(|y| y == x)
            .unwrap_or_else(|| panic!("{x} missing in {a:?}"))
    };
    assert_eq!(a[pos("-name") + 1], "Друзья");
    assert_eq!(a[pos("-savedir") + 1], save.display().to_string());
    assert_eq!(a[pos("-saveinterval") + 1], "1800");
    assert_eq!(a[pos("-backupshort") + 1], "7200");
    assert_eq!(a[pos("-public") + 1], "1");
    assert_eq!(a[pos("-password") + 1], "hunter22");
    assert!(a.contains(&"-crossplay".to_string()));
    assert!(
        pos("-preset") < pos("-modifier"),
        "a preset overwrites modifiers, so it goes first"
    );
    assert_eq!(&a[pos("-modifier")..pos("-modifier") + 3], ["-modifier", "raids", "none"]);
    assert_eq!(a.iter().filter(|x| *x == "-modifier").count(), 1, "'keep' adds nothing");
    assert_eq!(a[pos("-setkey") + 1], "nomap");
    assert!(!settings::redact(&a).contains(&"hunter22".to_string()));
}

#[test]
fn no_password_argument_when_empty() {
    let a = Settings::from_values("x", &BTreeMap::new()).args(Path::new("/s"));
    assert!(!a.contains(&"-password".to_string()));
    assert!(!a.contains(&"-crossplay".to_string()));
    assert!(!a.contains(&"-preset".to_string()));
}

#[test]
fn ports_include_extra_one_for_crossplay_or_mods() {
    let s = Settings::from_values("x", &values(&[("port", Value::from(2500))]));
    assert_eq!(s.ports(false), vec![2500, 2501]);
    assert_eq!(s.ports(true), vec![2500, 2501, 2502]);
    let c = Settings::from_values("x", &values(&[("crossplay", Value::Bool(true))]));
    assert_eq!(c.ports(false), vec![2456, 2457, 2458]);
}

// --------------------------------------------------------------------------
// Adapter contract
// --------------------------------------------------------------------------

#[test]
fn capabilities_are_honest() {
    let v = Valheim::new();
    let caps = capabilities_of(&v);
    assert!(caps.contains(Capabilities::INSTALL | Capabilities::CONFIG | Capabilities::LOG_PARSING | Capabilities::VERSIONS));
    assert!(
        !caps.contains(Capabilities::CONSOLE_INPUT),
        "the dedicated server reads no stdin commands"
    );
    assert!(
        !caps.contains(Capabilities::SAFE_SAVE),
        "a save cannot be triggered from outside"
    );
}

#[test]
fn stops_with_ctrl_c_and_waits_for_ready_marker() {
    let v = Valheim::new();
    let i = inst("a", &[]);
    assert!(matches!(v.stop_strategy(&i), StopStrategy::CtrlC { timeout } if timeout.as_secs() >= 60));
    assert_eq!(
        v.readiness(&i),
        Readiness::OutputContains {
            text: "Game server connected".into()
        }
    );
}

#[test]
fn launch_spec_points_at_instance_folders() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let exe = root.join("server").join(layout::server_exe(cfg!(windows)));
    let v = Valheim::new();
    let i = inst("Мой сервер", &[("password", json_str("secret1"))]);
    let ctx = LaunchContext {
        instance_root: root.to_path_buf(),
        runtimes_dir: root.join("rt"),
    };
    // Not installed yet → a clear error, not a failed spawn.
    let e = v.launch_spec(&i, &ctx).unwrap_err();
    assert_eq!(e.code(), "valheim.not_installed");

    touch(&exe, b"");
    let spec = v.launch_spec(&i, &ctx).unwrap();
    assert_eq!(spec.program, exe);
    assert_eq!(spec.working_dir, root.join("server"));
    assert_eq!(spec.env["SteamAppId"], GAME_APP_ID);
    assert!(root.join("save").is_dir(), "save folder is created before start");
    let sd = spec.args.iter().position(|a| a == "-savedir").unwrap();
    assert_eq!(spec.args[sd + 1], root.join("save").display().to_string());
    if !cfg!(windows) {
        assert!(spec.env["LD_LIBRARY_PATH"].contains("linux64"));
        assert!(!spec.env.contains_key("LD_PRELOAD"), "no BepInEx → no Doorstop");
    }
}

#[cfg(not(windows))]
#[test]
fn linux_launch_enables_doorstop_when_bepinex_is_ready() {
    let dir = tempfile::tempdir().unwrap();
    let server = dir.path().join("server");
    for f in [
        "valheim_server.x86_64",
        bepinex::CORE_DLL,
        bepinex::PRELOADER,
        "doorstop_libs/libdoorstop_x64.so",
    ] {
        touch(&server.join(f), b"");
    }
    let ctx = LaunchContext {
        instance_root: dir.path().into(),
        runtimes_dir: dir.path().join("rt"),
    };
    let spec = Valheim::new().launch_spec(&inst("a", &[]), &ctx).unwrap();
    assert_eq!(spec.env["DOORSTOP_ENABLED"], "1");
    assert_eq!(spec.env["LD_PRELOAD"], "libdoorstop_x64.so");
    assert!(spec.env["LD_LIBRARY_PATH"].starts_with(&server.join("doorstop_libs").display().to_string()));
}

#[test]
fn invalid_settings_block_start_and_save() {
    let dir = tempfile::tempdir().unwrap();
    touch(&dir.path().join("server").join(layout::server_exe(cfg!(windows))), b"");
    let v = Valheim::new();
    let i = inst("a", &[("password", json_str("123"))]);
    let ctx = LaunchContext {
        instance_root: dir.path().into(),
        runtimes_dir: dir.path().join("rt"),
    };
    assert_eq!(v.launch_spec(&i, &ctx).unwrap_err().code(), "valheim.password_too_short");

    let ok = inst("Vikings", &[]);
    let e = v
        .plan_write(&ok, dir.path(), &values(&[("password", json_str("1234"))]))
        .unwrap_err();
    assert_eq!(e.code(), "valheim.password_too_short");
    let e = v
        .plan_write(&ok, dir.path(), &values(&[("public", Value::Bool(true))]))
        .unwrap_err();
    assert_eq!(e.code(), "valheim.password_required_public");
    let plan = v
        .plan_write(
            &ok,
            dir.path(),
            &values(&[("password", json_str("valhalla1")), ("public", Value::Bool(true))]),
        )
        .unwrap();
    assert!(plan.files.is_empty(), "settings live in instance.json, no file is touched");
    assert!(
        v.plan_write(&ok, dir.path(), &values(&[("preset", json_str("nightmare"))]))
            .is_err()
    );
}

#[test]
fn fields_cover_settings_and_read_defaults() {
    let v = Valheim::new();
    let i = inst("Друзья", &[("port", Value::from(2600))]);
    let fields = v.fields(&i).unwrap();
    for id in [
        "server_name",
        "world",
        "password",
        "port",
        "public",
        "crossplay",
        "preset",
        "modifier_raids",
        "key_nomap",
    ] {
        assert!(fields.iter().any(|f| f.id == id), "{id}");
    }
    assert!(fields.iter().all(|f| f.location == FieldLocation::LaunchArgument));
    assert!(matches!(
        fields.iter().find(|f| f.id == "password").unwrap().kind,
        FieldKind::Text { secret: true, .. }
    ));
    let read = v.read(&i, Path::new("/nowhere")).unwrap();
    assert_eq!(read["port"], 2600);
    assert_eq!(read["server_name"], "Друзья");
    // Every default passes field validation.
    for f in &fields {
        crate::adapters::minecraft::validate_value(&f.kind, &f.default).unwrap_or_else(|e| panic!("{}: {e}", f.id));
    }
}

#[tokio::test]
async fn vanilla_plan_is_steamcmd_into_server_folder() {
    let v = Valheim::new();
    let req = InstallRequest {
        version: Some(VERSION_LATEST.into()),
        instance_root: "/srv/v".into(),
    };
    let plan = v
        .plan_async(&req, &InstallOptions::default(), &FakeFetcher::default())
        .await
        .unwrap();
    assert_eq!(
        plan.steps,
        vec![InstallStep::SteamCmd {
            app_id: 896660,
            branch: None,
            dir: "server".into()
        }]
    );
    assert!(plan.agreements.is_empty());
}

const PACK_JSON: &str = r#"{
  "namespace":"denikson","name":"BepInExPack_Valheim","full_name":"denikson-BepInExPack_Valheim",
  "owner":"denikson","package_url":"https://thunderstore.io/c/valheim/p/denikson/BepInExPack_Valheim/",
  "is_deprecated":false,
  "latest":{"namespace":"denikson","name":"BepInExPack_Valheim","full_name":"denikson-BepInExPack_Valheim-5.4.2333",
    "description":"BepInEx pack for Valheim.","version_number":"5.4.2333","dependencies":[],
    "download_url":"https://thunderstore.io/package/download/denikson/BepInExPack_Valheim/5.4.2333/",
    "downloads":1,"date_created":"2025-01-01T00:00:00Z","website_url":"","is_active":true},
  "community_listings":[{"has_nsfw_content":false,"categories":["Libraries"],"community":"valheim","review_status":"approved"}]
}"#;

#[tokio::test]
async fn bepinex_plan_adds_pack_from_thunderstore() {
    let v = Valheim::new();
    let f = FakeFetcher::default().with(&thunderstore::package_url("denikson", "BepInExPack_Valheim"), PACK_JSON);
    let req = InstallRequest {
        version: Some(VERSION_LATEST.into()),
        instance_root: "/srv/v".into(),
    };
    let opts = InstallOptions {
        variant: Some(VARIANT_BEPINEX.into()),
        accepted_agreements: vec![],
    };
    let plan = v.plan_async(&req, &opts, &f).await.unwrap();
    assert!(
        matches!(&plan.steps[0], InstallStep::SteamCmd { .. }),
        "game first, then the loader on top"
    );
    assert!(
        matches!(&plan.steps[1], InstallStep::Extract { subdir: Some(s), dest, url, .. }
        if s == "BepInExPack_Valheim" && dest == Path::new("server") && url.ends_with("/5.4.2333/"))
    );

    let mut i = inst("a", &[]);
    v.init_instance(&mut i, &plan, &opts);
    assert_eq!(i.version.loader.as_ref().unwrap().version, "5.4.2333");
    assert!(ValheimData::from_instance(&i).bepinex);

    let bad = InstallOptions {
        variant: Some("forge".into()),
        accepted_agreements: vec![],
    };
    assert!(v.plan_async(&req, &bad, &f).await.is_err());
}

#[test]
fn registered_as_builtin() {
    let mut r = crate::adapter::Registry::default();
    crate::adapters::register_builtin(&mut r);
    assert!(r.get(GAME_ID).is_ok());
}

// --------------------------------------------------------------------------
// Output
// --------------------------------------------------------------------------

#[test]
fn parses_server_log_lines() {
    let p = |l: &str| output::parse_line(l);
    assert_eq!(
        p("12/05/2026 20:01:02: Got character ZDOID from Ragnar Lothbrok : 3366219571:1"),
        Some(OutputEvent::PlayerJoined {
            name: "Ragnar Lothbrok".into()
        })
    );
    assert!(p("12/05/2026 20:01:02: Got character ZDOID from Ragnar : -1532:1").is_some());
    assert_eq!(
        p("12/05/2026 20:05:00: Got character ZDOID from Ragnar : 0:0"),
        None,
        "death, not a join"
    );
    assert_eq!(p("05/31/2024 20:37:39: World saved ( 11058.61ms )"), Some(OutputEvent::Saved));
    assert_eq!(
        p("12/05/2026 21:00:00: World save (5/5) done. Total time [2,760ms]"),
        Some(OutputEvent::Saved)
    );
    assert_eq!(p("12/05/2026 21:00:00: World save (2/5) writing"), None);
    assert!(matches!(
        p("12/05/2026 21:00:00: Terminating, failed to host"),
        Some(OutputEvent::Error { message }) if message == "Terminating, failed to host"
    ));
    assert!(matches!(
        p("[Error  :   BepInEx] NullReferenceException"),
        Some(OutputEvent::Error { .. })
    ));
    assert_eq!(
        p("12/05/2026 21:00:00: Closing socket 76561198000000000"),
        None,
        "no name on leave: not guessed"
    );
    assert_eq!(
        output::join_code(
            r#"12/05/2026 21:00:00: Session "Vikings" with join code 604510 and IP 203.0.113.4:2456 is active with 0 player(s)"#
        ),
        Some("604510".into())
    );
    assert_eq!(
        output::join_code(r#"Session "Vikings" registered with join code , ..."#),
        None
    );
}

// --------------------------------------------------------------------------
// Thunderstore
// --------------------------------------------------------------------------

#[test]
fn dependency_strings() {
    let d = DependencyString::parse("denikson-BepInExPack_Valheim-5.4.2333").unwrap();
    assert_eq!(d.id(), "denikson-BepInExPack_Valheim");
    assert!(d.is_bepinex());
    assert_eq!(
        DependencyString::parse("ValheimModding-Jotunn-2.24.3").unwrap().version,
        "2.24.3"
    );
    assert!(DependencyString::parse("garbage").is_none());
    assert!(DependencyString::parse("a--1").is_none());
}

#[test]
fn parses_package_and_manifest() {
    let p: Package = serde_json::from_str(PACK_JSON).unwrap();
    assert_eq!(p.latest.version_number, "5.4.2333");
    assert_eq!(p.categories(), vec!["Libraries".to_string()]);
    let m = Manifest::parse(b"\xEF\xBB\xBF{\"name\":\"Mod\",\"version_number\":\"1.0.0\",\"website_url\":\"\",\"description\":\"d\",\"dependencies\":[\"denikson-BepInExPack_Valheim-5.4.2333\"]}").unwrap();
    assert_eq!(m.dependencies.len(), 1);
    assert_eq!(
        version_from_download_url("https://thunderstore.io/package/download/a/B/1.2.3/").as_deref(),
        Some("1.2.3")
    );
}

#[test]
fn side_classification_is_honest() {
    let cats = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        classify("A-B", &cats(&["Server-side", "Client-side"]), ""),
        (Side::Both, SideReason::BothCategories)
    );
    assert_eq!(
        classify("A-B", &cats(&["Client-side"]), ""),
        (Side::Client, SideReason::ClientCategory)
    );
    assert_eq!(
        classify("A-B", &cats(&["Server-side"]), "Adds stuff"),
        (Side::Unknown, SideReason::ServerCategoryOnly),
        "a lone Server-side tag does not say whether players need it"
    );
    assert_eq!(classify("A-B", &[], ""), (Side::Unknown, SideReason::NoEvidence));
    assert_eq!(
        classify("A-B", &cats(&["Client-side"]), "Server-side only. Vanilla clients can join."),
        (Side::Server, SideReason::DescriptionServerOnly),
        "the author's own words beat loose tags"
    );
    assert_eq!(
        classify("A-B", &[], "Must be installed on all clients and the server"),
        (Side::Both, SideReason::DescriptionEveryone)
    );
    assert_eq!(classify("denikson-BepInExPack_Valheim", &[], "").1, SideReason::Loader);
}

#[test]
fn package_files_go_where_mod_managers_put_them() {
    let id = "Azumatt-Mod";
    let d = |e: &str| destination(id, e).map(|p| p.to_string_lossy().replace('\\', "/"));
    assert_eq!(d("Mod.dll").as_deref(), Some("BepInEx/plugins/Azumatt-Mod/Mod.dll"));
    assert_eq!(d("plugins/Mod.dll").as_deref(), Some("BepInEx/plugins/Azumatt-Mod/Mod.dll"));
    assert_eq!(
        d("BepInEx/plugins/sub/Mod.dll").as_deref(),
        Some("BepInEx/plugins/Azumatt-Mod/sub/Mod.dll")
    );
    assert_eq!(d("config/Azumatt.Mod.cfg").as_deref(), Some("BepInEx/config/Azumatt.Mod.cfg"));
    assert_eq!(d("BepInEx/config/x.cfg").as_deref(), Some("BepInEx/config/x.cfg"));
    assert_eq!(d("patchers/P.dll").as_deref(), Some("BepInEx/patchers/Azumatt-Mod/P.dll"));
    assert_eq!(d("manifest.json"), None);
    assert_eq!(d("icon.png"), None);
    assert_eq!(d("README.md"), None);
    assert_eq!(d("../evil.dll"), None);
    assert_eq!(d("/abs.dll"), None);
}

#[test]
fn installs_package_keeping_existing_configs_and_scans_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let server = dir.path().join("server");
    let z = dir.path().join("mod.zip");
    make_zip(
        &z,
        &[
            ("manifest.json", br#"{"name":"Mod","version_number":"1.2.0","website_url":"","description":"Must be installed on all clients","dependencies":[]}"#),
            ("plugins/Mod.dll", b"dll"),
            ("config/Azumatt.Mod.cfg", b"default"),
        ],
    );
    touch(&server.join("BepInEx/config/Azumatt.Mod.cfg"), b"owner's settings");
    let written = thunderstore::install_package(&z, &server, "Azumatt-Mod").unwrap();
    assert_eq!(
        std::fs::read(server.join("BepInEx/config/Azumatt.Mod.cfg")).unwrap(),
        b"owner's settings"
    );
    assert!(
        written
            .iter()
            .any(|w| w.path == "BepInEx/config/Azumatt.Mod.cfg" && w.kept_existing)
    );
    let dll = written
        .iter()
        .find(|w| w.path == "BepInEx/plugins/Azumatt-Mod/Mod.dll")
        .unwrap();
    assert_eq!(dll.size, 3);
    assert_eq!(dll.sha256.len(), 64);
    assert_eq!(thunderstore::read_manifest(&z).unwrap().version_number, "1.2.0");

    // A mod manager also copies the manifest; a loose DLL has none.
    std::fs::copy(dir.path().join("mod.zip"), dir.path().join("unused.zip")).unwrap();
    touch(
        &server.join("BepInEx/plugins/Azumatt-Mod/manifest.json"),
        br#"{"name":"Mod","version_number":"1.2.0","description":"Must be installed on all clients"}"#,
    );
    touch(&server.join("BepInEx/plugins/Loose.dll"), b"x");
    let found = thunderstore::scan_plugins(&server);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].id.as_deref(), Some("Azumatt-Mod"));
    assert_eq!(found[0].dlls, vec!["Mod.dll".to_string()]);
    assert!(found[1].manifest.is_none());
}

#[test]
fn version_ordering_is_numeric() {
    assert_eq!(thunderstore::version_cmp("1.10.0", "1.9.3"), std::cmp::Ordering::Greater);
    assert_eq!(thunderstore::version_cmp("5.4.2333", "5.4.2333"), std::cmp::Ordering::Equal);
}

// --------------------------------------------------------------------------
// BepInEx
// --------------------------------------------------------------------------

#[test]
fn bepinex_status_and_log_errors() {
    let dir = tempfile::tempdir().unwrap();
    let s = dir.path();
    assert_eq!(bepinex::status(s, true).state, bepinex::LoaderState::Absent);
    touch(&s.join(bepinex::CORE_DLL), b"");
    touch(&s.join(bepinex::PRELOADER), b"");
    let st = bepinex::status(s, true);
    assert_eq!(st.state, bepinex::LoaderState::Broken);
    assert!(st.missing.contains(&"winhttp.dll".to_string()));
    touch(&s.join("winhttp.dll"), b"");
    touch(&s.join("doorstop_config.ini"), b"");
    assert_eq!(bepinex::status(s, true).state, bepinex::LoaderState::Ready);

    touch(
        &s.join(bepinex::LOG_FILE),
        b"[Info   :   BepInEx] Loading [Mod 1.0]\n[Error  : Mod] Boom\n[Error  : Mod] Again\n[Fatal  : Other] Dead\n",
    );
    let (n, sources) = bepinex::log_errors(s).unwrap();
    assert_eq!(n, 3);
    assert_eq!(sources, vec!["Mod".to_string(), "Other".to_string()]);
}

// --------------------------------------------------------------------------
// Worlds and backups
// --------------------------------------------------------------------------

#[test]
fn lists_both_world_formats_without_game_backups() {
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path();
    touch(&save.join("worlds_local/Old.fwl"), b"f");
    touch(&save.join("worlds_local/Old.db"), b"d");
    touch(&save.join("worlds_local/Old_backup_auto-20260101120000.fwl"), b"f");
    touch(&save.join("worlds_local/New/_main.3.fwl2"), b"m");
    touch(&save.join("worlds_local/New/_main.3.ok"), b"");
    touch(&save.join("worlds_local/cacheMinimap/whatever"), b"");
    let w = worlds::list_worlds(save);
    let names: Vec<_> = w.iter().map(|w| (w.name.as_str(), w.format)).collect();
    assert_eq!(
        names,
        vec![("New", worlds::WorldFormat::Folder), ("Old", worlds::WorldFormat::Legacy)]
    );
    assert_eq!(w[1].files.len(), 2);
    assert!(worlds::find_world(save, "old").is_some(), "names are case-insensitive");
}

#[test]
fn latest_save_needs_its_ok_marker() {
    let dir = tempfile::tempdir().unwrap();
    let w = dir.path();
    touch(&w.join("_main.4.fwl2"), b"");
    touch(&w.join("_main.4.ok"), b"");
    touch(&w.join("_main.5.fwl2"), b"being written");
    assert_eq!(worlds::latest_complete_save(w), Some(4));
}

#[test]
fn consistent_copy_keeps_only_the_committed_save() {
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path().join("save");
    let wd = save.join("worlds_local/Midgard");
    for f in [
        "_main.7.fwl2",
        "_main.7.db2",
        "_main.7.ok",
        "_main.8.fwl2",
        "region/0_0.chunk",
    ] {
        touch(&wd.join(f), f.as_bytes());
    }
    let dest = dir.path().join("snap");
    let r = worlds::copy_world_consistent(&save, "Midgard", &dest, 3).unwrap();
    assert_eq!(r.save, Some(7));
    assert_eq!(r.attempts, 1);
    let copied = dest.join("worlds_local/Midgard");
    assert!(copied.join("_main.7.db2").is_file());
    assert!(copied.join("region/0_0.chunk").is_file());
    assert!(
        !copied.join("_main.8.fwl2").exists(),
        "incomplete save is not part of the copy"
    );

    assert!(matches!(
        worlds::copy_world_consistent(&save, "Nope", &dest, 3),
        Err(worlds::SnapshotError::NotFound(_))
    ));
    touch(&save.join("worlds_local/Fresh/_main.1.fwl2"), b"");
    assert!(matches!(
        worlds::copy_world_consistent(&save, "Fresh", &dir.path().join("s2"), 3),
        Err(worlds::SnapshotError::NoCompleteSave(_))
    ));
}

#[test]
fn legacy_world_copy() {
    let dir = tempfile::tempdir().unwrap();
    let save = dir.path().join("save");
    touch(&save.join("worlds_local/Old.fwl"), b"f");
    touch(&save.join("worlds_local/Old.db"), b"dddd");
    let r = worlds::copy_world_consistent(&save, "Old", &dir.path().join("snap"), 1).unwrap();
    assert_eq!((r.files, r.bytes, r.save), (2, 5, None));
}

#[test]
fn backup_targets_and_filters() {
    let t = maintenance::backup_targets(false);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].include, vec![PathBuf::from("save")]);
    assert!(t[0].before_changes);
    let t = maintenance::backup_targets(true);
    assert_eq!(t[1].id, "mods");
}

// --------------------------------------------------------------------------
// Diagnostics
// --------------------------------------------------------------------------

#[test]
fn diagnostics_report_settings_loader_and_world_problems() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let codes = |s: &Settings| {
        maintenance::checks(root, s, true)
            .into_iter()
            .map(|f| (f.code, f.severity))
            .collect::<Vec<_>>()
    };
    let s = Settings::from_values("Vikings", &values(&[("password", json_str("Vikings!"))]));
    let c = codes(&s);
    assert!(c.contains(&("valheim.password_contains_name".into(), Severity::Error)));
    assert!(c.contains(&("valheim.not_installed".into(), Severity::Error)));
    assert!(c.iter().any(|(code, _)| code == "valheim.world_new"));

    // Installed, BepInEx half-there, plugins present, crossplay on, other world exists.
    touch(&root.join("server/valheim_server.exe"), b"");
    touch(&root.join("server").join(bepinex::CORE_DLL), b"");
    touch(&root.join("server/BepInEx/plugins/A-Mod/Mod.dll"), b"");
    touch(&root.join("save/worlds_local/Old.fwl"), b"");
    let s = Settings::from_values(
        "Vikings",
        &values(&[("password", json_str("hunter22")), ("crossplay", Value::Bool(true))]),
    );
    let all = maintenance::checks(root, &s, true);
    let broken = all.iter().find(|f| f.code == "valheim.bepinex_broken").unwrap();
    assert!(broken.params["missing"].contains("winhttp.dll"));
    let wnf = all.iter().find(|f| f.code == "valheim.world_not_found").unwrap();
    assert_eq!(wnf.params["existing"], "Old");
    assert!(!all.iter().any(|f| f.code == "valheim.not_installed"));

    // Loader complete: crossplay warning lists mods players need.
    for f in [bepinex::PRELOADER, "winhttp.dll", "doorstop_config.ini"] {
        touch(&root.join("server").join(f), b"");
    }
    touch(
        &root.join("server/BepInEx/plugins/A-Mod/manifest.json"),
        br#"{"name":"Mod","version_number":"1.0.0","description":"Must be installed on all clients"}"#,
    );
    let all = maintenance::checks(root, &s, true);
    let cp = all.iter().find(|f| f.code == "valheim.crossplay_mods").unwrap();
    assert_eq!(cp.params["for_players"], "Mod");
    assert!(
        maintenance::checks(root, &s, true)
            .iter()
            .all(|f| f.code != "valheim.bepinex_broken")
    );
}

#[test]
fn diagnostic_ports() {
    let s = Settings::from_values("x", &BTreeMap::new());
    let p = maintenance::ports(&s, false);
    assert_eq!(p.iter().map(|p| p.port).collect::<Vec<_>>(), vec![2456, 2457]);
    assert!(p.iter().all(|p| p.udp));
}

// --------------------------------------------------------------------------
// Glue with backups, diagnostics and mods
// --------------------------------------------------------------------------

#[test]
fn provides_backups_diagnostics_and_mods() {
    use crate::adapter::maintenance::{BackupProvider, DiagnosticsProvider, RequiredKind};
    let v = Valheim::new();
    let caps = capabilities_of(&v);
    assert!(caps.contains(Capabilities::DIAGNOSTICS | Capabilities::MODS));

    let plain = inst("a", &[]);
    assert_eq!(BackupProvider::targets(&v, &plain).len(), 1);
    let mut modded = inst("a", &[]);
    modded.extra.insert(GAME_ID.into(), serde_json::json!({"bepinex": true}));
    assert_eq!(
        BackupProvider::targets(&v, &modded)
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["world", "mods"]
    );

    let dir = tempfile::tempdir().unwrap();
    let ports = DiagnosticsProvider::ports(&v, &plain, dir.path());
    assert_eq!(ports.iter().map(|p| p.port).collect::<Vec<_>>(), vec![2456, 2457]);
    assert!(ports.iter().all(|p| p.udp && p.setting.is_none()));
    let req = DiagnosticsProvider::required_paths(&v, &plain);
    assert!(req.iter().any(|r| r.kind == RequiredKind::File && !r.creatable));
    assert!(req.iter().any(|r| r.kind == RequiredKind::Directory && r.creatable));
    assert!(
        !DiagnosticsProvider::extra_checks(&v, &plain, dir.path()).is_empty(),
        "not installed is reported"
    );
}

#[test]
fn mods_list_remove_and_toggle() {
    use crate::adapter::mods::{ModContext, ModPlatform};
    use crate::mods::model::{FileOp, ModChange, ModKey, ModSourceId, Side as MSide};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let plugins = root.join("server/BepInEx/plugins");
    touch(&plugins.join("Azumatt-Mod/Mod.dll"), b"dll");
    touch(
        &plugins.join("Azumatt-Mod/manifest.json"),
        br#"{"name":"Mod","version_number":"1.2.0","description":"Must be installed on all clients","dependencies":["denikson-BepInExPack_Valheim-5.4.2333","A-Lib-1.0.0"]}"#,
    );
    touch(&plugins.join("Loose.dll"), b"x");
    let valheim = Valheim::new();
    let v: &dyn ModPlatform = valheim.mods().unwrap();
    let ctx = ModContext {
        instance_root: root.to_path_buf(),
        manifest: inst("a", &[]),
        cache_dir: root.join("cache"),
    };
    let list = v.installed(&ctx).unwrap();
    assert_eq!(list.len(), 2);
    let m = &list[0];
    assert_eq!(m.r#ref.project, "Azumatt-Mod");
    assert_eq!(m.side, MSide::Both);
    assert_eq!(m.deps.len(), 1, "the loader itself is not a dependency to install");
    assert!(m.files.iter().any(|f| f.path == "server/BepInEx/plugins/Azumatt-Mod/Mod.dll"));
    assert_eq!(list[1].r#ref.source.as_str(), ModSourceId::LOCAL);
    assert_eq!(list[1].side, MSide::Unknown, "nothing known about a loose DLL");

    let key = ModKey {
        source: m.r#ref.source.clone(),
        project: m.r#ref.project.clone(),
    };
    let off = v
        .plan(
            &ctx,
            &list,
            &[ModChange::SetEnabled {
                key: key.clone(),
                enabled: false,
            }],
        )
        .unwrap();
    assert_eq!(
        off.ops,
        vec![FileOp::Rename {
            from: "server/BepInEx/plugins/Azumatt-Mod/Mod.dll".into(),
            to: "server/BepInEx/plugins/Azumatt-Mod/Mod.dll.disabled".into()
        }]
    );
    assert!(!off.result[0].enabled);
    let rm = v.plan(&ctx, &list, &[ModChange::Remove { key: key.clone() }]).unwrap();
    assert_eq!(rm.ops.len(), 2);
    assert_eq!(rm.result.len(), 1);

    // Installing is honestly not offered yet.
    let install = ModChange::Install {
        r#ref: crate::mods::model::ModRef {
            source: v.sources()[0].clone(),
            project: "A-B".into(),
            version: None,
        },
    };
    assert_eq!(v.plan(&ctx, &list, &[install]).unwrap_err().code(), "unsupported");

    // A disabled mod is found as disabled.
    std::fs::rename(
        plugins.join("Azumatt-Mod/Mod.dll"),
        plugins.join("Azumatt-Mod/Mod.dll.disabled"),
    )
    .unwrap();
    assert!(!v.installed(&ctx).unwrap()[0].enabled);
}
