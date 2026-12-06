use super::*;
use crate::net::fake::FakeFetcher;

const MANIFEST: &str = r#"{"latest":{"release":"1.21.4","snapshot":"25w01a"},"versions":[
 {"id":"25w01a","type":"snapshot","url":"https://piston-meta.mojang.com/v1/packages/x/25w01a.json","sha1":"x"},
 {"id":"1.21.4","type":"release","url":"https://piston-meta.mojang.com/v1/packages/y/1.21.4.json","sha1":"y"},
 {"id":"b1.7.3","type":"old_beta","url":"https://e/old.json","sha1":"z"}]}"#;
const V1214: &str = r#"{"downloads":{"server":{"url":"https://piston-data.mojang.com/v1/objects/abc/server.jar","sha1":"4707d00eb834b446575d89a61a11b5d548d8c001","size":57000000}},"javaVersion":{"component":"java-runtime-delta","majorVersion":21}}"#;
const PAPER_BUILDS: &str = r#"[
 {"id":230,"channel":"STABLE","downloads":{"server:default":{"name":"paper-1.21.4-230.jar","url":"https://fill-data.papermc.io/v1/objects/aa/paper-1.21.4-230.jar","checksums":{"sha256":"aa11"},"size":50000000}}},
 {"id":232,"channel":"STABLE","downloads":{"server:default":{"name":"paper-1.21.4-232.jar","url":"https://fill-data.papermc.io/v1/objects/bb/paper-1.21.4-232.jar","checksums":{"sha256":"bb22"},"size":51000000}}},
 {"id":233,"channel":"BETA","downloads":{"server:default":{"name":"paper-1.21.4-233.jar","url":"https://x","checksums":{"sha256":"cc"},"size":1}}}]"#;

fn fetcher() -> FakeFetcher {
    FakeFetcher::default()
        .with(catalog::MOJANG_MANIFEST, MANIFEST)
        .with("https://piston-meta.mojang.com/v1/packages/y/1.21.4.json", V1214)
        .with(&format!("{}/versions/1.21.4/builds", catalog::PAPER_PROJECT), PAPER_BUILDS)
        .with(
            catalog::PAPER_PROJECT,
            r#"{"project":{"id":"paper"},"versions":{"1.21":["1.21.4","1.21.10","1.21.4-rc1"],"1.20":["1.20.6"]}}"#,
        )
        .with(
            &format!("{}/versions/game", catalog::FABRIC_META),
            r#"[{"version":"25w01a","stable":false},{"version":"1.21.4","stable":true}]"#,
        )
        .with(
            &format!("{}/versions/loader/1.21.4", catalog::FABRIC_META),
            r#"[{"loader":{"version":"0.17.0-beta","stable":false}},{"loader":{"version":"0.16.9","stable":true}}]"#,
        )
        .with(
            &format!("{}/versions/installer", catalog::FABRIC_META),
            r#"[{"version":"1.0.1","stable":true},{"version":"0.9","stable":true}]"#,
        )
}

fn req() -> InstallRequest {
    InstallRequest {
        version: Some("1.21.4".into()),
        instance_root: "/srv/a".into(),
    }
}

#[tokio::test]
async fn vanilla_plan_has_java_and_verified_jar_but_no_eula_without_consent() {
    let mc = MinecraftJava::new();
    let plan = mc.plan_async(&req(), &InstallOptions::default(), &fetcher()).await.unwrap();
    assert_eq!(java_major_of(&plan), Some(21));
    assert!(
        plan.steps
            .iter()
            .any(|s| matches!(s, InstallStep::Download { sha1: Some(h), .. } if h.starts_with("4707")))
    );
    assert!(
        !plan.steps.iter().any(|s| matches!(s, InstallStep::WriteFile { .. })),
        "EULA must not be accepted silently"
    );
    assert_eq!(plan.agreements[0].label_key, EULA_KEY);
}

