//! SQLite storage backend (`PRAGMA user_version = 1`, `PRAGMA foreign_keys = ON`,
//! `STRICT` tables `units`, `unit_globals`, `u_<unit>_<table>`).
//!
//! Ported from `packages/storage/storage-sqlite/src/{schema,unit,backend,index}.ts`.

use std::path::Path;
use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::{self, Value};
use rusqlite::{Connection, OptionalExtension, params};

/// Monotonic schema version stamped LAST in `PRAGMA user_version`.
pub const STORAGE_SQLITE_SCHEMA_VERSION: u32 = 1;

/// Supported SQLite journal modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JournalMode {
    #[default]
    Wal,
    Delete,
    Truncate,
    Persist,
}

impl JournalMode {
    pub fn as_pragma(self) -> &'static str {
        match self {
            Self::Wal => "WAL",
            Self::Delete => "DELETE",
            Self::Truncate => "TRUNCATE",
            Self::Persist => "PERSIST",
        }
    }
}

/// Errors from SQLite storage operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqliteStorageError {
    SchemaVersionMismatch {
        expected: u32,
        actual: u32,
    },
    UnitVersionMismatch {
        unit: String,
        expected: u32,
        actual: u32,
    },
    InvalidIdentifier(String),
    Sqlite(String),
    Json(String),
}

impl std::fmt::Display for SqliteStorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SchemaVersionMismatch { expected, actual } => write!(
                f,
                "sqlite storage schema version mismatch: expected {expected}, found {actual}"
            ),
            Self::UnitVersionMismatch {
                unit,
                expected,
                actual,
            } => write!(
                f,
                "sqlite unit `{unit}` version mismatch: expected {expected}, found {actual}"
            ),
            Self::InvalidIdentifier(name) => write!(f, "invalid sqlite identifier `{name}`"),
            Self::Sqlite(msg) => write!(f, "sqlite error: {msg}"),
            Self::Json(msg) => write!(f, "json error: {msg}"),
        }
    }
}

impl std::error::Error for SqliteStorageError {}

fn validate_ident(name: &str) -> Result<(), SqliteStorageError> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(SqliteStorageError::InvalidIdentifier(name.into()));
    };
    if !first.is_ascii_lowercase()
        || !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Err(SqliteStorageError::InvalidIdentifier(name.into()));
    }
    Ok(())
}

/// SQLite storage backend managing `units`, `unit_globals`, and per-table `u_<unit>_<table>`.
#[derive(Clone)]
pub struct SqliteStorageBackend {
    conn: Arc<Mutex<Connection>>,
}

impl SqliteStorageBackend {
    pub fn open_in_memory() -> Result<Self, SqliteStorageError> {
        let conn =
            Connection::open_in_memory().map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        Self::init(conn, JournalMode::Delete)
    }

