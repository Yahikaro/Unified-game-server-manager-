//! Version comparison and update detection.

use crate::mods::model::{InstalledMod, ModKey, ModTarget, ModVersion, Stability};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// A parsed, lenient semver-like label.
struct Label<'a> {
    core: Vec<&'a str>,
    pre: Option<Vec<&'a str>>,
}

fn parse(label: &str) -> Option<Label<'_>> {
    let s = label.trim();
    let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
    if !s.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    // Build metadata never affects precedence.
    let s = s.split_once('+').map_or(s, |(head, _)| head);
    let core_end = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let (core, rest) = s.split_at(core_end);
    let core = core.split('.').collect();
    // `1.0-beta.2` and also lenient `1.0beta2` / `1.0_rc1`: anything after the
    // numeric core is a pre-release tag.
    let rest = rest.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let pre = (!rest.is_empty()).then(|| rest.split(['.', '-']).flat_map(split_digit_runs).collect());
    Some(Label { core, pre })
}

/// Split a pre-release identifier where digits meet non-digits, so that
/// `rc10` compares after `rc2` (`[rc, 10]` vs `[rc, 2]`).
fn split_digit_runs(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let b = s.as_bytes();
    for i in 1..b.len() {
        if b[i].is_ascii_digit() != b[i - 1].is_ascii_digit() {
            out.push(&s[start..i]);
            start = i;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Compare two decimal digit strings of any length without overflow.
fn cmp_numeric(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn is_numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn cmp_pre_ident(a: &str, b: &str) -> Ordering {
    match (is_numeric(a), is_numeric(b)) {
        (true, true) => cmp_numeric(a, b),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

/// Compare two human version labels, leniently and semver-like.
///
/// * a leading `v`/`V` is ignored; everything after `+` (build metadata) is ignored;
/// * numeric dot segments compare numerically, missing segments count as 0
///   (`1.2` == `1.2.0`);
/// * a pre-release tag (after `-`, or any non-numeric tail such as `1.0beta`)
///   is lower than the release and is compared identifier by identifier:
///   numeric < alphanumeric, numerics numerically, others lexically, and a
///   shorter list of equal identifiers is lower. Leniently, an identifier is
///   also split where digits meet letters (`rc10` > `rc2`).
///
/// Returns `None` if either label does not start with a digit after `v`.
pub fn compare_labels(a: &str, b: &str) -> Option<Ordering> {
    let (a, b) = (parse(a)?, parse(b)?);
    let n = a.core.len().max(b.core.len());
    for i in 0..n {
        let x = a.core.get(i).copied().unwrap_or("0");
        let y = b.core.get(i).copied().unwrap_or("0");
        let o = cmp_numeric(x, y);
        if o != Ordering::Equal {
            return Some(o);
        }
    }
    Some(match (&a.pre, &b.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => x
            .iter()
            .zip(y.iter())
            .map(|(p, q)| cmp_pre_ident(p, q))
            .find(|o| *o != Ordering::Equal)
            .unwrap_or_else(|| x.len().cmp(&y.len())),
    })
}

/// Whether a version fits the target. A version that declares no game
/// versions (or no loaders) has no constraint there and is compatible.
pub fn is_compatible(v: &ModVersion, t: &ModTarget) -> bool {
    let game_ok = match &t.game_version {
        Some(gv) if !v.game_versions.is_empty() => v.game_versions.iter().any(|g| g == gv),
        _ => true,
    };
    let loader_ok = match &t.loader {
        Some(l) if !v.loaders.is_empty() => v.loaders.iter().any(|x| loader_runs(l, x)),
        _ => true,
    };
    game_ok && loader_ok
}

/// Whether a server running `server` loader can load content made for `content`.
/// Besides an exact match: Paper runs Spigot and Bukkit plugins, Purpur runs
/// Paper ones too, Quilt runs Fabric mods.
pub fn loader_runs(server: &str, content: &str) -> bool {
    let (s, c) = (server.to_ascii_lowercase(), content.to_ascii_lowercase());
    s == c
        || matches!(
            (s.as_str(), c.as_str()),
            ("paper", "spigot" | "bukkit") | ("purpur", "paper" | "spigot" | "bukkit") | ("quilt", "fabric")
        )
}

/// Newest-first ordering: by label when both parse and differ, otherwise by
/// publication time (a known time is newer than an unknown one).
fn newer(a: &ModVersion, b: &ModVersion) -> Ordering {
    match compare_labels(&a.version_label, &b.version_label) {
        Some(o) if o != Ordering::Equal => o,
        _ => a.published_at.cmp(&b.published_at),
    }
}

/// The newest version compatible with the target. Beta/alpha versions are
/// skipped unless `allow_unstable`. On a full tie the earlier one in the
/// input wins.
pub fn latest_compatible<'a>(versions: &'a [ModVersion], t: &ModTarget, allow_unstable: bool) -> Option<&'a ModVersion> {
    versions
        .iter()
        .filter(|v| allow_unstable || v.stability == Stability::Release)
        .filter(|v| is_compatible(v, t))
        .fold(None, |best: Option<&ModVersion>, v| match best {
            Some(b) if newer(v, b) != Ordering::Greater => Some(b),
            _ => Some(v),
        })
}

/// An available update for an installed mod.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub key: ModKey,
    /// Installed version label, if known.
    pub current: Option<String>,
    pub latest: ModVersion,
}

/// The update to offer for `installed`, if any. Never offers the installed
/// version itself, and never a downgrade or same-label version when both
/// labels can be compared.
pub fn update_for(installed: &InstalledMod, versions: &[ModVersion], t: &ModTarget, allow_unstable: bool) -> Option<UpdateInfo> {
    let latest = latest_compatible(versions, t, allow_unstable)?;
    if latest.r#ref.version.is_some() && latest.r#ref.version == installed.r#ref.version {
        return None;
    }
    if let Some(cur) = &installed.version_label
        && let Some(o) = compare_labels(&latest.version_label, cur)
        && o != Ordering::Greater
    {
        return None;
    }
    Some(UpdateInfo {
        key: installed.r#ref.key(),
        current: installed.version_label.clone(),
        latest: latest.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::model::{ClientDelivery, ModRef, ModSourceId, Origin, Side};
    use Ordering::*;

    #[test]
    fn compare_basic() {
        assert_eq!(compare_labels("1.2.3", "1.2.3"), Some(Equal));
        assert_eq!(compare_labels("1.2.3", "1.2.4"), Some(Less));
        assert_eq!(compare_labels("1.10.0", "1.9.9"), Some(Greater));
        assert_eq!(compare_labels("2", "1.99"), Some(Greater));
        assert_eq!(compare_labels("1.2", "1.2.0"), Some(Equal));
        assert_eq!(compare_labels("1.2", "1.2.0.1"), Some(Less));
        assert_eq!(compare_labels("01.002", "1.2"), Some(Equal));
    }

    #[test]
    fn compare_prefix_and_build() {
        assert_eq!(compare_labels("v1.2.3", "1.2.3"), Some(Equal));
        assert_eq!(compare_labels("V2.0", "v1.0"), Some(Greater));
        assert_eq!(compare_labels("1.2.0+mc1.21", "1.2.0+mc1.20.1"), Some(Equal));
        assert_eq!(compare_labels("1.2.1+mc1.20", "1.2.0+mc1.21"), Some(Greater));
    }

    #[test]
    fn compare_prerelease() {
        assert_eq!(compare_labels("1.0.0-alpha", "1.0.0"), Some(Less));
        assert_eq!(compare_labels("1.0.0", "1.0.0-rc.1"), Some(Greater));
        // semver spec precedence example
        let chain = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
        ];
        for w in chain.windows(2) {
            assert_eq!(compare_labels(w[0], w[1]), Some(Less), "{} < {}", w[0], w[1]);
            assert_eq!(compare_labels(w[1], w[0]), Some(Greater));
        }
        assert_eq!(compare_labels("1.0.0-beta+build5", "1.0.0-beta"), Some(Equal));
        assert_eq!(compare_labels("1.0.1-alpha", "1.0.0"), Some(Greater));
    }

    #[test]
    fn compare_lenient_tail() {
        assert_eq!(compare_labels("1.0beta", "1.0"), Some(Less));
        assert_eq!(compare_labels("1.0beta2", "1.0beta10"), Some(Less));
        assert_eq!(compare_labels("1.0b", "1.0a"), Some(Greater));
        assert_eq!(compare_labels("1.0.0-rc2", "1.0.0-rc10"), Some(Less));
        assert_eq!(compare_labels("1.0.0-rc.2", "1.0.0-rc10"), Some(Less));
    }

    #[test]
    fn compare_huge_numbers() {
        assert_eq!(
            compare_labels("1.99999999999999999999999", "1.99999999999999999999998"),
            Some(Greater)
        );
        assert_eq!(compare_labels("20240101", "20231231"), Some(Greater));
    }

    #[test]
    fn compare_unparsable() {
        assert_eq!(compare_labels("mc1.20-0.5.8", "0.5.8"), None);
        assert_eq!(compare_labels("0.5.8", "beta"), None);
        assert_eq!(compare_labels("", "1"), None);
        assert_eq!(compare_labels("v", "1"), None);
    }

    fn ver(id: &str, label: &str, published: Option<&str>, stability: Stability) -> ModVersion {
        ModVersion {
            r#ref: ModRef {
                source: ModSourceId::new("modrinth"),
                project: "sodium".into(),
                version: Some(id.into()),
            },
            version_label: label.into(),
            published_at: published.map(Into::into),
            game_versions: vec![],
            loaders: vec![],
            deps: vec![],
            files: vec![],
            stability,
        }
    }

    fn target(gv: Option<&str>, loader: Option<&str>) -> ModTarget {
        ModTarget {
            game_id: "minecraft".into(),
            game_version: gv.map(Into::into),
            loader: loader.map(Into::into),
        }
    }

    #[test]
    fn compatibility() {
        let mut v = ver("a", "1.0", None, Stability::Release);
        assert!(is_compatible(&v, &target(Some("1.21"), Some("fabric"))));
        v.game_versions = vec!["1.20.1".into(), "1.21".into()];
        v.loaders = vec!["Fabric".into(), "quilt".into()];
        assert!(is_compatible(&v, &target(Some("1.21"), Some("fabric"))));
        assert!(is_compatible(&v, &target(Some("1.21"), Some("QUILT"))));
        assert!(!is_compatible(&v, &target(Some("1.21.1"), Some("fabric"))));
        assert!(!is_compatible(&v, &target(Some("1.21"), Some("forge"))));
        assert!(is_compatible(&v, &target(None, None)));
        assert!(is_compatible(&v, &target(None, Some("fabric"))));
    }

    #[test]
    fn latest_by_label_and_stability() {
        let vs = vec![
            ver("a", "1.0.0", Some("2024-01-01T00:00:00Z"), Stability::Release),
            ver("c", "1.2.0-beta.1", Some("2024-03-01T00:00:00Z"), Stability::Beta),
            ver("b", "1.1.0", Some("2024-02-01T00:00:00Z"), Stability::Release),
            ver("d", "1.3.0-alpha", Some("2024-04-01T00:00:00Z"), Stability::Alpha),
        ];
        let t = target(None, None);
        assert_eq!(latest_compatible(&vs, &t, false).unwrap().version_label, "1.1.0");
        assert_eq!(latest_compatible(&vs, &t, true).unwrap().version_label, "1.3.0-alpha");
        assert!(latest_compatible(&[], &t, true).is_none());
    }

    #[test]
    fn latest_filters_incompatible() {
        let mut new = ver("n", "2.0", None, Stability::Release);
        new.game_versions = vec!["1.21".into()];
        let mut old = ver("o", "1.0", None, Stability::Release);
        old.game_versions = vec!["1.20.1".into()];
        let vs = vec![new, old];
        assert_eq!(
            latest_compatible(&vs, &target(Some("1.20.1"), None), false)
                .unwrap()
                .version_label,
            "1.0"
        );
        assert_eq!(
            latest_compatible(&vs, &target(Some("1.21"), None), false)
                .unwrap()
                .version_label,
            "2.0"
        );
        assert!(latest_compatible(&vs, &target(Some("1.19"), None), false).is_none());
    }

    #[test]
    fn latest_falls_back_to_published_at() {
        let vs = vec![
            ver("a", "build-alpha", Some("2024-01-01T00:00:00Z"), Stability::Release),
            ver("b", "build-beta", Some("2024-05-01T00:00:00Z"), Stability::Release),
            ver("c", "build-gamma", None, Stability::Release),
        ];
        assert_eq!(
            latest_compatible(&vs, &target(None, None), false)
                .unwrap()
                .r#ref
                .version
                .as_deref(),
            Some("b")
        );
        // equal labels: newer publication wins
        let vs = vec![
            ver("x", "1.0", Some("2024-01-01T00:00:00Z"), Stability::Release),
            ver("y", "1.0+rebuild", Some("2024-02-01T00:00:00Z"), Stability::Release),
        ];
        assert_eq!(
            latest_compatible(&vs, &target(None, None), false)
                .unwrap()
                .r#ref
                .version
                .as_deref(),
            Some("y")
        );
        // full tie: first in input wins
        let vs = vec![
            ver("p", "1.0", None, Stability::Release),
            ver("q", "1.0", None, Stability::Release),
        ];
        assert_eq!(
            latest_compatible(&vs, &target(None, None), false)
                .unwrap()
                .r#ref
                .version
                .as_deref(),
            Some("p")
        );
    }

    fn inst(version: Option<&str>, label: Option<&str>) -> InstalledMod {
        InstalledMod {
            r#ref: ModRef {
                source: ModSourceId::new("modrinth"),
                project: "sodium".into(),
                version: version.map(Into::into),
            },
            display_name: "Sodium".into(),
            version_label: label.map(Into::into),
            files: vec![],
            side: Side::Client,
            client_delivery: ClientDelivery::Manual,
            enabled: true,
            deps: vec![],
            origin: Origin::Ugsm,
            load_after: vec![],
            load_before: vec![],
        }
    }

    #[test]
    fn update_offered() {
        let vs = vec![
            ver("a", "1.0.0", None, Stability::Release),
            ver("b", "1.1.0", None, Stability::Release),
        ];
        let t = target(None, None);
        let u = update_for(&inst(Some("a"), Some("1.0.0")), &vs, &t, false).unwrap();
        assert_eq!(u.key.project, "sodium");
        assert_eq!(u.current.as_deref(), Some("1.0.0"));
        assert_eq!(u.latest.r#ref.version.as_deref(), Some("b"));
    }

    #[test]
    fn no_update_when_current() {
        let vs = vec![ver("b", "1.1.0", None, Stability::Release)];
        assert!(update_for(&inst(Some("b"), Some("1.1.0")), &vs, &target(None, None), false).is_none());
    }

    #[test]
    fn never_downgrade_or_sidegrade() {
        let vs = vec![ver("a", "1.0.0", None, Stability::Release)];
        let t = target(None, None);
        // installed a beta newer than the latest release
        assert!(update_for(&inst(Some("z"), Some("1.1.0-beta.1")), &vs, &t, false).is_none());
        // same label, different id
        assert!(update_for(&inst(Some("z"), Some("1.0.0")), &vs, &t, false).is_none());
    }

    #[test]
    fn update_when_labels_unknown() {
        let vs = vec![ver("b", "release-2", None, Stability::Release)];
        let t = target(None, None);
        let u = update_for(&inst(Some("a"), Some("release-1")), &vs, &t, false).unwrap();
        assert_eq!(u.current.as_deref(), Some("release-1"));
        let u = update_for(&inst(None, None), &vs, &t, false).unwrap();
        assert_eq!(u.current, None);
    }

    #[test]
    fn no_update_without_compatible_versions() {
        let mut v = ver("b", "2.0", None, Stability::Release);
        v.loaders = vec!["forge".into()];
        assert!(update_for(&inst(Some("a"), Some("1.0")), &[v], &target(None, Some("fabric")), false).is_none());
    }

    #[test]
    fn update_info_serde_roundtrip() {
        let u = UpdateInfo {
            key: inst(None, None).r#ref.key(),
            current: Some("1.0".into()),
            latest: ver("b", "1.1", None, Stability::Release),
        };
        let s = serde_json::to_string(&u).unwrap();
        assert_eq!(serde_json::from_str::<UpdateInfo>(&s).unwrap(), u);
    }
}
