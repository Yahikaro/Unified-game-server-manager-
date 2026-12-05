//! Mod install history and stored collections (SQLite, migration `0002_mods.sql`).
//! See `docs/architecture/09-modding.md` (step 6: "записать историю").

use super::collection::{ModCollection, new_id};
use super::model::{InstalledMod, ModKey};
use crate::{Error, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryAction {
    Install,
    Update,
    Remove,
    Enable,
    Disable,
    LoadOrder,
    ApplyCollection,
}

impl HistoryAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Remove => "remove",
            Self::Enable => "enable",
            Self::Disable => "disable",
            Self::LoadOrder => "load_order",
            Self::ApplyCollection => "apply_collection",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "install" => Self::Install,
            "update" => Self::Update,
            "remove" => Self::Remove,
            "enable" => Self::Enable,
            "disable" => Self::Disable,
            "load_order" => Self::LoadOrder,
            "apply_collection" => Self::ApplyCollection,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Applied,
    RolledBack,
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::RolledBack => "rolled_back",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "applied" => Self::Applied,
            "rolled_back" => Self::RolledBack,
            "failed" => Self::Failed,
            _ => return None,
        })
    }
}

/// One stored history row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub server_id: String,
    /// Shared by all rows written by one [`record_batch`] call.
    pub batch_id: String,
    /// RFC 3339 UTC; the same for all rows of a batch.
    pub at: String,
    pub action: HistoryAction,
    pub source: Option<String>,
    pub project: Option<String>,
    pub display_name: Option<String>,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub outcome: Outcome,
    /// Backup taken before the change, if any.
    pub backup_path: Option<String>,
    pub error_code: Option<String>,
}

/// A history row to be written; `id`, `server_id`, `batch_id` and `at` are
/// filled in by [`record_batch`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewHistoryEntry {
    pub action: HistoryAction,
    pub source: Option<String>,
    pub project: Option<String>,
    pub display_name: Option<String>,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub outcome: Outcome,
    pub backup_path: Option<String>,
    pub error_code: Option<String>,
}

/// Row of [`list_collections`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionSummary {
    pub id: String,
    pub name: String,
    pub game_id: String,
    pub mod_count: u32,
    pub updated_at: String,
}

fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .expect("RFC 3339 formatting of the current UTC time cannot fail")
}

/// Write `entries` for one server in a single transaction: either all rows are
/// stored or none. All rows get the same `at` and a fresh `batch_id`, which is
/// returned (also when `entries` is empty: then nothing is written).
pub fn record_batch(conn: &Connection, server_id: &str, entries: &[NewHistoryEntry]) -> Result<String> {
    let batch_id = new_id();
    let at = now_rfc3339();
    let tx = conn.unchecked_transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO mod_history(server_id, batch_id, at, action, source, project, display_name,
                                     from_version, to_version, outcome, backup_path, error_code)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?;
        for e in entries {
            stmt.execute(params![
                server_id,
                batch_id,
                at,
                e.action.as_str(),
                e.source,
                e.project,
                e.display_name,
                e.from_version,
                e.to_version,
                e.outcome.as_str(),
                e.backup_path,
                e.error_code,
            ])?;
        }
    }
    tx.commit()?;
    Ok(batch_id)
}

fn bad_enum(col: usize, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(col, rusqlite::types::Type::Text, format!("unknown value {value:?}").into())
}

