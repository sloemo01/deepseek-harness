//! SQLite session persistence (`PRAGMA user_version = 7`, `STRICT` tables for sessions,
//! contiguous append-only events, and leases).
//!
//! Ported from `packages/session/session-persistence-sqlite/src/index.ts`.

use std::path::Path;
use std::sync::{Arc, Mutex};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};
use rusqlite::{Connection, OptionalExtension, params};

/// Monotonic SQLite session schema version stamped LAST via `PRAGMA user_version`.
pub const SESSION_SQLITE_SCHEMA_VERSION: u32 = 7;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SqliteSessionHeader {
    pub version: u32,
    pub session_id: String,
    pub created_at: i64,
    #[serde(default)]
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SqliteSessionEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: u64,
    pub time: i64,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqliteSessionError {
    SchemaVersionMismatch { expected: u32, actual: u32 },
    NotFound(String),
    AlreadyExists(String),
    NonContiguousSeq { expected: u64, actual: u64 },
    LeaseHeld { session_id: String, owner: String },
    Sqlite(String),
    Json(String),
}

impl std::fmt::Display for SqliteSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SchemaVersionMismatch { expected, actual } => write!(
                f,
                "session sqlite schema version mismatch: expected {expected}, found {actual}"
            ),
            Self::NotFound(id) => write!(f, "session `{id}` not found"),
            Self::AlreadyExists(id) => write!(f, "session `{id}` already exists"),
            Self::NonContiguousSeq { expected, actual } => {
                write!(
                    f,
                    "non-contiguous event seq: expected {expected}, got {actual}"
                )
            }
            Self::LeaseHeld { session_id, owner } => {
                write!(f, "lease for `{session_id}` held by `{owner}`")
            }
            Self::Sqlite(msg) => write!(f, "sqlite error: {msg}"),
            Self::Json(msg) => write!(f, "json error: {msg}"),
        }
    }
}

impl std::error::Error for SqliteSessionError {}

/// SQLite-backed durable session store.
#[derive(Clone)]
pub struct SqliteSessionStore {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteSessionStore {
    pub fn open_in_memory() -> Result<Self, SqliteSessionError> {
        let conn =
            Connection::open_in_memory().map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        Self::init(conn)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self, SqliteSessionError> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        }
        let conn = Connection::open(path).map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, SqliteSessionError> {
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        let ver: u32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        if ver != 0 && ver != SESSION_SQLITE_SCHEMA_VERSION {
            return Err(SqliteSessionError::SchemaVersionMismatch {
                expected: SESSION_SQLITE_SCHEMA_VERSION,
                actual: ver,
            });
        }
        if ver == 0 {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS sessions (
                    session_id TEXT PRIMARY KEY,
                    version INTEGER NOT NULL,
                    created_at INTEGER NOT NULL,
                    header_json TEXT NOT NULL,
                    next_seq INTEGER NOT NULL DEFAULT 0
                 ) STRICT;
                 CREATE TABLE IF NOT EXISTS events (
                    session_id TEXT NOT NULL REFERENCES sessions(session_id) ON DELETE CASCADE,
                    seq INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    time INTEGER NOT NULL,
                    payload_json TEXT NOT NULL,
                    PRIMARY KEY (session_id, seq)
                 ) STRICT;
                 CREATE TABLE IF NOT EXISTS leases (
                    session_id TEXT PRIMARY KEY REFERENCES sessions(session_id) ON DELETE CASCADE,
                    owner_token TEXT NOT NULL,
                    expires_at_ms INTEGER NOT NULL
                 ) STRICT;",
            )
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
            conn.pragma_update(None, "user_version", SESSION_SQLITE_SCHEMA_VERSION)
                .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        }
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn create_session(&self, header: &SqliteSessionHeader) -> Result<(), SqliteSessionError> {
        let header_json =
            serde_json::to_string(header).map_err(|e| SqliteSessionError::Json(e.to_string()))?;
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM sessions WHERE session_id = ?1",
                params![header.session_id],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?
            .unwrap_or(false);
        if exists {
            return Err(SqliteSessionError::AlreadyExists(header.session_id.clone()));
        }
        conn.execute(
            "INSERT INTO sessions (session_id, version, created_at, header_json, next_seq)
             VALUES (?1, ?2, ?3, ?4, 0)",
            params![
                header.session_id,
                header.version,
                header.created_at,
                header_json
            ],
        )
        .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        Ok(())
    }

