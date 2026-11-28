//! SQLite Segment storage schema constants, DDL, pragmas, and identity checks.
//!
//! Matches `packages/session/session-persistence-sqlite/src/sqlite.ts`.

use dsh_core::events::SESSION_FORMAT_VERSION;
use dsh_session_session_persistence::SessionPersistenceError;
use rusqlite::Connection;

/// Private Segment storage database schema version; incompatible versions are refused, never reset.
pub const SQLITE_SCHEMA_VERSION: u32 = 1;
/// SQLite `PRAGMA application_id` (`"DSPC"`).
pub const SQLITE_APPLICATION_ID: i32 = 0x44535043;
/// SQLite's logical Session format version.
pub const SQLITE_SESSION_FORMAT_VERSION: u32 = SESSION_FORMAT_VERSION;
/// Protocol busy timeout shared by every opener.
pub const BUSY_TIMEOUT_MS: u64 = 5000;
/// Default max events per newly written frame.
pub const DEFAULT_FRAME_EVENTS: usize = 64;
/// Maximum intentional wait before a routed live session batch starts writing.
pub const LIVE_WRITE_BATCH_MAX_DELAY_MS: u64 = 200;
/// Admitted live events that start a write before the delay elapses.
pub const LIVE_WRITE_BATCH_MAX_EVENTS: usize = 256;
/// Events one group commit holds before later batches wait for the next group.
pub const COMMIT_GROUP_MAX_EVENTS: usize = 1024;

/// Core Segment/Trace/Frame tables, unique index, and append-only triggers.
pub const CREATE_SCHEMA_SQL: &str = r#"
CREATE TABLE segments (
  segment_uuid TEXT PRIMARY KEY,
  parent_segment_uuid TEXT REFERENCES segments(segment_uuid),
  parent_end_seq INTEGER,
  base_seq INTEGER NOT NULL CHECK(base_seq >= 0),
  CHECK((parent_segment_uuid IS NULL AND parent_end_seq IS NULL AND base_seq = 0)
    OR (parent_segment_uuid IS NOT NULL AND parent_end_seq IS NOT NULL AND parent_end_seq >= 0 AND parent_segment_uuid != segment_uuid))
) STRICT;
CREATE TABLE traces (
  trace_uuid TEXT PRIMARY KEY,
  header TEXT NOT NULL,
  tail_segment_uuid TEXT NOT NULL REFERENCES segments(segment_uuid),
  inherited_count INTEGER NOT NULL CHECK(inherited_count >= 0)
) STRICT;
CREATE UNIQUE INDEX exclusive_trace_head ON traces(tail_segment_uuid);
CREATE TABLE frames (
  segment_uuid TEXT NOT NULL REFERENCES segments(segment_uuid),
  start_seq INTEGER NOT NULL CHECK(start_seq >= 0),
  end_seq INTEGER NOT NULL CHECK(end_seq > start_seq),
  codec INTEGER NOT NULL CHECK(codec IN (0, 1)),
  payload BLOB NOT NULL,
  PRIMARY KEY(segment_uuid, start_seq)
) STRICT;
CREATE TRIGGER frames_no_update BEFORE UPDATE ON frames BEGIN SELECT RAISE(ABORT, 'frames are append-only'); END;
CREATE TRIGGER frames_no_delete BEFORE DELETE ON frames BEGIN SELECT RAISE(ABORT, 'frames are append-only'); END;
CREATE TRIGGER segments_no_reparent BEFORE UPDATE OF parent_segment_uuid, parent_end_seq, base_seq ON segments
  BEGIN SELECT RAISE(ABORT, 'segment ancestry is immutable'); END;
"#;

/// Ancestor index table and triggers maintained in the same transaction as each new Segment.
pub const CREATE_ANCESTRY_SCHEMA_SQL: &str = r#"
CREATE TABLE segment_ancestors (
  segment_uuid TEXT NOT NULL REFERENCES segments(segment_uuid),
  ancestor_uuid TEXT NOT NULL REFERENCES segments(segment_uuid),
  end_seq INTEGER NOT NULL CHECK(end_seq >= 0),
  PRIMARY KEY(segment_uuid, ancestor_uuid),
  CHECK(segment_uuid != ancestor_uuid)
) STRICT, WITHOUT ROWID;
CREATE TRIGGER segments_index_ancestors AFTER INSERT ON segments WHEN NEW.parent_segment_uuid IS NOT NULL BEGIN
  INSERT INTO segment_ancestors VALUES (NEW.segment_uuid, NEW.parent_segment_uuid, NEW.parent_end_seq);
  INSERT INTO segment_ancestors SELECT NEW.segment_uuid, ancestor_uuid, end_seq
    FROM segment_ancestors WHERE segment_uuid = NEW.parent_segment_uuid;
