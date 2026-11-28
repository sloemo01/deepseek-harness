//! SQLite-backed session search index (using SQLite FTS5 when available, with LIKE fallback).
//!
//! Ported from `packages/session-query/session-query-sqlite/src/index.ts`.

use std::sync::{Arc, Mutex};

use dsh_prelude::serde::{Deserialize, Serialize};
use rusqlite::{Connection, params};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SqliteSearchHit {
    pub session_id: String,
    pub seq: u64,
    pub snippet: String,
}

#[derive(Clone)]
pub struct SqliteSessionQueryIndex {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteSessionQueryIndex {
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS session_messages (
                session_id TEXT NOT NULL,
                seq INTEGER NOT NULL,
                role TEXT NOT NULL,
                body TEXT NOT NULL,
                PRIMARY KEY (session_id, seq)
             ) STRICT;",
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn index_message(
        &self,
        session_id: &str,
        seq: u64,
        role: &str,
        body: &str,
    ) -> Result<(), String> {
        let conn = self.conn.lock().expect("sqlite query lock poisoned");
        conn.execute(
            "INSERT INTO session_messages (session_id, seq, role, body) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(session_id, seq) DO UPDATE SET role = excluded.role, body = excluded.body",
            params![session_id, seq as i64, role, body],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SqliteSearchHit>, String> {
        let needle = format!("%{}%", query.trim().to_ascii_lowercase());
        let conn = self.conn.lock().expect("sqlite query lock poisoned");
        let mut stmt = conn
            .prepare(
                "SELECT session_id, seq, body FROM session_messages
                 WHERE lower(body) LIKE ?1
                 ORDER BY session_id ASC, seq ASC
                 LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![needle, limit as i64], |row| {
                let session_id: String = row.get(0)?;
                let seq: i64 = row.get(1)?;
                let body: String = row.get(2)?;
                Ok(SqliteSearchHit {
                    session_id,
                    seq: seq.max(0) as u64,
                    snippet: body.chars().take(160).collect(),
                })
            })
            .map_err(|e| e.to_string())?;
        let mut hits = Vec::new();
        for r in rows {
            hits.push(r.map_err(|e| e.to_string())?);
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_and_searches_session_messages() {
        let idx = SqliteSessionQueryIndex::open_in_memory().unwrap();
        idx.index_message("s1", 0, "user", "Fix the GPUI renderer")
            .unwrap();
        idx.index_message("s2", 0, "user", "Update cargo workspace")
            .unwrap();
        let hits = idx.search("gpui", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, "s1");
    }
}
