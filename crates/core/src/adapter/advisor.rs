//! Auto-configuration advisor: looks at this computer and the server settings
//! and suggests changes with a reason. It never writes anything itself: the UI
//! shows each suggestion as "current → suggested, because …" and the user
//! decides whether to apply it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::ResourceProfile;

/// What the advisor knows about the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemInfo {
    pub total_ram_mb: u64,
    pub logical_cpus: u32,
    /// `None` when the OS does not report it.
    pub physical_cpus: Option<u32>,
}

/// RAM kept for Windows and everything else running next to the server.
pub const OS_RESERVE_MB: u64 = 2048;
/// Never suggest giving one server more than this share of total RAM.
const MAX_SHARE: f64 = 0.75;
const STEP_MB: u64 = 512;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recommendation {
    /// Config field id the suggestion is about.
    pub field: String,
    pub current: Value,
    /// Equal to `current` for a warning that has no setting to change.
    pub suggested: Value,
    /// Localization key of the explanation (`advisor.<reason>`).
    pub reason_key: String,
    /// Values for placeholders in the explanation.
    pub args: BTreeMap<String, Value>,
}

pub trait Advisor: Send + Sync {
    /// Suggestions for the given settings. `values` holds every config field.
    fn advise(&self, variant: Option<&str>, values: &BTreeMap<String, Value>, sys: &SystemInfo) -> Vec<Recommendation>;
}

/// Largest memory a single server should get on this machine.
pub fn memory_budget_mb(sys: &SystemInfo) -> u64 {
    let by_reserve = sys.total_ram_mb.saturating_sub(OS_RESERVE_MB);
    let by_share = (sys.total_ram_mb as f64 * MAX_SHARE) as u64;
    round_down(by_reserve.min(by_share))
}

fn round_down(mb: u64) -> u64 {
    mb / STEP_MB * STEP_MB
}

fn round_up(mb: u64) -> u64 {
    mb.div_ceil(STEP_MB) * STEP_MB
}

/// Memory the game wants for `players` according to its profile, plus `extra_mb`
/// (for example mods), rounded up to 512 MB.
pub fn memory_need_mb(profile: &ResourceProfile, players: u64, extra_mb: u64) -> u64 {
    let by_players = profile.min_ram_mb as u64 + profile.ram_per_player_mb as u64 * players;
    round_up((profile.recommended_ram_mb as u64).max(by_players) + extra_mb)
}

/// Shared rule for a memory field: suggest more when the server is likely to
/// run short, less when it would starve the rest of the system.
pub fn memory_rule(
    field: &str,
    current_mb: u64,
    profile: &ResourceProfile,
    players: u64,
    extra_mb: u64,
    sys: &SystemInfo,
) -> Option<Recommendation> {
    let budget = memory_budget_mb(sys);
    let need = memory_need_mb(profile, players, extra_mb);
    let args = |pairs: &[(&str, Value)]| pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let rec = |suggested: u64, reason: &str, a: BTreeMap<String, Value>| Recommendation {
        field: field.into(),
        current: json!(current_mb),
        suggested: json!(suggested),
        reason_key: format!("advisor.{reason}"),
        args: a,
    };
    let total = json!(sys.total_ram_mb);

    if budget < profile.min_ram_mb as u64 {
        // No setting would make this work well; warn without proposing a change.
        return Some(rec(
            current_mb,
            "memory_insufficient",
            args(&[("total", total), ("min", json!(profile.min_ram_mb))]),
        ));
    }
    if current_mb > budget {
        return Some(rec(
            budget,
            "memory_too_much",
            args(&[("total", total), ("reserve", json!(OS_RESERVE_MB))]),
        ));
    }
    let target = need.min(budget);
    if current_mb + STEP_MB <= target {
        let reason = if extra_mb > 0 {
            "memory_too_little_mods"
        } else {
            "memory_too_little"
        };
        return Some(rec(target, reason, args(&[("players", json!(players)), ("total", total)])));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: ResourceProfile = ResourceProfile {
        min_ram_mb: 1024,
        recommended_ram_mb: 4096,
        ram_per_player_mb: 150,
        min_disk_mb: 1024,
    };

    fn sys(gb: u64) -> SystemInfo {
        SystemInfo {
            total_ram_mb: gb * 1024,
            logical_cpus: 8,
            physical_cpus: Some(4),
        }
    }

    #[test]
    fn budget_keeps_reserve_and_share() {
        assert_eq!(memory_budget_mb(&sys(16)), 12288); // 75% of 16 GB
        assert_eq!(memory_budget_mb(&sys(4)), 2048); // 4 GB - 2 GB reserve
    }

    #[test]
    fn suggests_more_for_many_players() {
        let r = memory_rule("memory_mb", 2048, &PROFILE, 40, 0, &sys(32)).unwrap();
        assert_eq!(r.suggested, json!(7168)); // 1024 + 40*150 = 7024 → 7168
        assert_eq!(r.reason_key, "advisor.memory_too_little");
    }

    #[test]
    fn suggestion_capped_by_budget() {
        let r = memory_rule("memory_mb", 2048, &PROFILE, 40, 0, &sys(8)).unwrap();
        assert_eq!(r.suggested, json!(6144));
    }

    #[test]
    fn suggests_less_when_starving_system() {
        let r = memory_rule("memory_mb", 7000, &PROFILE, 10, 0, &sys(8)).unwrap();
        assert_eq!(r.suggested, json!(6144));
        assert_eq!(r.reason_key, "advisor.memory_too_much");
    }

    #[test]
    fn silent_when_settings_are_fine() {
        assert!(memory_rule("memory_mb", 4096, &PROFILE, 10, 0, &sys(16)).is_none());
        assert!(memory_rule("memory_mb", 6144, &PROFILE, 10, 0, &sys(16)).is_none());
    }

    #[test]
    fn too_small_machine_is_reported() {
        let tiny = SystemInfo {
            total_ram_mb: 2048,
            logical_cpus: 2,
            physical_cpus: None,
        };
        let r = memory_rule("memory_mb", 2048, &PROFILE, 10, 0, &tiny).unwrap();
        assert_eq!(r.reason_key, "advisor.memory_insufficient");
    }
}
