use std::sync::{Arc, Mutex};
use ugsm_core::adapter::Registry;
use ugsm_core::logging::TopicLogs;
use ugsm_core::paths::{AppPaths, BaseDirs};
use ugsm_core::settings::Settings;
use ugsm_core::storage::Database;

pub struct AppState {
    pub base: BaseDirs,
    pub settings: Mutex<Settings>,
    /// Paths in effect for this session. Directory changes in settings apply
    /// to new data immediately, but the log directory switches on restart.
    pub paths: Mutex<AppPaths>,
    pub registry: Registry,
    pub db: Mutex<Database>,
    pub logs: Arc<TopicLogs>,
    pub settings_recovered: bool,
}

pub fn build_registry(paths: &AppPaths) -> Registry {
    let mut r = Registry::new();
    // Workshop downloads use the shared SteamCMD the installer keeps in `<runtimes>/steamcmd`.
    let workshop = game_project_zomboid::workshop::SystemWorkshop::new(paths.runtimes_dir.join("steamcmd"));
    r.register(Arc::new(game_project_zomboid::ProjectZomboid::with_workshop(Arc::new(
        workshop,
    ))));
    #[cfg(feature = "test-game")]
    r.register(Arc::new(ugsm_core::adapter::test_game::TestGame::new()));
    r
}
