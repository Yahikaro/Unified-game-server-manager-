//! `MODS` capability: the contract between the generic mod infrastructure
//! (`crate::mods`) and a game adapter. See `docs/architecture/09-modding.md`.
//!
//! The adapter knows the game: where mods live, how to read their metadata,
//! which sources fit and how a change maps to files. The core knows the rest:
//! dependency checks, load-order solving, collections, history, the backup
//! before a change and rollback when applying fails.

use crate::Result;
use crate::instance::InstanceManifest;
use crate::mods::model::*;
use std::path::PathBuf;

/// Everything an adapter needs to look at one server's mods.
#[derive(Debug, Clone)]
pub struct ModContext {
    pub instance_root: PathBuf,
    pub manifest: InstanceManifest,
    /// Shared download cache (`<temp>/mods`); files are put there before the
    /// server directory is touched.
    pub cache_dir: PathBuf,
}

impl ModContext {
    pub fn target(&self) -> ModTarget {
        ModTarget {
            game_id: self.manifest.game_id.clone(),
            game_version: self.manifest.version.game.clone(),
            loader: self.manifest.version.loader.as_ref().map(|l| l.kind.clone()),
        }
    }
}

pub trait ModPlatform: Send + Sync {
    /// Sources this game can install from (`modrinth`, `steam-workshop`, `local`…).
    fn sources(&self) -> Vec<ModSourceId>;

    /// Whether the game has a real, user-controlled load order (PZ `Mods=`).
    /// Minecraft loaders resolve order themselves, so they return `false`.
    fn supports_load_order(&self) -> bool {
        false
    }

    /// Scan the server and return its mods, in current load order when the game has one.
    fn installed(&self, ctx: &ModContext) -> Result<Vec<InstalledMod>>;

    /// Versions of a project compatible with the server, newest first.
    /// Empty when the source offers no version choice (Workshop: always latest).
    fn versions(&self, _ctx: &ModContext, _key: &ModKey) -> Result<Vec<ModVersion>> {
        Ok(Vec::new())
    }

    /// Find installable projects for this server (filtered to its game
    /// version and loader). Sources without search return `Unsupported`.
    fn search(&self, _ctx: &ModContext, _query: &ModSearch) -> Result<ModSearchPage> {
        Err(crate::Error::Unsupported("mods.search"))
    }

    /// Turn requested changes into file operations. Must not modify the server
    /// directory; may download into `ctx.cache_dir`. The core adds its own
    /// dependency/conflict issues on top of the adapter's.
    fn plan(&self, ctx: &ModContext, installed: &[InstalledMod], changes: &[ModChange]) -> Result<ApplyPlan>;

    /// Plan for writing a new load order. Only called when `supports_load_order`.
    fn plan_load_order(&self, _ctx: &ModContext, _installed: &[InstalledMod], _order: &[ModKey]) -> Result<ApplyPlan> {
        Err(crate::Error::Unsupported("mods.load_order"))
    }
}