    pub fn open(
        path: impl AsRef<Path>,
        journal_mode: JournalMode,
    ) -> Result<Self, SqliteStorageError> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        }
        let conn = Connection::open(path).map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        Self::init(conn, journal_mode)
    }

    fn init(conn: Connection, journal_mode: JournalMode) -> Result<Self, SqliteStorageError> {
        conn.execute_batch(&format!(
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = {};",
            journal_mode.as_pragma()
        ))
        .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;

        let current_ver: u32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;

        if current_ver != 0 && current_ver != STORAGE_SQLITE_SCHEMA_VERSION {
            return Err(SqliteStorageError::SchemaVersionMismatch {
                expected: STORAGE_SQLITE_SCHEMA_VERSION,
                actual: current_ver,
            });
        }

        if current_ver == 0 {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS units (
                    name TEXT PRIMARY KEY,
                    version INTEGER NOT NULL
                 ) STRICT;
                 CREATE TABLE IF NOT EXISTS unit_globals (
                    unit TEXT PRIMARY KEY REFERENCES units(name) ON DELETE CASCADE,
                    value TEXT NOT NULL
                 ) STRICT;",
            )
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
            // Stamp user_version LAST so crashes before DDL leave user_version == 0.
            conn.pragma_update(None, "user_version", STORAGE_SQLITE_SCHEMA_VERSION)
                .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Register or verify a unit and create its `u_<unit>_<table>` tables.
    pub fn open_unit(
        &self,
        unit: &str,
        version: u32,
        tables: &[&str],
    ) -> Result<SqliteUnitHandle, SqliteStorageError> {
        validate_ident(unit)?;
        for t in tables {
            validate_ident(t)?;
        }
        let conn = self.conn.lock().expect("sqlite conn lock poisoned");
        let existing: Option<u32> = conn
            .query_row(
                "SELECT version FROM units WHERE name = ?1",
                params![unit],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;

        match existing {
            Some(found) if found != version => {
                return Err(SqliteStorageError::UnitVersionMismatch {
                    unit: unit.into(),
                    expected: version,
                    actual: found,
                });
            }
            None => {
                conn.execute(
                    "INSERT INTO units (name, version) VALUES (?1, ?2)",
                    params![unit, version],
                )
                .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
            }
            Some(_) => {}
        }

        for t in tables {
            let sql = format!(
                "CREATE TABLE IF NOT EXISTS u_{unit}_{t} (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                 ) STRICT;"
            );
            conn.execute_batch(&sql)
                .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        }

        Ok(SqliteUnitHandle {
            conn: self.conn.clone(),
            unit: unit.to_owned(),
        })
    }
}

/// Handle to a single unit within a `SqliteStorageBackend`.
#[derive(Clone)]
pub struct SqliteUnitHandle {
    conn: Arc<Mutex<Connection>>,
    unit: String,
}

impl SqliteUnitHandle {
    pub fn get_global(&self) -> Result<Option<Value>, SqliteStorageError> {
        let conn = self.conn.lock().expect("sqlite conn lock poisoned");
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM unit_globals WHERE unit = ?1",
                params![self.unit],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        raw.map(|s| serde_json::from_str(&s).map_err(|e| SqliteStorageError::Json(e.to_string())))
            .transpose()
    }

    pub fn set_global(&self, value: &Value) -> Result<(), SqliteStorageError> {
        let encoded =
            serde_json::to_string(value).map_err(|e| SqliteStorageError::Json(e.to_string()))?;
        let conn = self.conn.lock().expect("sqlite conn lock poisoned");
        conn.execute(
            "INSERT INTO unit_globals (unit, value) VALUES (?1, ?2)
             ON CONFLICT(unit) DO UPDATE SET value = excluded.value",
            params![self.unit, encoded],
        )
        .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        Ok(())
    }

    pub fn get_record(&self, table: &str, key: &str) -> Result<Option<Value>, SqliteStorageError> {
        validate_ident(table)?;
        let conn = self.conn.lock().expect("sqlite conn lock poisoned");
        let sql = format!("SELECT value FROM u_{}_{} WHERE key = ?1", self.unit, table);
        let raw: Option<String> = conn
            .query_row(&sql, params![key], |row| row.get(0))
            .optional()
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        raw.map(|s| serde_json::from_str(&s).map_err(|e| SqliteStorageError::Json(e.to_string())))
            .transpose()
    }

    pub fn set_record(
        &self,
        table: &str,
        key: &str,
        value: &Value,
    ) -> Result<(), SqliteStorageError> {
        validate_ident(table)?;
        let encoded =
            serde_json::to_string(value).map_err(|e| SqliteStorageError::Json(e.to_string()))?;
        let conn = self.conn.lock().expect("sqlite conn lock poisoned");
        let sql = format!(
            "INSERT INTO u_{}_{} (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            self.unit, table
        );
        conn.execute(&sql, params![key, encoded])
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        Ok(())
    }

    pub fn delete_record(&self, table: &str, key: &str) -> Result<bool, SqliteStorageError> {
        validate_ident(table)?;
        let conn = self.conn.lock().expect("sqlite conn lock poisoned");
        let sql = format!("DELETE FROM u_{}_{} WHERE key = ?1", self.unit, table);
        let count = conn
            .execute(&sql, params![key])
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        Ok(count > 0)
    }

    pub fn list_records(&self, table: &str) -> Result<Vec<(String, Value)>, SqliteStorageError> {
        validate_ident(table)?;
        let conn = self.conn.lock().expect("sqlite conn lock poisoned");
        let sql = format!(
            "SELECT key, value FROM u_{}_{} ORDER BY key ASC",
            self.unit, table
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
        let rows = stmt
            .query_map([], |row| {
                let k: String = row.get(0)?;
                let v: String = row.get(1)?;
                Ok((k, v))
            })
            .map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;

        let mut out = Vec::new();
        for row in rows {
            let (k, raw) = row.map_err(|e| SqliteStorageError::Sqlite(e.to_string()))?;
            let val: Value =
                serde_json::from_str(&raw).map_err(|e| SqliteStorageError::Json(e.to_string()))?;
            out.push((k, val));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn sqlite_storage_strict_tables_and_version_check() {
        let backend = SqliteStorageBackend::open_in_memory().unwrap();
        let unit = backend.open_unit("workspace", 2, &["workspaces"]).unwrap();
        unit.set_global(&json!({ "initialized": true })).unwrap();
        assert_eq!(unit.get_global().unwrap().unwrap()["initialized"], true);

        unit.set_record("workspaces", "w1", &json!({ "title": "Root" }))
            .unwrap();
        assert_eq!(unit.list_records("workspaces").unwrap().len(), 1);
        assert!(unit.delete_record("workspaces", "w1").unwrap());

        assert!(matches!(
            backend.open_unit("workspace", 3, &["workspaces"]),
            Err(SqliteStorageError::UnitVersionMismatch { .. })
        ));
    }
}
