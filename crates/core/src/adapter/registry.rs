//! Registry of compiled-in adapters.

use super::{Capabilities, GameAdapter, GameDescriptor, capabilities_of};
use crate::{Error, Result};
use serde::Serialize;
use std::sync::Arc;

#[derive(Default, Clone)]
pub struct Registry {
    adapters: Vec<Arc<dyn GameAdapter>>,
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
        self.adapters
            .iter()
            .find(|a| a.descriptor().id == id)
            .ok_or_else(|| Error::UnknownGame(id.to_owned()))
    }

    pub fn capabilities(&self, id: &str) -> Result<Capabilities> {
        Ok(capabilities_of(self.get(id)?.as_ref()))
    }

    pub fn summaries(&self) -> Vec<GameSummary> {
        self.adapters
            .iter()
            .map(|a| GameSummary {
                descriptor: a.descriptor().clone(),
                accent_hex: a.descriptor().accent.hex(),
                capabilities: capabilities_of(a.as_ref()).names(),
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.adapters.len()
    }

    pub fn is_empty(&self) -> bool {
        self.adapters.is_empty()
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
    #[should_panic(expected = "duplicate")]
    fn duplicate_ids_panic() {
        let mut r = Registry::new();
        r.register(Arc::new(TestGame::new()));
        r.register(Arc::new(TestGame::new()));
    }
}
