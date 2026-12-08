//! Built-in game adapters.

pub mod minecraft;
pub mod valheim;

use crate::adapter::Registry;
use std::sync::Arc;

/// Register every built-in adapter that is complete enough to ship.
pub fn register_builtin(r: &mut Registry) {
    r.register(Arc::new(minecraft::MinecraftJava::new()));
    r.register(Arc::new(valheim::Valheim::new()));
}
