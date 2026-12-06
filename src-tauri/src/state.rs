use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use ugsm_core::adapter::Registry;
use ugsm_core::logging::TopicLogs;
use ugsm_core::paths::{AppPaths, BaseDirs};
use ugsm_core::servers::ServerManager;
use ugsm_core::settings::Settings;
use ugsm_core::storage::Database;

pub struct AppState {
    pub base: BaseDirs,
    pub settings: Mutex<Settings>,
    /// Paths in effect for this session. Directory changes in settings apply
    /// to new data immediately, but the log directory switches on restart.
    pub paths: Mutex<AppPaths>,
    pub manager: ServerManager,
    pub db: Mutex<Database>,
    /// Live connections to running servers' hosts.
    pub live: crate::servers::Live,
    /// Running installations, by server id, with their cancel flags.
    pub installs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub host_exe: std::path::PathBuf,
    pub logs: Arc<TopicLogs>,
    pub settings_recovered: bool,
    /// Game catalog and installed game packages.
    pub catalog: ugsm_core::catalog::store::CatalogStore,
    pub packages: Mutex<std::collections::BTreeMap<String, ugsm_core::catalog::package::GamePackage>>,
}

pub fn build_registry(paths: &AppPaths) -> Registry {
    let mut r = Registry::new();
    ugsm_core::adapters::register_builtin(&mut r);
    // Workshop downloads use the shared SteamCMD the installer keeps in `<runtimes>/steamcmd`.
    let workshop = game_project_zomboid::workshop::SystemWorkshop::new(paths.runtimes_dir.join("steamcmd"));
    r.register(Arc::new(game_project_zomboid::ProjectZomboid::with_workshop(Arc::new(
        workshop,
    ))));
    #[cfg(feature = "test-game")]
    r.register(Arc::new(ugsm_core::adapter::test_game::TestGame::new()));
    r
}
