//! Tests on responses recorded from the live Modrinth API (`fixtures/`, see
//! `fixtures/README.md`). Downloaded file contents are synthetic: only the
//! hash checks are exercised, never real jar bytes.

use super::*;
use crate::net::fake::FakeFetcher;
use sha2::Digest;

pub(crate) const PROJECT_CHUNKY: &str = include_str!("fixtures/project_chunky.json");
pub(crate) const PROJECT_FABRIC_API: &str = include_str!("fixtures/project_fabric_api.json");
pub(crate) const PROJECT_LITHIUM: &str = include_str!("fixtures/project_lithium.json");
pub(crate) const PROJECT_SODIUM: &str = include_str!("fixtures/project_sodium.json");
pub(crate) const PROJECT_LUCKPERMS: &str = include_str!("fixtures/project_luckperms.json");
pub(crate) const SEARCH_FABRIC_CHUNKY: &str = include_str!("fixtures/search_fabric_chunky.json");
pub(crate) const SEARCH_PAPER_LUCKPERMS: &str = include_str!("fixtures/search_paper_luckperms.json");
pub(crate) const VERSIONS_CHUNKY_FABRIC: &str = include_str!("fixtures/versions_chunky_fabric.json");
pub(crate) const VERSIONS_CHUNKY_PAPER: &str = include_str!("fixtures/versions_chunky_paper.json");
pub(crate) const VERSIONS_CHUNKY_NEOFORGE: &str = include_str!("fixtures/versions_chunky_neoforge.json");
pub(crate) const VERSIONS_FABRIC_API_FABRIC: &str = include_str!("fixtures/versions_fabric_api_fabric.json");
pub(crate) const VERSIONS_LITHIUM_FABRIC: &str = include_str!("fixtures/versions_lithium_fabric.json");

fn project(s: &str) -> ApiProject {
    serde_json::from_str(s).unwrap()
}

fn versions(s: &str) -> Vec<ApiVersion> {
    serde_json::from_str(s).unwrap()
}

fn side_of(p: &ApiProject, v: Option<&ApiVersion>, plugin: bool) -> Side {
    let env = v.map(|v| v.environment.clone()).unwrap_or_default();
    crate::mods::side::classify(&side_evidence(
        &env,
        &p.environment,
        p.client_side.as_deref(),
        p.server_side.as_deref(),
        plugin,
    ))
}

#[test]
fn recorded_responses_parse() {
    for p in [
        PROJECT_CHUNKY,
        PROJECT_FABRIC_API,
        PROJECT_LITHIUM,
        PROJECT_SODIUM,
        PROJECT_LUCKPERMS,
    ] {
        let p = project(p);
        assert!(!p.id.is_empty() && !p.title.is_empty());
    }
    for v in [
        VERSIONS_CHUNKY_FABRIC,
        VERSIONS_CHUNKY_PAPER,
        VERSIONS_CHUNKY_NEOFORGE,
        VERSIONS_FABRIC_API_FABRIC,
        VERSIONS_LITHIUM_FABRIC,
    ] {
        for v in versions(v) {
            let f = v.primary_file().unwrap();
            assert!(f.hashes.sha512.as_deref().is_some_and(|h| h.len() == 128), "{}", v.id);
            safe_file_name(&f.filename).unwrap();
            // Version environment is a single string in the API.
            assert_eq!(v.environment.len(), 1);
        }
    }
    let s: ApiSearch = serde_json::from_str(SEARCH_FABRIC_CHUNKY).unwrap();
    assert_eq!(s.hits[0].project_id, "fALzjamp");
    assert_eq!(s.total_hits, 5);
}

#[test]
fn sides_from_recorded_projects() {
    // optional/optional, client_or_server_prefers_both: the server can run it alone.
    assert_eq!(side_of(&project(PROJECT_LITHIUM), None, false), Side::Server);
    assert_eq!(side_of(&project(PROJECT_FABRIC_API), None, false), Side::Server);
    // client_only: nothing to do on a dedicated server.
    assert_eq!(side_of(&project(PROJECT_SODIUM), None, false), Side::Client);
    assert_eq!(side_of(&project(PROJECT_LUCKPERMS), None, true), Side::Server);
    // Paper build of Chunky: version environment "unknown", but it is a plugin.
    let chunky = project(PROJECT_CHUNKY);
    let paper = &versions(VERSIONS_CHUNKY_PAPER)[0];
    assert_eq!(paper.environment, ["unknown"]);
    assert_eq!(side_of(&chunky, Some(paper), true), Side::Server);
}

