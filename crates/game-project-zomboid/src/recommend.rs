//! Automatic configuration: memory recommendation for `-Xmx`.
//!
//! Inputs are measured by the core (generic system probe); this module turns them into a
//! PZ-specific recommendation with reasons. It never writes anything: the UI shows the result,
//! the user confirms, and only then the core changes the instance config.
//!
//! Baseline from community hosting guides for Build 42 (2026): vanilla 1–4 players ≈ 4–6 GB,
//! 4–8 players ≈ 6–8 GB, 8–16 ≈ 8–12 GB; light mods +2–4 GB, heavy mods +4–8 GB.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemSnapshot {
    pub total_ram_mb: u64,
    /// Currently available physical memory (already excludes other running apps).
    pub available_ram_mb: u64,
    pub logical_cpus: u32,
    /// Is the PZ game client running / expected to run on the same PC (playing on own server)?
    pub game_client_on_same_pc: bool,
    /// Memory already promised to other UGSM servers that are running.
    pub other_servers_ram_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Workload {
    pub max_players: u32,
    pub enabled_mods: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Reason {
    /// Localization key `pz.recommend.<code>`.
    pub code: &'static str,
    pub value_mb: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MemoryRecommendation {
    pub memory_mb: u32,
    /// Desired value before capping by the PC's capacity.
    pub desired_mb: u32,
    /// The PC cannot give the desired amount without starving Windows/other apps.
    pub constrained: bool,
    /// Below the practical minimum for this workload: expect lag/crashes.
    pub below_minimum: bool,
    pub reasons: Vec<Reason>,
}

const MIN_MB: u64 = 3072;
/// Reserved for Windows and background apps.
const OS_RESERVE_MB: u64 = 3072;
/// Typical B42 client footprint with mods (the user's own game on the same PC).
const CLIENT_RESERVE_MB: u64 = 8192;

pub fn recommend_memory(sys: &SystemSnapshot, w: &Workload) -> MemoryRecommendation {
    let mut reasons = Vec::new();
    let players = w.max_players.max(1) as u64;
    let base: u64 = match players {
        0..=4 => 4096,
        5..=8 => 6144,
        9..=16 => 8192,
        17..=32 => 10240,
        _ => 12288,
    };
    reasons.push(Reason {
        code: "players_base",
        value_mb: Some(base),
    });
    let mods_extra: u64 = match w.enabled_mods {
        0 => 0,
        1..=20 => 1024,
        21..=60 => 2048,
        61..=120 => 4096,
        _ => 6144,
    };
    if mods_extra > 0 {
        reasons.push(Reason {
            code: "mods_extra",
            value_mb: Some(mods_extra),
        });
    }
    let desired = base + mods_extra;

    // What the PC can afford: total minus OS reserve, own client and other servers.
    let mut budget = sys.total_ram_mb.saturating_sub(OS_RESERVE_MB);
    reasons.push(Reason {
        code: "os_reserve",
        value_mb: Some(OS_RESERVE_MB),
    });
    if sys.game_client_on_same_pc {
        budget = budget.saturating_sub(CLIENT_RESERVE_MB);
        reasons.push(Reason {
            code: "client_reserve",
            value_mb: Some(CLIENT_RESERVE_MB),
        });
    }
    if sys.other_servers_ram_mb > 0 {
        budget = budget.saturating_sub(sys.other_servers_ram_mb);
        reasons.push(Reason {
            code: "other_servers",
            value_mb: Some(sys.other_servers_ram_mb),
        });
    }
    // Also cap by memory that is free right now (minus a 1 GB margin): Java reserves the heap lazily,
    // but promising more than is free leads to swapping as soon as the world loads.
    let avail_cap = sys.available_ram_mb.saturating_sub(1024);
    if avail_cap < budget {
        budget = avail_cap;
        reasons.push(Reason {
            code: "available_now",
            value_mb: Some(sys.available_ram_mb),
        });
    }
    let mut mem = desired.min(budget);
    let constrained = mem < desired;
    if constrained {
        reasons.push(Reason {
            code: "capped",
            value_mb: Some(mem),
        });
    }
    let below_minimum = mem < MIN_MB;
    if below_minimum {
        reasons.push(Reason {
            code: "below_minimum",
            value_mb: Some(MIN_MB),
        });
        mem = mem.max(2048);
    }
    // Round down to 512 MB.
    let mem = (mem / 512) * 512;
    MemoryRecommendation {
        memory_mb: mem as u32,
        desired_mb: desired as u32,
        constrained,
        below_minimum,
        reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sys(total: u64, avail: u64, client: bool) -> SystemSnapshot {
        SystemSnapshot {
            total_ram_mb: total,
            available_ram_mb: avail,
            logical_cpus: 8,
            game_client_on_same_pc: client,
            other_servers_ram_mb: 0,
        }
    }

    #[test]
    fn roomy_pc() {
        let r = recommend_memory(
            &sys(32768, 24000, false),
            &Workload {
                max_players: 8,
                enabled_mods: 0,
            },
        );
        assert_eq!(r.memory_mb, 6144);
        assert!(!r.constrained);
    }

    #[test]
    fn heavy_mods_with_own_client() {
        // 32 GB PC, ~90 mods, 12 players, playing on the same PC
        let r = recommend_memory(
            &sys(32768, 20000, true),
            &Workload {
                max_players: 12,
                enabled_mods: 90,
            },
        );
        assert_eq!(r.desired_mb, 8192 + 4096);
        assert!(r.memory_mb <= (32768 - 3072 - 8192) as u32);
        assert!(r.reasons.iter().any(|x| x.code == "client_reserve"));
    }

    #[test]
    fn small_pc_never_takes_everything() {
        let r = recommend_memory(
            &sys(8192, 5000, true),
            &Workload {
                max_players: 4,
                enabled_mods: 10,
            },
        );
        assert!(r.below_minimum);
        assert!(r.memory_mb as u64 <= 8192 - 3072);
        assert_eq!(r.memory_mb % 512, 0);
    }
}
