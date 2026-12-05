//! Mod collections: a named, shareable list of mods for one game.
//! See `docs/architecture/04-data-model.md` (ModCollection) and
//! `docs/architecture/09-modding.md` (Коллекции).
//!
//! A collection is created from scratch or from a server's installed mods,
//! exported to / imported from a `*.ugsm-collection.json` file, cloned,
//! renamed, checked against a target server and turned into the list of
//! [`ModChange`]s that make a server's mod set equal to it
//! ([`ModCollection::diff_against`]).

use super::model::{InstalledMod, ModChange, ModIssue, ModKey, ModRef, ModSourceId, ModTarget, Origin, Side, WarningLevel};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Value of the `format` field of every collection file.
pub const COLLECTION_FORMAT: &str = "ugsm-collection";
/// Newest `format_version` this build understands.
pub const COLLECTION_FORMAT_VERSION: u32 = 1;

/// Game version and loader the collection was assembled for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CollectionConstraints {
    #[serde(default)]
    pub game_version: Option<String>,
    #[serde(default)]
    pub loader: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModCollection {
    pub format: String,
    pub format_version: u32,
    /// Local identifier. Not meaningful across machines: see [`ModCollection::import_json`].
    pub id: String,
    pub name: String,
    pub game_id: String,
    #[serde(default)]
    pub constraints: CollectionConstraints,
    pub mods: Vec<CollectionEntry>,
    /// Explicit load order, only for games that have one (see 09-modding.md).
    #[serde(default)]
    pub load_order: Option<Vec<ModKey>>,
    /// RFC 3339 UTC.
    pub created_at: String,
    /// RFC 3339 UTC.
    pub updated_at: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionEntry {
    pub source: ModSourceId,
    pub project: String,
    /// Source version id; `None` = latest compatible.
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub version_label: Option<String>,
    pub display_name: String,
    /// SHA-256 of the mod's file when it consists of exactly one file.
    #[serde(default)]
    pub file_sha256: Option<String>,
    #[serde(default)]
    pub side: Side,
    pub enabled: bool,
    pub required: bool,
}

impl CollectionEntry {
    pub fn key(&self) -> ModKey {
        ModKey {
            source: self.source.clone(),
            project: self.project.clone(),
        }
    }

    pub fn mod_ref(&self) -> ModRef {
        ModRef {
            source: self.source.clone(),
            project: self.project.clone(),
            version: self.version.clone(),
        }
    }
}

/// Result of [`ModCollection::diff_against`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CollectionDiff {
    /// Changes in order: removes, updates, installs, enable toggles.
    pub changes: Vec<ModChange>,
    /// Mods found on disk that are not in the collection and are left alone.
    pub kept_manual: Vec<ModKey>,
}

fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .expect("RFC 3339 formatting of the current UTC time cannot fail")
}

/// Process-unique random-looking id: 26 lowercase hex chars of
/// SHA-256(time nanos, process id, process-wide counter).
pub(crate) fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = time::OffsetDateTime::now_utc().unix_timestamp_nanos();
    let mut h = Sha256::new();
    h.update(nanos.to_le_bytes());
    h.update(std::process::id().to_le_bytes());
    h.update(n.to_le_bytes());
    let mut s = hex::encode(h.finalize());
    s.truncate(26);
    s
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Mods {
        code: "collection_invalid",
        message: message.into(),
    }
}

impl ModCollection {
    /// An empty collection with a fresh id and timestamps.
    pub fn new(name: impl Into<String>, game_id: impl Into<String>, constraints: CollectionConstraints) -> Self {
        let now = now_rfc3339();
        Self {
            format: COLLECTION_FORMAT.into(),
            format_version: COLLECTION_FORMAT_VERSION,
            id: new_id(),
            name: name.into(),
            game_id: game_id.into(),
            constraints,
            mods: Vec::new(),
            load_order: None,
            created_at: now.clone(),
            updated_at: now,
            notes: String::new(),
        }
    }