#[test]
fn sides_from_recorded_search_hits() {
    let s: ApiSearch = serde_json::from_str(SEARCH_FABRIC_CHUNKY).unwrap();
    let side = |h: &ApiHit| {
        crate::mods::side::classify(&side_evidence(
            &[],
            &h.environment,
            h.client_side.as_deref(),
            h.server_side.as_deref(),
            false,
        ))
    };
    let by_slug = |slug: &str| s.hits.iter().find(|h| h.slug.as_deref() == Some(slug)).unwrap();
    assert_eq!(side(by_slug("chunky")), Side::Server);
    // ["server_only", "unknown"]: the unknown part does not cancel the explicit one.
    assert_eq!(side(by_slug("chunky-offline")), Side::Server);
    assert_eq!(side(by_slug("chunky-extension")), Side::Server);
    // Empty environment: falls back to client_side/server_side.
    let p: ApiSearch = serde_json::from_str(SEARCH_PAPER_LUCKPERMS).unwrap();
    assert!(p.hits[1].environment.is_empty());
    assert_eq!(side(&p.hits[1]), Side::Server);
}

#[test]
fn unknown_side_is_never_server() {
    let ev = |env: &[&str], c: Option<&str>, s: Option<&str>| {
        let env: Vec<String> = env.iter().map(|s| s.to_string()).collect();
        crate::mods::side::classify(&side_evidence(&[], &env, c, s, false))
    };
    assert_eq!(ev(&[], None, None), Side::Unknown);
    assert_eq!(ev(&["unknown"], Some("unknown"), Some("unknown")), Side::Unknown);
    assert_eq!(ev(&["something_new"], None, None), Side::Unknown);
    // Disagreeing environments say nothing; the old fields decide (here: nothing).
    assert_eq!(
        ev(&["client_only", "server_only"], Some("unknown"), Some("unknown")),
        Side::Unknown
    );
    assert_eq!(
        ev(&["client_only", "server_only"], Some("required"), Some("required")),
        Side::Both
    );
    // The full environment table.
    for (env, want) in [
        ("client_only", Side::Client),
        ("singleplayer_only", Side::Client),
        ("server_only", Side::Server),
        ("dedicated_server_only", Side::Server),
        ("server_only_client_optional", Side::Server),
        ("client_and_server", Side::Both),
        ("client_only_server_optional", Side::Both),
        ("client_or_server", Side::Server),
        ("client_or_server_prefers_both", Side::Server),
    ] {
        assert_eq!(ev(&[env], None, None), want, "{env}");
    }
}

#[test]
fn urls_match_the_recorded_requests() {
    let m = Modrinth::new(Arc::new(FakeFetcher::default()));
    let q = SearchQuery {
        query: "chunky".into(),
        project_type: "mod".into(),
        loaders: vec!["fabric".into()],
        game_version: Some("1.21.1".into()),
        server_usable_only: true,
        offset: 0,
        limit: 20,
    };
    // Exactly what the browser sent (encodeURIComponent) when recording.
    assert_eq!(
        m.search_url(&q),
        "https://api.modrinth.com/v2/search?query=chunky&facets=%5B%5B%22project_type%3Amod%22%5D%2C%5B%22categories%3Afabric%22%5D%2C%5B%22versions%3A1.21.1%22%5D%2C%5B%22server_side!%3Dunsupported%22%5D%5D&limit=20&offset=0"
    );
    assert_eq!(encode_component("a b+c/ä"), "a%20b%2Bc%2F%C3%A4");
}

pub(crate) fn chunky_paper_versions_url() -> &'static str {
    "https://api.modrinth.com/v2/project/fALzjamp/version?loaders=%5B%22paper%22%2C%22spigot%22%2C%22bukkit%22%5D&game_versions=%5B%221.21.1%22%5D"
}