    pub fn append_events(
        &self,
        session_id: &str,
        events: &[SqliteSessionEvent],
    ) -> Result<(), SqliteSessionError> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn
            .transaction()
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        let mut expected: u64 = tx
            .query_row(
                "SELECT next_seq FROM sessions WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?
            .ok_or_else(|| SqliteSessionError::NotFound(session_id.into()))?;

        for ev in events {
            if ev.seq != expected {
                return Err(SqliteSessionError::NonContiguousSeq {
                    expected,
                    actual: ev.seq,
                });
            }
            let payload =
                serde_json::to_string(ev).map_err(|e| SqliteSessionError::Json(e.to_string()))?;
            tx.execute(
                "INSERT INTO events (session_id, seq, kind, time, payload_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![session_id, ev.seq as i64, ev.kind, ev.time, payload],
            )
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
            expected += 1;
        }
        tx.execute(
            "UPDATE sessions SET next_seq = ?1 WHERE session_id = ?2",
            params![expected as i64, session_id],
        )
        .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        tx.commit()
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        Ok(())
    }

    pub fn load_session(
        &self,
        session_id: &str,
    ) -> Result<(SqliteSessionHeader, Vec<SqliteSessionEvent>), SqliteSessionError> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let header_json: String = conn
            .query_row(
                "SELECT header_json FROM sessions WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?
            .ok_or_else(|| SqliteSessionError::NotFound(session_id.into()))?;
        let header: SqliteSessionHeader = serde_json::from_str(&header_json)
            .map_err(|e| SqliteSessionError::Json(e.to_string()))?;

        let mut stmt = conn
            .prepare("SELECT payload_json FROM events WHERE session_id = ?1 ORDER BY seq ASC")
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        let rows = stmt
            .query_map(params![session_id], |row| row.get::<_, String>(0))
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;

        let mut events = Vec::new();
        for row in rows {
            let raw = row.map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
            let ev: SqliteSessionEvent =
                serde_json::from_str(&raw).map_err(|e| SqliteSessionError::Json(e.to_string()))?;
            events.push(ev);
        }
        Ok((header, events))
    }

    pub fn acquire_lease(
        &self,
        session_id: &str,
        owner: &str,
        ttl_ms: i64,
        now_ms: i64,
    ) -> Result<(), SqliteSessionError> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let existing: Option<(String, i64)> = conn
            .query_row(
                "SELECT owner_token, expires_at_ms FROM leases WHERE session_id = ?1",
                params![session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        if let Some((held_owner, exp)) = existing
            && held_owner != owner
            && exp > now_ms
        {
            return Err(SqliteSessionError::LeaseHeld {
                session_id: session_id.into(),
                owner: held_owner,
            });
        }
        conn.execute(
            "INSERT INTO leases (session_id, owner_token, expires_at_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(session_id) DO UPDATE SET owner_token = excluded.owner_token, expires_at_ms = excluded.expires_at_ms",
            params![session_id, owner, now_ms + ttl_ms],
        )
        .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        Ok(())
    }

    pub fn release_lease(&self, session_id: &str, owner: &str) -> Result<bool, SqliteSessionError> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let n = conn
            .execute(
                "DELETE FROM leases WHERE session_id = ?1 AND owner_token = ?2",
                params![session_id, owner],
            )
            .map_err(|e| SqliteSessionError::Sqlite(e.to_string()))?;
        Ok(n > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn sqlite_session_append_load_and_lease_exclusivity() {
        let store = SqliteSessionStore::open_in_memory().unwrap();
        store
            .create_session(&SqliteSessionHeader {
                version: 4,
                session_id: "s1".into(),
                created_at: 10,
                is_seeded: false,
                parent_session_id: None,
                delegation_depth: None,
            })
            .unwrap();
        store
            .append_events(
                "s1",
                &[SqliteSessionEvent {
                    kind: "turn/start".into(),
                    seq: 0,
                    time: 11,
                    data: json!({ "turn": 1 }),
                    surface_op: None,
                    ignorable: None,
                }],
            )
            .unwrap();

        let (hdr, evs) = store.load_session("s1").unwrap();
        assert_eq!(hdr.session_id, "s1");
        assert_eq!(evs.len(), 1);

        store.acquire_lease("s1", "owner-a", 5000, 100).unwrap();
        assert!(matches!(
            store.acquire_lease("s1", "owner-b", 5000, 200),
            Err(SqliteSessionError::LeaseHeld { .. })
        ));
        assert!(store.release_lease("s1", "owner-a").unwrap());
        store.acquire_lease("s1", "owner-b", 5000, 200).unwrap();
    }
}
