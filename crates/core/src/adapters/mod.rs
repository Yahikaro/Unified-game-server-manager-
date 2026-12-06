//! Built-in game adapters.

pub mod minecraft;

use crate::adapter::Registry;
use std::sync::Arc;

/// Register every built-in adapter that is complete enough to ship.
pub fn register_builtin(r: &mut Registry) {
    r.register(Arc::new(minecraft::MinecraftJava::new()));
}