    /// Snapshot of a server's mods. Every entry is `required`; the load order
    /// (enabled mods, in the given order) is stored only when the game has one.
    pub fn from_installed(
        name: impl Into<String>,
        target: &ModTarget,
        mods: &[InstalledMod],
        load_order_supported: bool,
    ) -> Self {
        let mut c = Self::new(
            name,
            target.game_id.clone(),
            CollectionConstraints {
                game_version: target.game_version.clone(),
                loader: target.loader.clone(),
            },
        );
        c.mods = mods
            .iter()
            .map(|m| CollectionEntry {
                source: m.r#ref.source.clone(),
                project: m.r#ref.project.clone(),
                version: m.r#ref.version.clone(),
                version_label: m.version_label.clone(),
                display_name: m.display_name.clone(),
                file_sha256: match m.files.as_slice() {
                    [only] => Some(only.sha256.clone()),
                    _ => None,
                },
                side: m.side,
                enabled: m.enabled,
                required: true,
            })
            .collect();
        if load_order_supported {
            c.load_order = Some(mods.iter().filter(|m| m.enabled).map(|m| m.r#ref.key()).collect());
        }
        c
    }

    /// Copy with the same content under a new name, id and timestamps.
    pub fn clone_as(&self, new_name: impl Into<String>) -> Self {
        let now = now_rfc3339();
        Self {
            id: new_id(),
            name: new_name.into(),
            created_at: now.clone(),
            updated_at: now,
            ..self.clone()
        }
    }

    /// Rename; a blank name is rejected with `collection_invalid`.
    pub fn rename(&mut self, name: impl Into<String>) -> Result<()> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(invalid("collection name is empty"));
        }
        self.name = name;
        self.updated_at = now_rfc3339();
        Ok(())
    }

