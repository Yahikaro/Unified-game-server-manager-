//! Local SQLite database (`ugsm.db`) with forward-only migrations.
//! See `docs/architecture/04-data-model.md`.

use crate::{Error, Result};
use rusqlite::Connection;
use std::path::Path;

/// Ordered list of migrations. Never edit a shipped migration; add a new one.
const MIGRATIONS: &[&str] = &[
    include_str!("../../migrations/0001_init.sql"),
    include_str!("../../migrations/0002_mods.sql"),
];

pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut conn)?;
        Ok(Self { conn })
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Number of configured servers per game, for the library screen.
    pub fn server_counts_by_game(&self) -> Result<Vec<(String, u32)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT game_id, COUNT(*) FROM servers GROUP BY game_id ORDER BY game_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// A row of the `servers` index.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ServerRow {
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub root_path: String,
    pub created_at: String,
}

/// Where a running server's host can be found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeRow {
    pub server_id: String,
    pub host_pid: u32,
    pub host_started_at: String,
}

impl Database {
    pub fn insert_server(&self, r: &ServerRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO servers(id, game_id, name, root_path, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![r.id, r.game_id, r.name, r.root_path, r.created_at],
        )?;
        Ok(())
    }

    pub fn servers(&self) -> Result<Vec<ServerRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, game_id, name, root_path, created_at FROM servers ORDER BY created_at")?;
        let rows = stmt.query_map([], |r| {
            Ok(ServerRow {
                id: r.get(0)?,
                game_id: r.get(1)?,
                name: r.get(2)?,
                root_path: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn server(&self, id: &str) -> Result<Option<ServerRow>> {
        Ok(self.servers()?.into_iter().find(|s| s.id == id))
    }

    pub fn rename_server(&self, id: &str, name: &str) -> Result<()> {
        self.conn
            .execute("UPDATE servers SET name = ?2 WHERE id = ?1", rusqlite::params![id, name])?;
        Ok(())
    }

    /// Forget a server (files on disk are not touched here).
    pub fn delete_server(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM servers WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn set_runtime(&self, r: &RuntimeRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO runtime_state(server_id, host_pid, host_started_at, pipe_name) VALUES (?1, ?2, ?3, '')
             ON CONFLICT(server_id) DO UPDATE SET host_pid = excluded.host_pid, host_started_at = excluded.host_started_at",
            rusqlite::params![r.server_id, r.host_pid, r.host_started_at],
        )?;
        Ok(())
    }

    pub fn clear_runtime(&self, server_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM runtime_state WHERE server_id = ?1", [server_id])?;
        Ok(())
    }

    pub fn runtimes(&self) -> Result<Vec<RuntimeRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT server_id, host_pid, host_started_at FROM runtime_state")?;
        let rows = stmt.query_map([], |r| {
            Ok(RuntimeRow {
                server_id: r.get(0)?,
                host_pid: r.get(1)?,
                host_started_at: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        // Opened by an older app after a newer one migrated it: refuse rather
        // than corrupt data.
        return Err(Error::DbTooNew {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
        tracing::info!(
            topic = "app",
            msg_key = "db.migrated",
            version = (i + 1) as i64,
            "database migrated"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_db_is_at_latest_version() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn reopening_is_idempotent_and_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ugsm.db");
        {
            let db = Database::open(&p).unwrap();
            db.conn()
                .execute(
                    "INSERT INTO servers(id, game_id, name, root_path, created_at) VALUES ('a','test-game','A','/a','now'), ('b','test-game','B','/b','now')",
                    [],
                )
                .unwrap();
        }
        let db = Database::open(&p).unwrap();
        assert_eq!(db.server_counts_by_game().unwrap(), vec![("test-game".to_string(), 2)]);
    }

    #[test]
    fn servers_and_runtime_rows() {
        let db = Database::open_in_memory().unwrap();
        let row = ServerRow {
            id: "a".into(),
            game_id: "g".into(),
            name: "A".into(),
            root_path: "/a".into(),
            created_at: "t".into(),
        };
        db.insert_server(&row).unwrap();
        db.rename_server("a", "Б").unwrap();
        assert_eq!(db.server("a").unwrap().unwrap().name, "Б");
        db.set_runtime(&RuntimeRow {
            server_id: "a".into(),
            host_pid: 1,
            host_started_at: "t".into(),
        })
        .unwrap();
        db.set_runtime(&RuntimeRow {
            server_id: "a".into(),
            host_pid: 2,
            host_started_at: "t2".into(),
        })
        .unwrap();
        assert_eq!(db.runtimes().unwrap()[0].host_pid, 2);
        db.delete_server("a").unwrap();
        assert!(db.runtimes().unwrap().is_empty(), "runtime row cascades");
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ugsm.db");
        {
            let c = Connection::open(&p).unwrap();
            c.pragma_update(None, "user_version", 999).unwrap();
        }
        let err = Database::open(&p).err().unwrap();
        assert_eq!(err.code(), "db_too_new");
    }
}
