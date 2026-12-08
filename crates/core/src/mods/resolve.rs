//! Dependency/conflict checks and load-order solving.
//!
//! Mods are matched by [`ModKey`] (source + project); the version of a
//! dependency only matters when the source pins an exact one.

use crate::mods::model::{DependencyKind, InstalledMod, ModIssue, ModKey, ModRef, WarningLevel};
use crate::mods::side;
use std::collections::{BTreeSet, HashMap, HashSet};

/// First occurrence of every key in `mods`.
fn index(mods: &[InstalledMod]) -> HashMap<ModKey, usize> {
    let mut idx = HashMap::new();
    for (i, m) in mods.iter().enumerate() {
        idx.entry(m.r#ref.key()).or_insert(i);
    }
    idx
}

/// Check the mod set as it will be after a plan is applied.
///
/// Issues, in this order: every duplicated key (Error `duplicate`, param
/// `mod`), then per enabled mod in input order, its dependencies in declared
/// order, followed by its [`side::side_issues`]:
///
/// * Required dep not installed → Error `missing_dependency` (`mod`, `dependency` = project id);
/// * Required dep installed but disabled → Error `dependency_disabled` (`mod`, `dependency`);
/// * Required dep pinned to an exact version but another one installed →
///   Warning `dependency_version_mismatch` (`mod`, `dependency`, `required`, `installed`);
/// * Optional dep not installed → Info `optional_missing` (`mod`, `dependency`);
/// * Incompatible mod installed and enabled → Error `incompatible` (`mod`, `other`),
///   once per pair even when both declare it.
///
/// Embedded deps never need installing; disabled mods raise nothing themselves.
pub fn check(mods: &[InstalledMod]) -> Vec<ModIssue> {
    let idx = index(mods);
    let mut issues = Vec::new();

    let mut seen = HashSet::new();
    let mut reported = HashSet::new();
    for m in mods {
        let key = m.r#ref.key();
        if !seen.insert(key.clone()) && reported.insert(key) {
            issues.push(ModIssue::new(WarningLevel::Error, "duplicate").with("mod", m.display_name.clone()));
        }
    }

    let mut incompatible_pairs = HashSet::new();
    for (i, m) in mods.iter().enumerate() {
        if !m.enabled {
            continue;
        }
        let own = m.r#ref.key();
        for dep in &m.deps {
            let key = dep.target.key();
            if key == own {
                continue;
            }
            let present = idx.get(&key).map(|&j| (j, &mods[j]));
            let name = || present.map_or_else(|| dep.target.project.clone(), |(_, d)| d.display_name.clone());
            let issue = |level, code: &str| {
                ModIssue::new(level, code)
                    .with("mod", m.display_name.clone())
                    .with("dependency", name())
            };
            match (dep.kind, present) {
                (DependencyKind::Embedded, _) => {}
                (DependencyKind::Required, None) => issues.push(issue(WarningLevel::Error, "missing_dependency")),
                (DependencyKind::Required, Some((_, d))) if !d.enabled => {
                    issues.push(issue(WarningLevel::Error, "dependency_disabled"))
                }
                (DependencyKind::Required, Some((_, d))) => {
                    if let Some(want) = &dep.target.version
                        && d.r#ref.version.as_ref() != Some(want)
                    {
                        let installed = d
                            .version_label
                            .clone()
                            .or_else(|| d.r#ref.version.clone())
                            .unwrap_or_default();
                        issues.push(
                            issue(WarningLevel::Warning, "dependency_version_mismatch")
                                .with("required", want.clone())
                                .with("installed", installed),
                        );
                    }
                }
                (DependencyKind::Optional, None) => issues.push(issue(WarningLevel::Info, "optional_missing")),
                (DependencyKind::Optional, Some(_)) => {}
                (DependencyKind::Incompatible, Some((j, d))) if d.enabled => {
                    if incompatible_pairs.insert((i.min(j), i.max(j))) {
                        issues.push(
                            ModIssue::new(WarningLevel::Error, "incompatible")
                                .with("mod", m.display_name.clone())
                                .with("other", d.display_name.clone()),
                        );
                    }
                }
                (DependencyKind::Incompatible, _) => {}
            }
        }
        issues.extend(side::side_issues(m));
    }
    issues
}

/// Required dependencies of enabled mods that are not installed at all,
/// deduplicated by key (the first reference seen is kept), in discovery order.
pub fn missing_required(mods: &[InstalledMod]) -> Vec<ModRef> {
    let idx = index(mods);
    let mut seen = HashSet::new();
    mods.iter()
        .filter(|m| m.enabled)
        .flat_map(|m| m.deps.iter())
        .filter(|d| d.kind == DependencyKind::Required)
        .filter(|d| {
            let k = d.target.key();
            !idx.contains_key(&k) && seen.insert(k)
        })
        .map(|d| d.target.clone())
        .collect()
}

/// An ordering constraint between two enabled mods (indices into `mods`).
struct Constraint {
    before: usize,
    after: usize,
    /// The mod that declared the constraint.
    owner: usize,
}

/// Enabled mods (first occurrence of each key) and the constraints between them.
fn constraints(mods: &[InstalledMod]) -> (Vec<usize>, Vec<Constraint>) {
    let mut enabled = Vec::new();
    let mut by_key: HashMap<ModKey, usize> = HashMap::new();
    for (i, m) in mods.iter().enumerate() {
        if m.enabled && !by_key.contains_key(&m.r#ref.key()) {
            by_key.insert(m.r#ref.key(), i);
            enabled.push(i);
        }
    }
    let lookup = |m: &InstalledMod, project: &str| {
        by_key
            .get(&ModKey {
                source: m.r#ref.source.clone(),
                project: project.to_string(),
            })
            .copied()
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |before: usize, after: usize, owner: usize| {
        if before != after && seen.insert((before, after)) {
            out.push(Constraint { before, after, owner });
        }
    };
    for &i in &enabled {
        let m = &mods[i];
        for dep in &m.deps {
            if matches!(dep.kind, DependencyKind::Required | DependencyKind::Optional)
                && let Some(&j) = by_key.get(&dep.target.key())
            {
                push(j, i, i);
            }
        }
        for id in &m.load_after {
            if let Some(j) = lookup(m, id) {
                push(j, i, i);
            }
        }
        for id in &m.load_before {
            if let Some(j) = lookup(m, id) {
                push(i, j, i);
            }
        }
    }
    (enabled, out)
}

/// Order the enabled mods so that every present, enabled required/optional
/// dependency and every `load_after` target loads before its dependent and
/// every `load_before` target after it. Ties are broken by position in
/// `preferred` (the user's order; mods not listed come after listed ones),
/// then by input order (stable Kahn's algorithm). Unknown ids in
/// `load_after`/`load_before` are ignored; disabled mods are excluded.
///
/// A cycle yields an Error issue `load_order_cycle` with param `mods` = the
/// display names of the mods in one cycle, comma-separated, in load direction.
pub fn solve_load_order(mods: &[InstalledMod], preferred: &[ModKey]) -> Result<Vec<ModKey>, ModIssue> {
    let (enabled, cons) = constraints(mods);
    let mut pref: HashMap<&ModKey, usize> = HashMap::new();
    for (p, k) in preferred.iter().enumerate() {
        pref.entry(k).or_insert(p);
    }
    let rank = |i: usize| (pref.get(&mods[i].r#ref.key()).copied().unwrap_or(usize::MAX), i);

    let mut succ: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut pred: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut indeg: HashMap<usize, usize> = enabled.iter().map(|&i| (i, 0)).collect();
    for c in &cons {
        succ.entry(c.before).or_default().push(c.after);
        pred.entry(c.after).or_default().push(c.before);
        *indeg.get_mut(&c.after).expect("constraint between enabled mods") += 1;
    }

    let mut ready: BTreeSet<((usize, usize), usize)> = enabled.iter().filter(|i| indeg[i] == 0).map(|&i| (rank(i), i)).collect();
    let mut order = Vec::with_capacity(enabled.len());
    while let Some((_, i)) = ready.pop_first() {
        order.push(i);
        for &j in succ.get(&i).into_iter().flatten() {
            let d = indeg.get_mut(&j).expect("enabled mod");
            *d -= 1;
            if *d == 0 {
                ready.insert((rank(j), j));
            }
        }
    }

    if order.len() == enabled.len() {
        return Ok(order.into_iter().map(|i| mods[i].r#ref.key()).collect());
    }

    // Every unplaced mod still has an unplaced predecessor, so walking
    // predecessors from any of them must revisit a node: that loop is a cycle.
    let placed: HashSet<usize> = order.iter().copied().collect();
    let remaining = |i: &usize| !placed.contains(i);
    let start = enabled
        .iter()
        .copied()
        .filter(remaining)
        .min_by_key(|&i| rank(i))
        .expect("unplaced mod");
    let mut path = vec![start];
    let mut pos: HashMap<usize, usize> = HashMap::from([(start, 0)]);
    let cycle_start = loop {
        let cur = *path.last().expect("non-empty path");
        let p = pred[&cur]
            .iter()
            .copied()
            .filter(remaining)
            .min_by_key(|&i| rank(i))
            .expect("unplaced predecessor");
        if let Some(&at) = pos.get(&p) {
            break at;
        }
        pos.insert(p, path.len());
        path.push(p);
    };
    // `path` follows predecessors; reverse it to load direction and start the
    // cycle at its best-ranked mod for a deterministic message.
    let mut cycle: Vec<usize> = path[cycle_start..].iter().rev().copied().collect();
    let first = (0..cycle.len()).min_by_key(|&k| rank(cycle[k])).expect("non-empty cycle");
    cycle.rotate_left(first);
    let names: Vec<&str> = cycle.iter().map(|&i| mods[i].display_name.as_str()).collect();
    Err(ModIssue::new(WarningLevel::Error, "load_order_cycle").with("mods", names.join(", ")))
}

/// Check a user-supplied load order: one Warning `load_order_violation` per
/// constraint (see [`solve_load_order`]) whose two mods are both in `order`
/// in the wrong sequence. Params: `mod` = the mod that declared the
/// constraint, `other` = the mod it refers to. Mods missing from `order` are
/// not checked here.
pub fn validate_order(mods: &[InstalledMod], order: &[ModKey]) -> Vec<ModIssue> {
    let (_, cons) = constraints(mods);
    let mut pos: HashMap<&ModKey, usize> = HashMap::new();
    for (p, k) in order.iter().enumerate() {
        pos.entry(k).or_insert(p);
    }
    let keys: Vec<ModKey> = mods.iter().map(|m| m.r#ref.key()).collect();
    cons.iter()
        .filter(|c| matches!((pos.get(&keys[c.before]), pos.get(&keys[c.after])), (Some(b), Some(a)) if b > a))
        .map(|c| {
            let other = if c.owner == c.before { c.after } else { c.before };
            ModIssue::new(WarningLevel::Warning, "load_order_violation")
                .with("mod", mods[c.owner].display_name.clone())
                .with("other", mods[other].display_name.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::model::{ClientDelivery, Dependency, ModSourceId, Origin, Side};

    fn m(project: &str) -> InstalledMod {
        InstalledMod {
            r#ref: ModRef {
                source: ModSourceId::new("steam-workshop"),
                project: project.into(),
                version: Some(format!("{project}-v1")),
            },
            display_name: project.to_uppercase(),
            version_label: Some("1.0".into()),
            files: vec![],
            side: Side::Server,
            client_delivery: ClientDelivery::NotNeeded,
            enabled: true,
            deps: vec![],
            origin: Origin::Ugsm,
            load_after: vec![],
            load_before: vec![],
        }
    }

    fn dep(project: &str, kind: DependencyKind) -> Dependency {
        Dependency {
            target: ModRef {
                source: ModSourceId::new("steam-workshop"),
                project: project.into(),
                version: None,
            },
            kind,
        }
    }

    fn with_deps(mut x: InstalledMod, deps: &[(&str, DependencyKind)]) -> InstalledMod {
        x.deps = deps.iter().map(|(p, k)| dep(p, *k)).collect();
        x
    }

    fn disabled(mut x: InstalledMod) -> InstalledMod {
        x.enabled = false;
        x
    }

    fn key(p: &str) -> ModKey {
        m(p).r#ref.key()
    }

    fn keys(ps: &[&str]) -> Vec<ModKey> {
        ps.iter().map(|p| key(p)).collect()
    }

    type Summary<'a> = (WarningLevel, &'a str, Vec<(&'a str, &'a str)>);

    fn summary(is: &[ModIssue]) -> Vec<Summary<'_>> {
        is.iter()
            .map(|i| {
                (
                    i.level,
                    i.code.as_str(),
                    i.params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect(),
                )
            })
            .collect()
    }

    use DependencyKind::*;
    use WarningLevel::{Error, Info, Warning};

    #[test]
    fn clean_set_has_no_issues() {
        let mods = vec![m("lib"), with_deps(m("a"), &[("lib", Required), ("emb", Embedded)])];
        assert!(check(&mods).is_empty());
        assert!(missing_required(&mods).is_empty());
    }

    #[test]
    fn duplicate_reported_once_per_key() {
        let mods = vec![m("a"), m("a"), m("a"), m("b")];
        assert_eq!(summary(&check(&mods)), vec![(Error, "duplicate", vec![("mod", "A")])]);
    }

    #[test]
    fn missing_and_disabled_required() {
        let mods = vec![
            disabled(m("lib")),
            with_deps(m("a"), &[("gone", Required), ("lib", Required)]),
        ];
        assert_eq!(
            summary(&check(&mods)),
            vec![
                (Error, "missing_dependency", vec![("dependency", "gone"), ("mod", "A")]),
                (Error, "dependency_disabled", vec![("dependency", "LIB"), ("mod", "A")]),
            ]
        );
    }

    #[test]
    fn disabled_mod_raises_nothing() {
        let mut a = disabled(with_deps(
            m("a"),
            &[("gone", Required), ("opt", Optional), ("b", Incompatible)],
        ));
        a.side = Side::Client;
        let mods = vec![a, m("b")];
        assert!(check(&mods).is_empty());
        assert!(missing_required(&mods).is_empty());
    }

    #[test]
    fn optional_missing_is_info() {
        let mods = vec![with_deps(m("a"), &[("opt", Optional)])];
        assert_eq!(
            summary(&check(&mods)),
            vec![(Info, "optional_missing", vec![("dependency", "opt"), ("mod", "A")])]
        );
    }

    #[test]
    fn embedded_never_missing() {
        let mods = vec![with_deps(m("a"), &[("inner", Embedded)])];
        assert!(check(&mods).is_empty());
        assert!(missing_required(&mods).is_empty());
    }

    #[test]
    fn incompatible_once_per_pair() {
        let mods = vec![
            with_deps(m("a"), &[("b", Incompatible)]),
            with_deps(m("b"), &[("a", Incompatible)]),
            with_deps(m("c"), &[("d", Incompatible)]),
            disabled(m("d")),
        ];
        assert_eq!(
            summary(&check(&mods)),
            vec![(Error, "incompatible", vec![("mod", "A"), ("other", "B")])]
        );
    }

    #[test]
    fn version_mismatch_warning() {
        let mut a = m("a");
        let mut d = dep("lib", Required);
        d.target.version = Some("lib-v2".into());
        a.deps = vec![d.clone()];
        let mods = vec![m("lib"), a.clone()];
        assert_eq!(
            summary(&check(&mods)),
            vec![(
                Warning,
                "dependency_version_mismatch",
                vec![
                    ("dependency", "LIB"),
                    ("installed", "1.0"),
                    ("mod", "A"),
                    ("required", "lib-v2")
                ]
            )]
        );
        d.target.version = Some("lib-v1".into());
        a.deps = vec![d];
        assert!(check(&[m("lib"), a]).is_empty());
    }

    #[test]
    fn side_issues_included_for_enabled_only() {
        let mut a = m("a");
        a.side = Side::Client;
        let mut b = m("b");
        b.side = Side::Unknown;
        let mut c = disabled(m("c"));
        c.side = Side::Unknown;
        assert_eq!(
            summary(&check(&[a, b, c])),
            vec![
                (Warning, "client_only_on_server", vec![("mod", "A")]),
                (Info, "side_unknown", vec![("mod", "B")]),
            ]
        );
    }

    #[test]
    fn dependency_matching_uses_source() {
        let mut lib = m("lib");
        lib.r#ref.source = ModSourceId::new("modrinth");
        let mods = vec![lib, with_deps(m("a"), &[("lib", Required)])];
        assert_eq!(check(&mods)[0].code, "missing_dependency");
        assert_eq!(missing_required(&mods).len(), 1);
    }

    #[test]
    fn missing_required_dedup() {
        let mut d = dep("x", Required);
        d.target.version = Some("x-v3".into());
        let mut a = m("a");
        a.deps = vec![d.clone(), dep("y", Required), dep("opt", Optional)];
        let b = with_deps(m("b"), &[("x", Required), ("a", Required)]);
        let got = missing_required(&[a, b]);
        assert_eq!(got.iter().map(|r| r.project.as_str()).collect::<Vec<_>>(), vec!["x", "y"]);
        assert_eq!(got[0], d.target);
    }

    #[test]
    fn order_deps_first() {
        let mods = vec![
            with_deps(m("a"), &[("lib", Required)]),
            with_deps(m("b"), &[("opt", Optional)]),
            m("opt"),
            m("lib"),
        ];
        // among ready mods input order wins: opt (index 2) before lib (index 3)
        assert_eq!(solve_load_order(&mods, &[]).unwrap(), keys(&["opt", "b", "lib", "a"]));
        assert_eq!(
            solve_load_order(&mods, &keys(&["lib", "a"])).unwrap(),
            keys(&["lib", "a", "opt", "b"])
        );
    }

    #[test]
    fn order_respects_preferred_then_input() {
        let mods = vec![m("a"), m("b"), m("c"), m("d")];
        assert_eq!(
            solve_load_order(&mods, &keys(&["c", "a"])).unwrap(),
            keys(&["c", "a", "b", "d"])
        );
        assert_eq!(solve_load_order(&mods, &[]).unwrap(), keys(&["a", "b", "c", "d"]));
    }

    #[test]
    fn order_load_after_and_before() {
        let mut a = m("a");
        a.load_after = vec!["c".into(), "nonexistent".into()];
        let mut b = m("b");
        b.load_before = vec!["a".into(), "ghost".into()];
        let mods = vec![a, b, m("c")];
        let got = solve_load_order(&mods, &keys(&["a", "b", "c"])).unwrap();
        assert_eq!(got, keys(&["b", "c", "a"]));
    }

    #[test]
    fn load_hints_are_per_source() {
        let mut a = m("a");
        a.load_after = vec!["c".into()];
        let mut c = m("c");
        c.r#ref.source = ModSourceId::new("local");
        let mods = vec![a, c];
        assert_eq!(solve_load_order(&mods, &[]).unwrap().len(), 2);
        assert_eq!(solve_load_order(&mods, &[]).unwrap()[0].project, "a");
    }

    #[test]
    fn order_excludes_disabled() {
        let mods = vec![with_deps(m("a"), &[("lib", Required)]), disabled(m("lib")), m("b")];
        assert_eq!(solve_load_order(&mods, &[]).unwrap(), keys(&["a", "b"]));
    }

    #[test]
    fn incompatible_and_embedded_do_not_order() {
        let mods = vec![with_deps(m("a"), &[("b", Incompatible), ("c", Embedded)]), m("b"), m("c")];
        assert_eq!(solve_load_order(&mods, &[]).unwrap(), keys(&["a", "b", "c"]));
    }

    #[test]
    fn order_cycle() {
        let mods = vec![
            m("free"),
            with_deps(m("a"), &[("b", Required)]),
            with_deps(m("b"), &[("c", Required)]),
            with_deps(m("c"), &[("a", Optional)]),
            with_deps(m("tail"), &[("a", Required)]),
        ];
        let err = solve_load_order(&mods, &[]).unwrap_err();
        assert_eq!(err.level, Error);
        assert_eq!(err.code, "load_order_cycle");
        // load direction: c before b before a before c…
        assert_eq!(err.params["mods"], "A, C, B");
    }

    #[test]
    fn two_mod_cycle_via_hints() {
        let mut a = m("a");
        a.load_after = vec!["b".into()];
        let mut b = m("b");
        b.load_after = vec!["a".into()];
        let err = solve_load_order(&[a, b], &[]).unwrap_err();
        assert_eq!(err.params["mods"], "A, B");
    }

    #[test]
    fn self_reference_ignored() {
        let mut a = with_deps(m("a"), &[("a", Required)]);
        a.load_after = vec!["a".into()];
        assert_eq!(solve_load_order(std::slice::from_ref(&a), &[]).unwrap(), keys(&["a"]));
        assert!(check(&[a]).is_empty());
    }

    #[test]
    fn validate_order_reports_violations() {
        let mut a = with_deps(m("a"), &[("lib", Required)]);
        a.load_before = vec!["z".into()];
        let mods = vec![a, m("lib"), m("z")];
        assert!(validate_order(&mods, &keys(&["lib", "a", "z"])).is_empty());
        assert_eq!(
            summary(&validate_order(&mods, &keys(&["z", "a", "lib"]))),
            vec![
                (Warning, "load_order_violation", vec![("mod", "A"), ("other", "LIB")]),
                (Warning, "load_order_violation", vec![("mod", "A"), ("other", "Z")]),
            ]
        );
        // mods absent from the order are not checked
        assert!(validate_order(&mods, &keys(&["a"])).is_empty());
    }

    #[test]
    fn solved_order_validates_clean() {
        let mut a = with_deps(m("a"), &[("lib", Required)]);
        a.load_after = vec!["x".into()];
        let mut x = m("x");
        x.load_before = vec!["lib".into()];
        let mods = vec![a, m("lib"), x, m("y")];
        let order = solve_load_order(&mods, &keys(&["y", "a", "lib", "x"])).unwrap();
        assert_eq!(order, keys(&["y", "x", "lib", "a"]));
        assert!(validate_order(&mods, &order).is_empty());
    }
}