#[test]
fn versions_request_and_conversion() {
    let f = FakeFetcher::default().with(chunky_paper_versions_url(), VERSIONS_CHUNKY_PAPER);
    let m = Modrinth::new(Arc::new(f));
    let list = block_on(m.versions("fALzjamp", &["paper", "spigot", "bukkit"], Some("1.21.1"))).unwrap();
    assert_eq!(list[0].version_number, "1.4.40");
    let mv = to_mod_version(&list[0], "plugins");
    assert_eq!(mv.r#ref.version.as_deref(), Some("P3y2MXnd"));
    assert_eq!(mv.files[0].dest_dir, "plugins");
    assert_eq!(mv.stability, Stability::Release);
    // Paper runs Bukkit/Spigot builds.
    let t = ModTarget {
        game_id: "minecraft-java".into(),
        game_version: Some("1.21.1".into()),
        loader: Some("paper".into()),
    };
    assert!(crate::mods::version::is_compatible(&mv, &t));

    let fabric = versions(VERSIONS_CHUNKY_FABRIC);
    let deps = dependencies(&fabric[0]);
    assert_eq!(deps.len(), 1);
    assert_eq!(deps[0].target.project, "P7dR8mSH");
    assert_eq!(deps[0].kind, DependencyKind::Required);
}

#[test]
fn missing_project_is_source_missing() {
    let m = Modrinth::new(Arc::new(FakeFetcher::default()));
    match block_on(m.project("no-such-project")) {
        Err(Error::Mods { code, .. }) => assert_eq!(code, "mods_source_missing"),
        other => panic!("{other:?}"),
    }
    assert_eq!(block_on(m.version_by_sha1("00")).unwrap(), None);
}

fn file_for(bytes: &[u8], name: &str) -> ApiFile {
    ApiFile {
        hashes: ApiHashes {
            sha1: Some(hex::encode(sha1::Sha1::digest(bytes))),
            sha512: Some(hex::encode(sha2::Sha512::digest(bytes))),
        },
        url: format!("https://cdn.example/{name}"),
        filename: name.into(),
        primary: true,
        size: Some(bytes.len() as u64),
    }
}

#[test]
fn download_verifies_and_reuses_cache() {
    let d = tempfile::tempdir().unwrap();
    let body = b"synthetic jar bytes".to_vec();
    let file = file_for(&body, "a.jar");
    let fetcher = Arc::new(FakeFetcher::default().with(&file.url, body.clone()));
    let m = Modrinth::new(fetcher.clone());
    let got = block_on(m.download(&file, d.path())).unwrap();
    assert_eq!(std::fs::read(&got.path).unwrap(), body);
    assert_eq!(got.sha256, hex::encode(sha2::Sha256::digest(&body)));
    block_on(m.download(&file, d.path())).unwrap();
    assert_eq!(fetcher.hits.lock().unwrap().len(), 1, "second call uses the verified cache");

    // Only SHA-1 known: still verified.
    let mut only_sha1 = file_for(b"other", "b.jar");
    only_sha1.hashes.sha512 = None;
    let m2 = Modrinth::new(Arc::new(FakeFetcher::default().with(&only_sha1.url, b"other".to_vec())));
    block_on(m2.download(&only_sha1, d.path())).unwrap();
}

#[test]
fn download_rejects_wrong_bytes_and_bad_names() {
    let d = tempfile::tempdir().unwrap();
    let file = file_for(b"expected", "a.jar");
    let m = Modrinth::new(Arc::new(FakeFetcher::default().with(&file.url, b"tampered".to_vec())));
    match block_on(m.download(&file, d.path())) {
        Err(Error::Mods { code, .. }) => assert_eq!(code, "mods_hash_mismatch"),
        other => panic!("{other:?}"),
    }
    let left: Vec<_> = std::fs::read_dir(d.path().join("modrinth")).unwrap().collect();
    assert!(left.is_empty(), "the bad download is deleted");

    for bad in ["../x.jar", "a/b.jar", "a\\b.jar", ".hidden.jar", "x.exe", "C:x.jar"] {
        let mut f = file_for(b"x", "x.jar");
        f.filename = bad.into();
        assert!(block_on(m.download(&f, d.path())).is_err(), "{bad}");
    }
}

#[test]
fn block_on_works_inside_a_runtime() {
    // Tauri async commands call the platform from a Tokio worker.
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let v = rt.block_on(async { block_on(async { 42 }) });
    assert_eq!(v, 42);
}
