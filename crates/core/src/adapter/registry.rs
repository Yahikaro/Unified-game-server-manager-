//! Registry of adapters: compiled-in ones, plus adapters built from game
//! packages that can be added or removed while the app runs.

use super::{Capabilities, GameAdapter, GameDescriptor, capabilities_of};
use crate::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

#[derive(Default, Clone)]
pub struct Registry {
    adapters: Vec<Arc<dyn GameAdapter>>,
    /// Shared between clones, so a package installed through one handle is
    /// visible everywhere.
    dynamic: Arc<Dynamic>,
}

/// Append-only storage keeps `&Arc<dyn GameAdapter>` returned by [`Registry::get`]
/// valid while other threads add packages; `active` says which entry is
/// current for an id. Replaced entries stay allocated (a few hundred bytes
/// per package update per session).
#[derive(Default)]
struct Dynamic {
    items: boxcar::Vec<Arc<dyn GameAdapter>>,
    active: RwLock<BTreeMap<String, usize>>,
}

/// What the library screen needs to know about a game.
#[derive(Debug, Clone, Serialize)]
pub struct GameSummary {
    #[serde(flatten)]
    pub descriptor: GameDescriptor,
    pub accent_hex: String,
    pub capabilities: Vec<&'static str>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an adapter. Panics on duplicate ids: that is a programming
    /// error caught by tests, not a runtime condition.
    pub fn register(&mut self, adapter: Arc<dyn GameAdapter>) {
        let id = adapter.descriptor().id.clone();
        assert!(self.get(&id).is_err(), "duplicate game adapter id: {id}");
        self.adapters.push(adapter);
    }

    pub fn get(&self, id: &str) -> Result<&Arc<dyn GameAdapter>> {
        if let Some(a) = self.adapters.iter().find(|a| a.descriptor().id == id) {
            return Ok(a);
        }
        let index = self.dynamic.active.read().unwrap_or_else(|p| p.into_inner()).get(id).copied();
        index
            .and_then(|i| self.dynamic.items.get(i))
            .ok_or_else(|| Error::UnknownGame(id.to_owned()))
    }

    /// Ids of compiled-in adapters.
    pub fn builtin_ids(&self) -> Vec<String> {
        self.adapters.iter().map(|a| a.descriptor().id.clone()).collect()
    }

    /// Add or replace a package adapter. Compiled-in adapters cannot be
    /// shadowed by a package.
    pub fn register_dynamic(&self, adapter: Arc<dyn GameAdapter>) -> Result<()> {
        let id = adapter.descriptor().id.clone();
        if self.adapters.iter().any(|a| a.descriptor().id == id) {
            return Err(Error::InvalidInput {
                field: "package",
                reason: format!("{id} is built into the app"),
            });
        }
        let mut active = self.dynamic.active.write().unwrap_or_else(|p| p.into_inner());
        let index = self.dynamic.items.push(adapter);
        active.insert(id, index);
        Ok(())
    }

    pub fn unregister_dynamic(&self, id: &str) {
        self.dynamic.active.write().unwrap_or_else(|p| p.into_inner()).remove(id);
    }

    fn all(&self) -> Vec<Arc<dyn GameAdapter>> {
        let mut out = self.adapters.clone();
        let active = self.dynamic.active.read().unwrap_or_else(|p| p.into_inner());
        out.extend(active.values().filter_map(|&i| self.dynamic.items.get(i).cloned()));
        out
    }

    pub fn capabilities(&self, id: &str) -> Result<Capabilities> {
        Ok(capabilities_of(self.get(id)?.as_ref()))
    }

    pub fn summaries(&self) -> Vec<GameSummary> {
        self.all()
            .iter()
            .map(|a| GameSummary {
                descriptor: a.descriptor().clone(),
                accent_hex: a.descriptor().accent.hex(),
                capabilities: capabilities_of(a.as_ref()).names(),
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.adapters.len() + self.dynamic.active.read().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::test_game::TestGame;

    #[test]
    fn lookup_and_capabilities() {
        let mut r = Registry::new();
        r.register(Arc::new(TestGame::new()));
        let caps = r.capabilities("test-game").unwrap();
        assert!(caps.contains(Capabilities::LIFECYCLE | Capabilities::CONFIG | Capabilities::CONSOLE_INPUT));
        assert!(caps.contains(Capabilities::MODS), "test-game implements ModPlatform");
        assert!(
            !caps.contains(Capabilities::RCON),
            "capabilities without an implementation are never claimed"
        );
        assert_eq!(r.get("nope").err().unwrap().code(), "unknown_game");
        let s = &r.summaries()[0];
        assert_eq!(s.accent_hex, "#6c8cff");
        assert!(s.capabilities.contains(&"SAFE_SAVE"));
    }

    #[test]
    #[cfg(feature = "net")]
    fn packages_can_be_added_replaced_and_removed_at_runtime() {
        let mut r = Registry::new();
        r.register(Arc::new(TestGame::new()));
        let shared = r.clone();
        // A package may not take over a compiled-in id.
        assert!(r.register_dynamic(Arc::new(TestGame::new())).is_err());

        let pkg = crate::catalog::package::GamePackage::parse(crate::catalog::tests::TERRARIA_PACKAGE.as_bytes()).unwrap();
        let first = crate::catalog::declarative::DeclarativeAdapter::new(pkg.clone());
        shared.register_dynamic(Arc::new(first)).unwrap();
        let held = r.get("terraria").unwrap().clone();
        assert_eq!(r.len(), 2);
        assert!(r.summaries().iter().any(|s| s.descriptor.id == "terraria"));
        assert!(r.builtin_ids() == vec!["test-game".to_string()]);

        let mut newer = pkg;
        newer.version = "9.0.0".into();
        r.register_dynamic(Arc::new(crate::catalog::declarative::DeclarativeAdapter::new(newer)))
            .unwrap();
        assert_eq!(r.get("terraria").unwrap().descriptor().adapter_version, "9.0.0");
        assert_eq!(held.descriptor().adapter_version, "1.0.0", "old handles stay valid");
        assert_eq!(r.len(), 2);

        r.unregister_dynamic("terraria");
        assert_eq!(shared.get("terraria").err().unwrap().code(), "unknown_game");
        assert_eq!(r.len(), 1);
    }

    #[test]
    #[should_panic(expected = "duplicate")]
    fn duplicate_ids_panic() {
        let mut r = Registry::new();
        r.register(Arc::new(TestGame::new()));
        r.register(Arc::new(TestGame::new()));
    }
}