END;
CREATE TRIGGER ancestors_no_update BEFORE UPDATE ON segment_ancestors
  BEGIN SELECT RAISE(ABORT, 'segment ancestry is immutable'); END;
CREATE TRIGGER ancestors_no_delete BEFORE DELETE ON segment_ancestors
  BEGIN SELECT RAISE(ABORT, 'segment ancestry is immutable'); END;
"#;

/// Initialize a fresh SQLite Segment store or verify an existing one.
///
/// Refuses foreign `application_id`, mismatched `user_version`, or non-empty
/// uninitialized databases with `SESSION_STORAGE_FORMAT` without mutating them.
pub fn init_or_verify_schema(conn: &Connection) -> Result<(), SessionPersistenceError> {
    conn.execute_batch(&format!(
        "PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL; PRAGMA busy_timeout = {BUSY_TIMEOUT_MS};"
    ))
    .map_err(|err| SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string()))?;

    conn.execute_batch("BEGIN IMMEDIATE").map_err(|err| {
        SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string())
    })?;

    let result = (|| -> Result<(), SessionPersistenceError> {
        let user_version: u32 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|err| {
                SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string())
            })?;
        let app_id: i32 = conn
            .query_row("PRAGMA application_id", [], |row| row.get(0))
            .map_err(|err| {
                SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string())
            })?;

        if user_version == SQLITE_SCHEMA_VERSION && app_id == SQLITE_APPLICATION_ID {
            return Ok(());
        }

        if user_version == 0 && app_id == 0 {
            let object_count: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type IN ('table', 'index', 'trigger', 'view')",
                    [],
                    |row| row.get(0),
                )
                .map_err(|err| {
                    SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string())
                })?;
            if object_count > 0 {
                return Err(SessionPersistenceError::storage(
                    "SESSION_STORAGE_FORMAT",
                    "SQLite database is non-empty with uninitialized schema identity",
                ));
            }
            conn.execute_batch(CREATE_SCHEMA_SQL).map_err(|err| {
                SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string())
            })?;
            conn.execute_batch(CREATE_ANCESTRY_SCHEMA_SQL)
                .map_err(|err| {
                    SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string())
                })?;
            conn.execute_batch(&format!(
                "PRAGMA application_id = {SQLITE_APPLICATION_ID}; PRAGMA user_version = {SQLITE_SCHEMA_VERSION};"
            ))
            .map_err(|err| {
                SessionPersistenceError::storage("SESSION_STORAGE_FORMAT", err.to_string())
            })?;
            return Ok(());
        }

        Err(SessionPersistenceError::storage(
            "SESSION_STORAGE_FORMAT",
            format!(
                "incompatible SQLite segment database identity (application_id=0x{app_id:08X}, user_version={user_version})"
            ),
        ))
    })();

    match result {
        Ok(()) => {
            conn.execute_batch("COMMIT").map_err(|err| {
                SessionPersistenceError::storage("SESSION_STORAGE_UNKNOWN", err.to_string())
            })?;
            Ok(())
        }
        Err(err) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_schema_enforces_immutability_and_indexes_ancestors() {
        let conn = Connection::open_in_memory().unwrap();
        init_or_verify_schema(&conn).unwrap();
        // Idempotent re-verification succeeds.
        init_or_verify_schema(&conn).unwrap();

        // Insert root + child + grandchild segments and verify trigger populates segment_ancestors.
        conn.execute(
            "INSERT INTO segments (segment_uuid, parent_segment_uuid, parent_end_seq, base_seq) VALUES ('s0', NULL, NULL, 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO segments (segment_uuid, parent_segment_uuid, parent_end_seq, base_seq) VALUES ('s1', 's0', 5, 5)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO segments (segment_uuid, parent_segment_uuid, parent_end_seq, base_seq) VALUES ('s2', 's1', 10, 10)",
            [],
        )
        .unwrap();
        let ancestor_count: i64 = conn
            .query_row(
                "SELECT count(*) FROM segment_ancestors WHERE segment_uuid = 's2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ancestor_count, 2);

        // Append-only trigger rejects frame updates/deletes.
        conn.execute(
            "INSERT INTO frames (segment_uuid, start_seq, end_seq, codec, payload) VALUES ('s0', 0, 1, 0, X'7B7D')",
            [],
        )
        .unwrap();
        assert!(
            conn.execute("DELETE FROM frames WHERE segment_uuid = 's0'", [])
                .is_err()
        );
    }

    #[test]
    fn refuses_foreign_or_nonempty_uninitialized_database() {
        let foreign = Connection::open_in_memory().unwrap();
        foreign
            .execute_batch("CREATE TABLE other (x INTEGER);")
            .unwrap();
        assert!(matches!(
            init_or_verify_schema(&foreign),
            Err(SessionPersistenceError::Storage {
                code: "SESSION_STORAGE_FORMAT",
                ..
            })
        ));
    }
}