/// History rows, newest first, for one server or (with `None`) all servers.
pub fn list(conn: &Connection, server_id: Option<&str>, limit: u32) -> Result<Vec<HistoryEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, server_id, batch_id, at, action, source, project, display_name,
                from_version, to_version, outcome, backup_path, error_code
         FROM mod_history
         WHERE ?1 IS NULL OR server_id = ?1
         ORDER BY id DESC
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![server_id, limit], |r| {
        let action: String = r.get(4)?;
        let outcome: String = r.get(10)?;
        Ok(HistoryEntry {
            id: r.get(0)?,
            server_id: r.get(1)?,
            batch_id: r.get(2)?,
            at: r.get(3)?,
            action: HistoryAction::parse(&action).ok_or_else(|| bad_enum(4, &action))?,
            source: r.get(5)?,
            project: r.get(6)?,
            display_name: r.get(7)?,
            from_version: r.get(8)?,
            to_version: r.get(9)?,
            outcome: Outcome::parse(&outcome).ok_or_else(|| bad_enum(10, &outcome))?,
            backup_path: r.get(11)?,
            error_code: r.get(12)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn shown_version(m: &InstalledMod) -> Option<String> {
    m.version_label.clone().or_else(|| m.r#ref.version.clone())
}

/// History rows describing the difference between two mod sets (compared by
/// [`ModKey`]).
///
/// Order: `Remove` for mods gone (in `before` order), then for each mod of
/// `after` in order: `Install` if new, otherwise `Update` if its version
/// (id or label) changed, then `Enable`/`Disable` if its state changed.
/// Versions are shown by `version_label`, falling back to the source version id.
pub fn entries_for_changes(
    before: &[InstalledMod],
    after: &[InstalledMod],
    outcome: Outcome,
    backup_path: Option<&str>,
    error_code: Option<&str>,
) -> Vec<NewHistoryEntry> {
    let before_by: HashMap<ModKey, &InstalledMod> = before.iter().map(|m| (m.r#ref.key(), m)).collect();
    let after_keys: std::collections::HashSet<ModKey> = after.iter().map(|m| m.r#ref.key()).collect();
    let row = |action: HistoryAction, m: &InstalledMod, from: Option<String>, to: Option<String>| NewHistoryEntry {
        action,
        source: Some(m.r#ref.source.as_str().to_string()),
        project: Some(m.r#ref.project.clone()),
        display_name: Some(m.display_name.clone()),
        from_version: from,
        to_version: to,
        outcome,
        backup_path: backup_path.map(String::from),
        error_code: error_code.map(String::from),
    };

    let mut out = Vec::new();
    for m in before {
        if !after_keys.contains(&m.r#ref.key()) {
            out.push(row(HistoryAction::Remove, m, shown_version(m), None));
        }
    }
    for m in after {
        match before_by.get(&m.r#ref.key()) {
            None => out.push(row(HistoryAction::Install, m, None, shown_version(m))),
            Some(old) => {
                if old.r#ref.version != m.r#ref.version || old.version_label != m.version_label {
                    out.push(row(HistoryAction::Update, m, shown_version(old), shown_version(m)));
                }
                if old.enabled != m.enabled {
                    let action = if m.enabled {
                        HistoryAction::Enable
                    } else {
                        HistoryAction::Disable
                    };
                    let v = shown_version(m);
                    out.push(row(action, m, v.clone(), v));
                }
            }
        }
    }
    out
}

/// Insert or replace a collection (by id).
pub fn save_collection(conn: &Connection, c: &ModCollection) -> Result<()> {
    let body = String::from_utf8(c.export_json()).expect("serde_json produces UTF-8");
    conn.execute(
        "INSERT INTO mod_collections(id, name, game_id, body, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET
            name = excluded.name, game_id = excluded.game_id,
            body = excluded.body, updated_at = excluded.updated_at",
        params![c.id, c.name, c.game_id, body, c.updated_at],
    )?;
    Ok(())
}

fn parse_body(id: &str, body: &str) -> Result<ModCollection> {
    serde_json::from_str(body).map_err(|e| Error::Mods {
        code: "collection_invalid",
        message: format!("stored collection {id} is unreadable: {e}"),
    })
}

/// The stored collection with this id, exactly as saved (id kept).
pub fn load_collection(conn: &Connection, id: &str) -> Result<Option<ModCollection>> {
    let body: Option<String> = conn
        .query_row("SELECT body FROM mod_collections WHERE id = ?1", [id], |r| r.get(0))
        .optional()?;
    body.map(|b| parse_body(id, &b)).transpose()
}

/// All stored collections, sorted by name (case-insensitive), then id.
pub fn list_collections(conn: &Connection) -> Result<Vec<CollectionSummary>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, game_id, body, updated_at FROM mod_collections
         ORDER BY name COLLATE NOCASE, id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, name, game_id, body, updated_at) = row?;
        let mod_count = u32::try_from(parse_body(&id, &body)?.mods.len()).unwrap_or(u32::MAX);
        out.push(CollectionSummary {
            id,
            name,
            game_id,
            mod_count,
            updated_at,
        });
    }
    Ok(out)
}

/// Delete a stored collection; `false` if there was none with this id.
pub fn delete_collection(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM mod_collections WHERE id = ?1", [id])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::collection::CollectionConstraints;
    use crate::mods::collection::tests::installed;
    use crate::mods::model::Origin;
    use crate::storage::Database;

    fn db() -> Database {
        let db = Database::open_in_memory().unwrap();
        db.conn()
            .execute(
                "INSERT INTO servers(id, game_id, name, root_path, created_at)
                 VALUES ('s1','minecraft-java','S1','/s1','now'), ('s2','minecraft-java','S2','/s2','now')",
                [],
            )
            .unwrap();
        db
    }

    fn new_entry(action: HistoryAction, project: &str) -> NewHistoryEntry {
        NewHistoryEntry {
            action,
            source: Some("modrinth".into()),
            project: Some(project.into()),
            display_name: Some(project.to_uppercase()),
            from_version: None,
            to_version: Some("1.0".into()),
            outcome: Outcome::Applied,
            backup_path: Some("/b/1.zip".into()),
            error_code: None,
        }
    }

    #[test]
    fn enums_roundtrip_through_strings_and_serde() {
        for a in [
            HistoryAction::Install,
            HistoryAction::Update,
            HistoryAction::Remove,
            HistoryAction::Enable,
            HistoryAction::Disable,
            HistoryAction::LoadOrder,
            HistoryAction::ApplyCollection,
        ] {
            assert_eq!(HistoryAction::parse(a.as_str()), Some(a));
            assert_eq!(serde_json::to_string(&a).unwrap(), format!("\"{}\"", a.as_str()));
        }
        for o in [Outcome::Applied, Outcome::RolledBack, Outcome::Failed] {
            assert_eq!(Outcome::parse(o.as_str()), Some(o));
            assert_eq!(serde_json::to_string(&o).unwrap(), format!("\"{}\"", o.as_str()));
        }
        assert_eq!(HistoryAction::parse("nope"), None);
        assert_eq!(Outcome::parse("nope"), None);
    }

    #[test]
    fn record_and_list_batches() {
        let db = db();
        let c = db.conn();
        let b1 = record_batch(
            c,
            "s1",
            &[new_entry(HistoryAction::Install, "a"), new_entry(HistoryAction::Remove, "b")],
        )
        .unwrap();
        let b2 = record_batch(c, "s2", &[new_entry(HistoryAction::Enable, "c")]).unwrap();
        assert_ne!(b1, b2);

        let s1 = list(c, Some("s1"), 10).unwrap();
        assert_eq!(s1.len(), 2);
        assert_eq!(s1[0].project.as_deref(), Some("b"), "newest first");
        assert_eq!(s1[0].action, HistoryAction::Remove);
        assert_eq!(s1[1].action, HistoryAction::Install);
        assert!(s1.iter().all(|e| e.batch_id == b1 && e.server_id == "s1"));
        assert_eq!(s1[0].at, s1[1].at);
        assert_eq!(s1[1].backup_path.as_deref(), Some("/b/1.zip"));
        assert_eq!(s1[1].outcome, Outcome::Applied);

        let all = list(c, None, 10).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].server_id, "s2");
        assert_eq!(list(c, None, 1).unwrap().len(), 1);
        assert!(list(c, Some("missing"), 10).unwrap().is_empty());
    }

    #[test]
    fn empty_batch_writes_nothing() {
        let db = db();
        record_batch(db.conn(), "s1", &[]).unwrap();
        assert!(list(db.conn(), None, 10).unwrap().is_empty());
    }

    #[test]
    fn batch_is_atomic() {
        let db = db();
        // Unknown server violates the foreign key: nothing must be stored.
        let err = record_batch(db.conn(), "ghost", &[new_entry(HistoryAction::Install, "a")]).unwrap_err();
        assert_eq!(err.code(), "db");
        assert!(list(db.conn(), None, 10).unwrap().is_empty());
    }

    #[test]
    fn history_is_deleted_with_server() {
        let db = db();
        record_batch(db.conn(), "s1", &[new_entry(HistoryAction::Install, "a")]).unwrap();
        db.conn().execute("DELETE FROM servers WHERE id = 's1'", []).unwrap();
        assert!(list(db.conn(), None, 10).unwrap().is_empty());
    }

    #[test]
    fn entries_for_changes_compares_by_key() {
        let a = installed("a", "v1", Origin::Ugsm);
        let b = installed("b", "v1", Origin::Ugsm);
        let mut c = installed("c", "v1", Origin::Ugsm);
        c.version_label = None;
        let d = installed("d", "v1", Origin::Ugsm);
        let before = vec![a.clone(), b.clone(), c.clone(), d.clone()];

        let mut b2 = installed("b", "v2", Origin::Ugsm);
        b2.enabled = false;
        let mut c2 = c.clone();
        c2.enabled = false;
        let e = installed("e", "v7", Origin::Ugsm);
        let after = vec![e.clone(), b2, c2, d];

        let rows = entries_for_changes(&before, &after, Outcome::RolledBack, Some("/bk"), Some("hash_mismatch"));
        let summary: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.action,
                    r.project.clone().unwrap(),
                    r.from_version.clone(),
                    r.to_version.clone(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (HistoryAction::Remove, "a".into(), Some("v1-label".into()), None),
                (HistoryAction::Install, "e".into(), None, Some("v7-label".into())),
                (
                    HistoryAction::Update,
                    "b".into(),
                    Some("v1-label".into()),
                    Some("v2-label".into())
                ),
                (
                    HistoryAction::Disable,
                    "b".into(),
                    Some("v2-label".into()),
                    Some("v2-label".into())
                ),
                // No label → falls back to the source version id.
                (HistoryAction::Disable, "c".into(), Some("v1".into()), Some("v1".into())),
            ]
        );
        assert!(rows.iter().all(|r| r.outcome == Outcome::RolledBack
            && r.backup_path.as_deref() == Some("/bk")
            && r.error_code.as_deref() == Some("hash_mismatch")
            && r.source.as_deref() == Some("modrinth")));
        assert_eq!(rows[1].display_name.as_deref(), Some("E"));

        // Enable is reported too, and identical sets yield nothing.
        let mut off = a.clone();
        off.enabled = false;
        let rows = entries_for_changes(&[off], std::slice::from_ref(&a), Outcome::Applied, None, None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, HistoryAction::Enable);
        assert!(entries_for_changes(&before, &before, Outcome::Applied, None, None).is_empty());
    }

    #[test]
    fn collections_crud() {
        let db = db();
        let c = db.conn();
        let mut zeta = ModCollection::from_installed(
            "zeta",
            &crate::mods::model::ModTarget {
                game_id: "minecraft-java".into(),
                game_version: None,
                loader: None,
            },
            &[installed("a", "v1", Origin::Ugsm), installed("b", "v1", Origin::Ugsm)],
            false,
        );
        let alpha = ModCollection::new("Alpha", "valheim", CollectionConstraints::default());
        save_collection(c, &zeta).unwrap();
        save_collection(c, &alpha).unwrap();

        assert_eq!(load_collection(c, &zeta.id).unwrap(), Some(zeta.clone()));
        assert_eq!(load_collection(c, "missing").unwrap(), None);

        let list = list_collections(c).unwrap();
        assert_eq!(
            list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            vec!["Alpha", "zeta"]
        );
        assert_eq!(list[1].mod_count, 2);
        assert_eq!(list[1].game_id, "minecraft-java");
        assert_eq!(list[0].mod_count, 0);

        // Upsert keeps one row and updates it.
        zeta.rename("Beta").unwrap();
        zeta.mods.pop();
        save_collection(c, &zeta).unwrap();
        let list = list_collections(c).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].name, "Beta");
        assert_eq!(list[1].mod_count, 1);
        assert_eq!(list[1].updated_at, zeta.updated_at);
        assert_eq!(load_collection(c, &zeta.id).unwrap().unwrap().name, "Beta");

        assert!(delete_collection(c, &zeta.id).unwrap());
        assert!(!delete_collection(c, &zeta.id).unwrap());
        assert_eq!(list_collections(c).unwrap().len(), 1);
    }

    #[test]
    fn corrupt_stored_collection_is_reported() {
        let db = db();
        db.conn()
            .execute(
                "INSERT INTO mod_collections(id, name, game_id, body, updated_at)
                 VALUES ('x', 'X', 'g', '{oops', 'now')",
                [],
            )
            .unwrap();
        assert_eq!(load_collection(db.conn(), "x").unwrap_err().code(), "collection_invalid");
        assert_eq!(list_collections(db.conn()).unwrap_err().code(), "collection_invalid");
    }
}