#[tokio::test]
async fn paper_plan_picks_latest_stable_build_and_writes_eula_after_consent() {
    let mc = MinecraftJava::new();
    let opts = InstallOptions {
        variant: Some("paper".into()),
        accepted_agreements: vec![EULA_KEY.into()],
    };
    let plan = mc.plan_async(&req(), &opts, &fetcher()).await.unwrap();
    assert!(
        plan.steps
            .iter()
            .any(|s| matches!(s, InstallStep::Download { sha256: Some(h), .. } if h == "bb22"))
    );
    assert!(
        plan.steps
            .iter()
            .any(|s| matches!(s, InstallStep::WriteFile { contents, .. } if contents.contains("eula=true")))
    );
}

#[tokio::test]
async fn fabric_plan_uses_stable_loader_and_installer() {
    let mc = MinecraftJava::new();
    let opts = InstallOptions {
        variant: Some("fabric".into()),
        ..Default::default()
    };
    let plan = mc.plan_async(&req(), &opts, &fetcher()).await.unwrap();
    assert!(plan.steps.iter().any(
        |s| matches!(s, InstallStep::Download { url, .. } if url.ends_with("/versions/loader/1.21.4/0.16.9/1.0.1/server/jar"))
    ));
}

#[tokio::test]
async fn version_lists() {
    let mc = MinecraftJava::new();
    let f = fetcher();
    let vanilla = mc.list(None, &f).await.unwrap();
    assert_eq!(
        vanilla.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        ["25w01a", "1.21.4"],
        "old betas have no server"
    );
    let paper = mc.list(Some("paper"), &f).await.unwrap();
    assert_eq!(paper[0].id, "1.21.10");
    assert!(!paper.iter().find(|v| v.id == "1.21.4-rc1").unwrap().stable);
    assert!(mc.list(Some("forge"), &f).await.is_err());
}

#[tokio::test]
async fn unknown_version_is_a_clear_error() {
    let mc = MinecraftJava::new();
    let r = InstallRequest {
        version: Some("9.9.9".into()),
        instance_root: "/x".into(),
    };
    let e = mc.plan_async(&r, &InstallOptions::default(), &fetcher()).await.unwrap_err();
    assert_eq!(e.code(), "install.network");
}

fn manifest() -> InstanceManifest {
    serde_json::from_value(json!({
        "schema_version": 1, "id": "01J", "game_id": GAME_ID, "name": "MC", "created_at": "now",
        "config": {"basic": {"memory_mb": 4096}, "advanced": {"extra_args": ["-XX:+UseG1GC"]}},
        "minecraft": {"flavor": "paper", "java_major": 21, "jar": "server.jar"}
    }))
    .unwrap()
}

#[test]
fn launch_spec_uses_shared_java_and_memory() {
    let dir = tempfile::tempdir().unwrap();
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let java = dir.path().join("rt/java/21/jdk-21-jre/bin");
    std::fs::create_dir_all(&java).unwrap();
    std::fs::write(java.join(exe), b"").unwrap();
    let ctx = LaunchContext {
        instance_root: dir.path().join("srv"),
        runtimes_dir: dir.path().join("rt"),
    };
    let spec = MinecraftJava::new().launch_spec(&manifest(), &ctx).unwrap();
    assert_eq!(spec.program, java.join(exe));
    assert_eq!(
        spec.args,
        ["-Xms1024M", "-Xmx4096M", "-XX:+UseG1GC", "-jar", "server.jar", "nogui"]
    );
}

#[test]
fn launch_without_java_explains_what_is_missing() {
    let ctx = LaunchContext {
        instance_root: "/srv".into(),
        runtimes_dir: "/nonexistent".into(),
    };
    let err = MinecraftJava::new().launch_spec(&manifest(), &ctx).unwrap_err();
    assert_eq!(err.code(), "install.not_available");
}