    /// Pretty-printed JSON of the collection file.
    pub fn export_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("collection contains only JSON-serializable data")
    }

    /// Write the collection file atomically.
    pub fn export_to(&self, path: &Path) -> Result<()> {
        crate::fsutil::write_atomic(path, &self.export_json())
    }

    /// Parse and validate a collection file.
    ///
    /// The imported collection always gets a **new** local `id`: ids are only
    /// meaningful on the machine that made them, and importing the same file
    /// twice (or a file exported from this machine) must create a second
    /// collection instead of overwriting the first one.
    ///
    /// Error codes: `collection_too_new` (format_version newer than
    /// supported), `collection_invalid` (malformed JSON, wrong format, empty
    /// name or game), `collection_duplicate` (a project listed twice),
    /// `collection_bad_load_order` (load order names a mod not in the list,
    /// or names one twice).
    pub fn import_json(bytes: &[u8]) -> Result<ModCollection> {
        // Header first, so a newer file with a changed structure is reported
        // as "too new" rather than "invalid".
        let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| invalid(format!("malformed JSON: {e}")))?;
        let obj = value.as_object().ok_or_else(|| invalid("collection is not a JSON object"))?;
        match obj.get("format").and_then(|v| v.as_str()) {
            Some(COLLECTION_FORMAT) => {}
            other => return Err(invalid(format!("format is {other:?}, expected {COLLECTION_FORMAT:?}"))),
        }
        let version = obj
            .get("format_version")
            .and_then(|v| v.as_u64())
            .ok_or_else(|| invalid("format_version is missing or not a number"))?;
        if version > u64::from(COLLECTION_FORMAT_VERSION) {
            return Err(Error::Mods {
                code: "collection_too_new",
                message: format!("format_version {version} is newer than supported ({COLLECTION_FORMAT_VERSION})"),
            });
        }
        if version == 0 {
            return Err(invalid("format_version 0 does not exist"));
        }

        let mut c: ModCollection = serde_json::from_value(value).map_err(|e| invalid(format!("bad structure: {e}")))?;
        if c.name.trim().is_empty() {
            return Err(invalid("collection name is empty"));
        }
        if c.game_id.trim().is_empty() {
            return Err(invalid("collection game_id is empty"));
        }

        let mut keys = HashSet::new();
        for e in &c.mods {
            if e.project.is_empty() || e.source.as_str().is_empty() {
                return Err(invalid("mod entry without source or project"));
            }
            if !keys.insert(e.key()) {
                return Err(Error::Mods {
                    code: "collection_duplicate",
                    message: format!("{}:{} is listed twice", e.source.as_str(), e.project),
                });
            }
        }
        if let Some(order) = &c.load_order {
            let mut seen = HashSet::new();
            for k in order {
                if !keys.contains(k) {
                    return Err(Error::Mods {
                        code: "collection_bad_load_order",
                        message: format!(
                            "load order names {}:{}, which is not in the collection",
                            k.source.as_str(),
                            k.project
                        ),
                    });
                }
                if !seen.insert(k) {
                    return Err(Error::Mods {
                        code: "collection_bad_load_order",
                        message: format!("load order names {}:{} twice", k.source.as_str(), k.project),
                    });
                }
            }
        }
        c.id = new_id();
        Ok(c)
    }

    /// Does the collection fit the target server? Wrong game and a different
    /// loader block applying; a different game version only warns (the user
    /// may pick other mod versions through resolve).
    pub fn check_target(&self, target: &ModTarget) -> Vec<ModIssue> {
        let mut issues = Vec::new();
        if self.game_id != target.game_id {
            issues.push(
                ModIssue::new(WarningLevel::Error, "collection_wrong_game")
                    .with("expected", self.game_id.clone())
                    .with("actual", target.game_id.clone()),
            );
        }
        if let (Some(expected), Some(actual)) = (&self.constraints.game_version, &target.game_version)
            && expected != actual
        {
            issues.push(
                ModIssue::new(WarningLevel::Warning, "collection_game_version_differs")
                    .with("expected", expected.clone())
                    .with("actual", actual.clone()),
            );
        }
        if let (Some(expected), Some(actual)) = (&self.constraints.loader, &target.loader)
            && !expected.eq_ignore_ascii_case(actual)
        {
            issues.push(
                ModIssue::new(WarningLevel::Error, "collection_loader_differs")
                    .with("expected", expected.clone())
                    .with("actual", actual.clone()),
            );
        }
        issues
    }

    /// Changes that make the server's mod set equal to this collection.
    ///
    /// * missing entries → `Install` (pinned to the entry's version, if any);
    /// * present with another version → `Update` (only when the entry pins one;
    ///   an unpinned entry accepts whatever version is installed);
    /// * `enabled` differs (also for a fresh install of a disabled entry) → `SetEnabled`;
    /// * installed through UGSM but absent from the collection → `Remove`.
    ///
    /// Mods with [`Origin::FoundOnDisk`] that are not in the collection are
    /// never removed automatically: we did not install them, so we do not
    /// know which files belong to them (configs, data folders, files the
    /// game itself manages) and deleting by guess could destroy user data.
    /// They are reported in `kept_manual` for the user to decide.
    ///
    /// Order: removes (by key), updates, installs, enable toggles (each in
    /// collection order).
    pub fn diff_against(&self, installed: &[InstalledMod]) -> CollectionDiff {
        let by_key: HashMap<ModKey, &InstalledMod> = installed.iter().map(|m| (m.r#ref.key(), m)).collect();
        let wanted: HashSet<ModKey> = self.mods.iter().map(|e| e.key()).collect();

        let mut removes = BTreeSet::new();
        let mut kept_manual = BTreeSet::new();
        for m in installed {
            let key = m.r#ref.key();
            if wanted.contains(&key) {
                continue;
            }
            match m.origin {
                Origin::Ugsm => removes.insert(key),
                Origin::FoundOnDisk => kept_manual.insert(key),
            };
        }

        let mut updates = Vec::new();
        let mut installs = Vec::new();
        let mut toggles = Vec::new();
        for e in &self.mods {
            let key = e.key();
            match by_key.get(&key) {
                None => {
                    installs.push(ModChange::Install { r#ref: e.mod_ref() });
                    if !e.enabled {
                        toggles.push(ModChange::SetEnabled { key, enabled: false });
                    }
                }
                Some(m) => {
                    if e.version.is_some() && e.version != m.r#ref.version {
                        updates.push(ModChange::Update {
                            key: key.clone(),
                            to: e.version.clone(),
                        });
                    }
                    if e.enabled != m.enabled {
                        toggles.push(ModChange::SetEnabled { key, enabled: e.enabled });
                    }
                }
            }
        }

        let mut changes: Vec<ModChange> = removes.into_iter().map(|key| ModChange::Remove { key }).collect();
        changes.extend(updates);
        changes.extend(installs);
        changes.extend(toggles);
        CollectionDiff {
            changes,
            kept_manual: kept_manual.into_iter().collect(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::mods::model::{ClientDelivery, InstalledFile};

    pub(crate) fn installed(project: &str, version: &str, origin: Origin) -> InstalledMod {
        InstalledMod {
            r#ref: ModRef {
                source: ModSourceId::new("modrinth"),
                project: project.into(),
                version: Some(version.into()),
            },
            display_name: project.to_uppercase(),
            version_label: Some(format!("{version}-label")),
            files: vec![InstalledFile {
                path: format!("mods/{project}.jar"),
                sha256: format!("{project}-sha"),
                size: 10,
            }],
            side: Side::Both,
            client_delivery: ClientDelivery::Manual,
            enabled: true,
            deps: vec![],
            origin,
            load_after: vec![],
            load_before: vec![],
        }
    }

    fn key(p: &str) -> ModKey {
        ModKey {
            source: ModSourceId::new("modrinth"),
            project: p.into(),
        }
    }

    fn target() -> ModTarget {
        ModTarget {
            game_id: "minecraft-java".into(),
            game_version: Some("1.21.4".into()),
            loader: Some("fabric".into()),
        }
    }

    fn sample() -> ModCollection {
        let mut b = installed("b", "v2", Origin::Ugsm);
        b.enabled = false;
        let mut c = installed("c", "v3", Origin::FoundOnDisk);
        c.files.push(InstalledFile {
            path: "config/c.toml".into(),
            sha256: "x".into(),
            size: 1,
        });
        ModCollection::from_installed("Pack", &target(), &[installed("a", "v1", Origin::Ugsm), b, c], true)
    }

    fn err_code(r: Result<ModCollection>) -> &'static str {
        r.expect_err("expected an error").code()
    }

    #[test]
    fn new_sets_format_id_and_timestamps() {
        let c = ModCollection::new("X", "valheim", CollectionConstraints::default());
        assert_eq!(c.format, COLLECTION_FORMAT);
        assert_eq!(c.format_version, COLLECTION_FORMAT_VERSION);
        assert_eq!(c.id.len(), 26);
        assert!(c.id.chars().all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()));
        assert!(c.mods.is_empty());
        assert_eq!(c.load_order, None);
        assert_eq!(c.created_at, c.updated_at);
        // RFC 3339 UTC, e.g. 2026-12-05T10:00:00.123Z (`time` has no `parsing` feature here).
        assert!(c.created_at.ends_with('Z'), "{}", c.created_at);
        assert_eq!(&c.created_at[4..5], "-");
        assert_eq!(&c.created_at[10..11], "T");
    }

    #[test]
    fn ids_are_unique() {
        let ids: HashSet<String> = (0..1000).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 1000);
    }

    #[test]
    fn from_installed_copies_mods_and_target() {
        let c = sample();
        assert_eq!(c.game_id, "minecraft-java");
        assert_eq!(c.constraints.game_version.as_deref(), Some("1.21.4"));
        assert_eq!(c.constraints.loader.as_deref(), Some("fabric"));
        assert_eq!(c.mods.len(), 3);
        let a = &c.mods[0];
        assert_eq!(a.project, "a");
        assert_eq!(a.version.as_deref(), Some("v1"));
        assert_eq!(a.version_label.as_deref(), Some("v1-label"));
        assert_eq!(a.display_name, "A");
        assert_eq!(a.file_sha256.as_deref(), Some("a-sha"));
        assert_eq!(a.side, Side::Both);
        assert!(a.enabled && a.required);
        assert!(!c.mods[1].enabled);
        // Two files → no single hash.
        assert_eq!(c.mods[2].file_sha256, None);
        // Only enabled mods, in the given order.
        assert_eq!(c.load_order, Some(vec![key("a"), key("c")]));
    }

    #[test]
    fn from_installed_without_load_order() {
        let c = ModCollection::from_installed("P", &target(), &[installed("a", "v1", Origin::Ugsm)], false);
        assert_eq!(c.load_order, None);
    }

    #[test]
    fn clone_as_gets_new_identity_same_content() {
        let c = sample();
        let d = c.clone_as("Copy");
        assert_ne!(d.id, c.id);
        assert_eq!(d.name, "Copy");
        assert_eq!(d.mods, c.mods);
        assert_eq!(d.load_order, c.load_order);
        assert_eq!(d.constraints, c.constraints);
        assert_eq!(d.game_id, c.game_id);
    }

    #[test]
    fn rename_rejects_blank_and_updates_timestamp() {
        let mut c = sample();
        c.updated_at = "2000-01-01T00:00:00Z".into();
        assert_eq!(c.rename("  ").unwrap_err().code(), "collection_invalid");
        assert_eq!(c.name, "Pack");
        assert_eq!(c.updated_at, "2000-01-01T00:00:00Z");
        c.rename("New").unwrap();
        assert_eq!(c.name, "New");
        assert_ne!(c.updated_at, "2000-01-01T00:00:00Z");
    }

    #[test]
    fn export_import_roundtrip_with_new_id() {
        let c = sample();
        let bytes = c.export_json();
        assert!(String::from_utf8(bytes.clone()).unwrap().contains('\n'));
        let a = ModCollection::import_json(&bytes).unwrap();
        let b = ModCollection::import_json(&bytes).unwrap();
        assert_ne!(a.id, c.id);
        assert_ne!(a.id, b.id);
        assert_eq!(ModCollection { id: c.id.clone(), ..a }, c);
    }

    #[test]
    fn export_to_writes_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("pack.ugsm-collection.json");
        let c = sample();
        c.export_to(&p).unwrap();
        let back = ModCollection::import_json(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(back.mods, c.mods);
    }

    #[test]
    fn import_minimal_document_uses_defaults() {
        let json = br#"{
            "format": "ugsm-collection", "format_version": 1, "id": "x",
            "name": "N", "game_id": "minecraft-java",
            "mods": [{ "source": "modrinth", "project": "P", "display_name": "P",
                       "enabled": true, "required": false }],
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        }"#;
        let c = ModCollection::import_json(json).unwrap();
        assert_eq!(c.constraints, CollectionConstraints::default());
        assert_eq!(c.load_order, None);
        assert_eq!(c.notes, "");
        assert_eq!(c.mods[0].side, Side::Unknown);
        assert_eq!(c.mods[0].version, None);
    }

    fn with(mutate: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let mut v: serde_json::Value = serde_json::from_slice(&sample().export_json()).unwrap();
        mutate(&mut v);
        serde_json::to_vec(&v).unwrap()
    }

    #[test]
    fn import_rejects_newer_format_version() {
        let b = with(|v| {
            v["format_version"] = 2.into();
            v["mods"] = "changed structure".into();
        });
        assert_eq!(err_code(ModCollection::import_json(&b)), "collection_too_new");
    }

    #[test]
    fn import_rejects_invalid_documents() {
        for b in [
            b"not json".to_vec(),
            b"[]".to_vec(),
            with(|v| v["format"] = "ugsm-profile".into()),
            with(|v| {
                v.as_object_mut().unwrap().remove("format");
            }),
            with(|v| v["format_version"] = 0.into()),
            with(|v| v["format_version"] = "1".into()),
            with(|v| v["name"] = " ".into()),
            with(|v| v["game_id"] = "".into()),
            with(|v| {
                v.as_object_mut().unwrap().remove("mods");
            }),
            with(|v| v["mods"][0]["project"] = "".into()),
        ] {
            assert_eq!(
                err_code(ModCollection::import_json(&b)),
                "collection_invalid",
                "{}",
                String::from_utf8_lossy(&b)
            );
        }
    }

    #[test]
    fn import_rejects_duplicates() {
        let b = with(|v| v["mods"][1]["project"] = "a".into());
        assert_eq!(err_code(ModCollection::import_json(&b)), "collection_duplicate");
    }

    #[test]
    fn same_project_from_different_sources_is_not_a_duplicate() {
        let b = with(|v| {
            v["mods"][1]["project"] = "a".into();
            v["mods"][1]["source"] = "hangar".into();
            v["load_order"] = serde_json::Value::Null;
        });
        ModCollection::import_json(&b).unwrap();
    }

    #[test]
    fn import_rejects_bad_load_order() {
        let missing = with(|v| v["load_order"][0]["project"] = "zzz".into());
        assert_eq!(err_code(ModCollection::import_json(&missing)), "collection_bad_load_order");
        let twice = with(|v| v["load_order"][1]["project"] = "a".into());
        assert_eq!(err_code(ModCollection::import_json(&twice)), "collection_bad_load_order");
    }

    #[test]
    fn check_target_matching_is_clean() {
        assert!(sample().check_target(&target()).is_empty());
        let mut t = target();
        t.loader = Some("FABRIC".into());
        assert!(sample().check_target(&t).is_empty());
        // Unknown on either side is not a mismatch.
        let t = ModTarget {
            game_id: "minecraft-java".into(),
            game_version: None,
            loader: None,
        };
        assert!(sample().check_target(&t).is_empty());
    }

    #[test]
    fn check_target_reports_mismatches() {
        let t = ModTarget {
            game_id: "valheim".into(),
            game_version: Some("1.20.1".into()),
            loader: Some("forge".into()),
        };
        let issues = sample().check_target(&t);
        assert_eq!(issues.len(), 3);
        assert_eq!(issues[0].code, "collection_wrong_game");
        assert_eq!(issues[0].level, WarningLevel::Error);
        assert_eq!(issues[0].params["expected"], "minecraft-java");
        assert_eq!(issues[0].params["actual"], "valheim");
        assert_eq!(issues[1].code, "collection_game_version_differs");
        assert_eq!(issues[1].level, WarningLevel::Warning);
        assert_eq!(issues[1].params["expected"], "1.21.4");
        assert_eq!(issues[1].params["actual"], "1.20.1");
        assert_eq!(issues[2].code, "collection_loader_differs");
        assert_eq!(issues[2].level, WarningLevel::Error);
    }

    #[test]
    fn diff_of_identical_set_is_empty() {
        let mods = vec![installed("a", "v1", Origin::Ugsm), installed("b", "v2", Origin::FoundOnDisk)];
        let c = ModCollection::from_installed("P", &target(), &mods, false);
        assert_eq!(c.diff_against(&mods), CollectionDiff::default());
    }

    #[test]
    fn diff_produces_ordered_changes() {
        let mut c = ModCollection::new("P", "minecraft-java", CollectionConstraints::default());
        let entry = |p: &str, v: Option<&str>, enabled: bool| CollectionEntry {
            source: ModSourceId::new("modrinth"),
            project: p.into(),
            version: v.map(String::from),
            version_label: None,
            display_name: p.into(),
            file_sha256: None,
            side: Side::Unknown,
            enabled,
            required: true,
        };
        c.mods = vec![
            entry("keep", Some("v1"), true),    // same → nothing
            entry("upd", Some("v9"), true),     // version differs → update
            entry("float", None, true),         // unpinned → no update
            entry("toggle", Some("v1"), false), // enabled differs
            entry("new", Some("n1"), true),     // missing → install
            entry("newoff", None, false),       // missing + disabled
        ];
        let mut toggle = installed("toggle", "v1", Origin::Ugsm);
        toggle.enabled = true;
        let current = vec![
            installed("zz-ugsm", "v1", Origin::Ugsm),
            installed("keep", "v1", Origin::FoundOnDisk),
            installed("upd", "v1", Origin::Ugsm),
            installed("float", "v5", Origin::Ugsm),
            toggle,
            installed("manual", "v1", Origin::FoundOnDisk),
            installed("aa-ugsm", "v1", Origin::Ugsm),
        ];
        let d = c.diff_against(&current);
        assert_eq!(
            d.changes,
            vec![
                ModChange::Remove { key: key("aa-ugsm") },
                ModChange::Remove { key: key("zz-ugsm") },
                ModChange::Update {
                    key: key("upd"),
                    to: Some("v9".into())
                },
                ModChange::Install {
                    r#ref: ModRef {
                        source: ModSourceId::new("modrinth"),
                        project: "new".into(),
                        version: Some("n1".into())
                    }
                },
                ModChange::Install {
                    r#ref: ModRef {
                        source: ModSourceId::new("modrinth"),
                        project: "newoff".into(),
                        version: None
                    }
                },
                ModChange::SetEnabled {
                    key: key("toggle"),
                    enabled: false
                },
                ModChange::SetEnabled {
                    key: key("newoff"),
                    enabled: false
                },
            ]
        );
        assert_eq!(d.kept_manual, vec![key("manual")]);
    }
}
