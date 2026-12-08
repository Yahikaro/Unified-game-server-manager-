//! ServerManager end to end: create → install → start in a real host → stop.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use ugsm_core::adapter::lifecycle::ServerStatus;
use ugsm_core::adapter::{Registry, test_game::TestGame};
use ugsm_core::host_client::HostConnection;
use ugsm_core::host_protocol::{Event, Request};
use ugsm_core::paths::{AppPaths, BaseDirs};
use ugsm_core::servers::{CreateRequest, ServerManager};
use ugsm_core::storage::Database;

struct NoNet;
impl ugsm_core::net::Fetcher for NoNet {
    fn get_bytes<'a>(&'a self, url: &'a str) -> ugsm_core::net::BoxFuture<'a, Result<Vec<u8>, ugsm_core::net::NetError>> {
        Box::pin(async move {
            Err(ugsm_core::net::NetError::Status {
                url: url.into(),
                status: 599,
            })
        })
    }
    fn download<'a>(
        &'a self,
        url: &'a str,
        _: &'a std::path::Path,
        _: ugsm_core::net::Progress<'a>,
    ) -> ugsm_core::net::BoxFuture<'a, Result<u64, ugsm_core::net::NetError>> {
        Box::pin(async move {
            Err(ugsm_core::net::NetError::Status {
                url: url.into(),
                status: 599,
            })
        })
    }
}

#[tokio::test]
async fn create_install_start_stop() {
    let dir = tempfile::tempdir().unwrap();
    let base = BaseDirs {
        roaming: dir.path().join("roaming"),
        local: dir.path().join("local"),
        documents: dir.path().join("docs"),
    };
    let paths = AppPaths::resolve(&base, &Default::default());
    let db = Mutex::new(Database::open_in_memory().unwrap());
    let mut registry = Registry::new();
    registry.register(Arc::new(TestGame::new()));
    let mgr = ServerManager {
        registry,
        fetcher: Arc::new(NoNet),
    };

    let req = CreateRequest {
        game_id: "test-game".into(),
        name: "Мой сервер".into(),
        version: None,
        variant: None,
        config: BTreeMap::from([("max_players".into(), serde_json::json!(4))]),
        accepted_agreements: vec![],
        root: None,
    };
    let prepared = mgr.prepare(&paths, &req).await.unwrap();
    assert!(prepared.root.ends_with("UGSM Servers/Мой сервер"));
    mgr.install(&db, &paths, &prepared, &req.config, &AtomicBool::new(false), &|_| {})
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(prepared.root.join("server.properties")).unwrap(),
        "max-players=4\nport=27000\n"
    );

    // The test game runs `<root>/fake-server`.
    let exe = format!("fake-server{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-server"), prepared.root.join(exe)).unwrap();

    let id = prepared.instance.id.clone();
    mgr.start(&db, &paths, std::path::Path::new(env!("CARGO_BIN_EXE_ugsm-host")), &id)
        .unwrap();
    assert_eq!(db.lock().unwrap().runtimes().unwrap().len(), 1);

    let t = Duration::from_secs(15);
    let (mut c, hello) = HostConnection::connect(&id, t).await.unwrap();
    // The server may already be running by the time we connect; then Hello carries it.
    let running_at_hello = matches!(
        hello,
        Event::Hello {
            status: ServerStatus::Running,
            ..
        }
    );
    if !running_at_hello {
        c.wait_for(t, |e| {
            matches!(
                e,
                Event::Status {
                    status: ServerStatus::Running
                }
            )
        })
        .await
        .unwrap();
    }
    c.send(&Request::Stop).await.unwrap();
    let ex = c.wait_for(t, |e| matches!(e, Event::Exited { .. })).await.unwrap();
    assert_eq!(
        ex,
        Event::Exited {
            code: Some(0),
            expected: true
        }
    );
    assert!(paths.logs_dir.join("servers").join(&id).join("console.log").exists());
}

#[tokio::test]
async fn registered_server_is_listed_and_incomplete_until_installed() {
    let dir = tempfile::tempdir().unwrap();
    let base = BaseDirs {
        roaming: dir.path().join("roaming"),
        local: dir.path().join("local"),
        documents: dir.path().join("docs"),
    };
    let paths = AppPaths::resolve(&base, &Default::default());
    let db = Mutex::new(Database::open_in_memory().unwrap());
    let mut registry = Registry::new();
    registry.register(Arc::new(TestGame::new()));
    let mgr = ServerManager {
        registry,
        fetcher: Arc::new(NoNet),
    };
    let req = CreateRequest {
        game_id: "test-game".into(),
        name: "Недоустановленный".into(),
        version: None,
        variant: None,
        config: BTreeMap::new(),
        accepted_agreements: vec![],
        root: None,
    };
    let prepared = mgr.prepare(&paths, &req).await.unwrap();
    mgr.register(&db, &prepared, &req).unwrap();
    // In the list right away, marked unfinished, request kept for "continue".
    assert!(db.lock().unwrap().server(&prepared.instance.id).unwrap().is_some());
    assert!(ugsm_core::servers::is_incomplete(&prepared.root));
    assert_eq!(ugsm_core::servers::pending_install(&prepared.root).unwrap(), req);

    // Continuing keeps the id and the folder even though the folder is not empty.
    let again = mgr
        .prepare_resume(&paths, &req, &prepared.instance.id, &prepared.root)
        .await
        .unwrap();
    assert_eq!(again.instance.id, prepared.instance.id);
    assert_eq!(again.root, prepared.root);

    mgr.install(&db, &paths, &again, &req.config, &AtomicBool::new(false), &|_| {})
        .await
        .unwrap();
    assert!(!ugsm_core::servers::is_incomplete(&prepared.root));
    assert_eq!(db.lock().unwrap().servers().unwrap().len(), 1);
}