#[test]
fn config_read_and_plan_write() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("server.properties"),
        "#c\nmax-players=20\npvp=true\nserver-port=25565\n",
    )
    .unwrap();
    let mc = MinecraftJava::new();
    let m = manifest();
    let v = mc.read(&m, dir.path()).unwrap();
    assert_eq!(v["max_players"], json!(20));
    assert_eq!(v["pvp"], json!(true));
    assert_eq!(v["memory_mb"], json!(4096));
    assert_eq!(v["difficulty"], json!("easy"), "missing key → default");

    let same = mc.plan_write(&m, dir.path(), &v).unwrap();
    assert!(same.files.is_empty(), "no-op write produces no changes: {same:?}");

    let mut changed = BTreeMap::new();
    changed.insert("max_players".to_string(), json!(8));
    changed.insert("pvp".to_string(), json!(false));
    let plan = mc.plan_write(&m, dir.path(), &changed).unwrap();
    assert_eq!(plan.files[0].after, "#c\nmax-players=8\npvp=false\nserver-port=25565\n");
    assert!(!plan.requires_backup);

    let bad = BTreeMap::from([("max_players".to_string(), json!(0))]);
    assert_eq!(mc.plan_write(&m, dir.path(), &bad).unwrap_err().code(), "invalid_input");
    let seed = BTreeMap::from([("level_seed".to_string(), json!("123"))]);
    assert!(mc.plan_write(&m, dir.path(), &seed).unwrap().requires_backup);
}

#[test]
fn output_parsing() {
    let mc = MinecraftJava::new();
    assert_eq!(
        mc.parse_line("[12:00:00] [Server thread/INFO]: Steve joined the game"),
        Some(OutputEvent::PlayerJoined { name: "Steve".into() })
    );
    assert_eq!(
        mc.parse_line("[12:00:00] [Server thread/INFO]: Saved the game"),
        Some(OutputEvent::Saved)
    );
    assert!(matches!(
        mc.parse_line("[12:00:00] [Server thread/ERROR]: Boom"),
        Some(OutputEvent::Error { .. })
    ));
    assert_eq!(
        mc.parse_line("[12:00:00] [Server thread/INFO]: <Steve> joined the game"),
        Some(OutputEvent::PlayerJoined { name: "<Steve>".into() })
    );
}

#[test]
fn readiness_matches_real_done_line() {
    let Readiness::OutputContains { text } = MinecraftJava::new().readiness(&manifest()) else {
        panic!()
    };
    assert!(r#"[10:15:31] [Server thread/INFO]: Done (4.512s)! For help, type "help""#.contains(&text));
}

#[test]
fn capabilities_are_derived() {
    let caps = capabilities_of(&MinecraftJava::new());
    for c in [
        Capabilities::INSTALL,
        Capabilities::VERSIONS,
        Capabilities::CONFIG,
        Capabilities::CONSOLE_INPUT,
        Capabilities::SAFE_SAVE,
    ] {
        assert!(caps.contains(c), "{c:?}");
    }
    assert!(!caps.contains(Capabilities::MODS));
}

#[test]
fn advisor_memory_and_distance() {
    use crate::adapter::advisor::SystemInfo;
    let mc = MinecraftJava::new();
    let advisor = mc.advisor().unwrap();
    let mut values = BTreeMap::new();
    values.insert("memory_mb".to_string(), json!(2048));
    values.insert("max_players".to_string(), json!(20));
    values.insert("view_distance".to_string(), json!(12));
    let weak = SystemInfo {
        total_ram_mb: 8192,
        logical_cpus: 4,
        physical_cpus: Some(2),
    };
    let recs = advisor.advise(Some("paper"), &values, &weak);
    let mem = recs.iter().find(|r| r.field == "memory_mb").unwrap();
    assert_eq!(mem.suggested, json!(4096));
    let vd = recs.iter().find(|r| r.field == "view_distance").unwrap();
    assert_eq!(vd.suggested, json!(8));
    // Fabric asks for room for mods.
    let recs = advisor.advise(Some("fabric"), &values, &weak);
    let mem = recs.iter().find(|r| r.field == "memory_mb").unwrap();
    assert_eq!(mem.suggested, json!(5120));
    assert_eq!(mem.reason_key, "advisor.memory_too_little_mods");
    // A strong machine with sane settings gets no suggestions.
    values.insert("memory_mb".to_string(), json!(4096));
    values.insert("view_distance".to_string(), json!(10));
    let strong = SystemInfo {
        total_ram_mb: 32768,
        logical_cpus: 16,
        physical_cpus: Some(8),
    };
    assert!(advisor.advise(Some("paper"), &values, &strong).is_empty());
}

#[test]
fn advisor_warns_about_offline_mode_without_changing_it() {
    use crate::adapter::advisor::SystemInfo;
    let mc = MinecraftJava::new();
    let mut values = BTreeMap::new();
    values.insert("memory_mb".to_string(), json!(4096));
    values.insert("online_mode".to_string(), json!(false));
    let sys = SystemInfo {
        total_ram_mb: 16384,
        logical_cpus: 8,
        physical_cpus: Some(4),
    };
    let recs = mc.advisor().unwrap().advise(Some("paper"), &values, &sys);
    let r = recs.iter().find(|r| r.field == "online_mode").unwrap();
    assert_eq!(r.reason_key, "advisor.offline_paper");
    assert_eq!(r.current, r.suggested);
    values.insert("online_mode".to_string(), json!(true));
    assert!(
        mc.advisor()
            .unwrap()
            .advise(Some("paper"), &values, &sys)
            .iter()
            .all(|r| r.field != "online_mode")
    );
}

/// Regression: a freshly created instance must carry everything launch needs.
#[tokio::test]
async fn new_instance_is_launchable_for_every_flavor() {
    let dir = tempfile::tempdir().unwrap();
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let mc = MinecraftJava::new();
    for (variant, loader) in [("vanilla", None), ("paper", Some("paper")), ("fabric", Some("fabric"))] {
        let opts = InstallOptions {
            variant: Some(variant.into()),
            accepted_agreements: vec![EULA_KEY.into()],
        };
        let plan = mc.plan_async(&req(), &opts, &fetcher()).await.unwrap();
        let mut inst: InstanceManifest = serde_json::from_value(json!({
            "schema_version": 1, "id": "01N", "game_id": GAME_ID, "name": "MC", "created_at": "now"
        }))
        .unwrap();
        mc.init_instance(&mut inst, &plan, &opts);
        let data = McData::from_instance(&inst).unwrap();
        assert_eq!(data.jar, "server.jar");
        assert_eq!(inst.version.loader.as_ref().map(|l| l.kind.as_str()), loader, "{variant}");

        let java = dir.path().join(format!("rt/java/{}/jre/bin", data.java_major));
        std::fs::create_dir_all(&java).unwrap();
        std::fs::write(java.join(exe), b"").unwrap();
        let ctx = LaunchContext {
            instance_root: dir.path().join("srv"),
            runtimes_dir: dir.path().join("rt"),
        };
        mc.launch_spec(&inst, &ctx).unwrap();
    }
    // Fabric's launcher is pointed at the prefetched vanilla jar.
    let opts = InstallOptions {
        variant: Some("fabric".into()),
        ..Default::default()
    };
    let plan = mc.plan_async(&req(), &opts, &fetcher()).await.unwrap();
    assert!(plan.steps.iter().any(|s| matches!(s,
        InstallStep::WriteFile { path, contents } if path.ends_with("fabric-server-launcher.properties") && contents == "serverJar=server-vanilla.jar\n")));
    let mut inst: InstanceManifest =
        serde_json::from_value(json!({"schema_version": 1, "id": "01F", "game_id": GAME_ID, "name": "MC", "created_at": "now"}))
            .unwrap();
    mc.init_instance(&mut inst, &plan, &opts);
    assert_eq!(inst.version.loader.unwrap().version, "0.16.9");
}

#[test]
fn instance_without_adapter_data_is_repaired_at_launch() {
    let dir = tempfile::tempdir().unwrap();
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let java = dir.path().join("rt/java/25/jre/bin");
    std::fs::create_dir_all(&java).unwrap();
    std::fs::write(java.join(exe), b"").unwrap();
    let root = dir.path().join("srv");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("server-vanilla.jar"), b"").unwrap();
    let inst: InstanceManifest =
        serde_json::from_value(json!({"schema_version": 1, "id": "01O", "game_id": GAME_ID, "name": "MC", "created_at": "now"}))
            .unwrap();
    let ctx = LaunchContext {
        instance_root: root.clone(),
        runtimes_dir: dir.path().join("rt"),
    };
    let spec = MinecraftJava::new().launch_spec(&inst, &ctx).unwrap();
    assert_eq!(spec.program, java.join(exe));
    assert_eq!(
        std::fs::read_to_string(root.join("fabric-server-launcher.properties")).unwrap(),
        "serverJar=server-vanilla.jar\n"
    );
}
