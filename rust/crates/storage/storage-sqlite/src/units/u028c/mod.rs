//! SQLite storage backend ported from `packages/storage/storage-sqlite`.
//!
//! One SQLite database hosts every routed unit as document-per-row JSON. The
//! physical schema uses `PRAGMA user_version = 1`, unit metadata tables and
//! per-unit record tables exactly as the TypeScript backend.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dsh_storage_storage::units::u034c::{
    KvFacet, KvSnapshot, KvUnit, KvUnitDescriptor, StorageBackend, StorageError, StorageErrorCode,
    is_valid_unit_name,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Physical layout version stored in `PRAGMA user_version`.
pub const STORAGE_SQLITE_SCHEMA_VERSION: i64 = 1;

/// Durable journal modes accepted by the TypeScript contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JournalMode {
    #[default]
    Wal,
    Delete,
    Truncate,
    Persist,
}

impl JournalMode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Wal => "WAL",
            Self::Delete => "DELETE",
            Self::Truncate => "TRUNCATE",
            Self::Persist => "PERSIST",
        }
    }
}

/// Plugin configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Filesystem path or `:memory:`.
    pub path: PathBuf,
    #[serde(default)]
    pub journal_mode: JournalMode,
}

fn storage_failure(message: impl Into<String>) -> StorageError {
    StorageError::new(StorageErrorCode::MalformedMedium, message)
}

fn sqlite_failure(operation: &str, error: rusqlite::Error) -> StorageError {
    storage_failure(format!("sqlite {operation} failed: {error}"))
}

fn io_failure(operation: &str, error: std::io::Error) -> StorageError {
    storage_failure(format!(
        "sqlite filesystem setup for {operation} failed: {error}"
    ))
}

/// Physical table name for one unit table. Inputs are validated before use.
pub fn record_table_name(unit: &str, table: &str) -> String {
    format!("u_{unit}_{table}")
}

fn create_database_file(path: &Path) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

/// Open the database and apply pragmas/schema. A nonzero foreign
/// `user_version` rejects instead of being migrated in place.
pub fn open_database(path: &Path, journal_mode: JournalMode) -> Result<Connection, StorageError> {
    let memory = path.as_os_str() == ":memory:";
    if !memory {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| io_failure("create parent directory", error))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
            }
        }
        create_database_file(path).map_err(|error| io_failure("create database file", error))?;
    }
    let connection = if memory {
        Connection::open_in_memory()
    } else {
        Connection::open(path)
    }
    .map_err(|error| sqlite_failure("open", error))?;
    let configured = configure_database(&connection, path, journal_mode);
    if let Err(error) = configured {
        return Err(error);
    }
    Ok(connection)
}

fn configure_database(
    connection: &Connection,
    path: &Path,
    journal_mode: JournalMode,
) -> Result<(), StorageError> {
    connection
        .execute_batch("PRAGMA foreign_keys = ON")
        .map_err(|error| sqlite_failure("configure foreign keys", error))?;
    connection
        .pragma_update(None, "journal_mode", journal_mode.as_str())
        .map_err(|error| sqlite_failure("configure journal mode", error))?;
    let on_disk: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|error| sqlite_failure("read schema version", error))?;
    if on_disk != 0 && on_disk != STORAGE_SQLITE_SCHEMA_VERSION {
        return Err(StorageError::version_mismatch(format!(
            "storage database at \"{}\" has schema version {on_disk}, incompatible with this build ({STORAGE_SQLITE_SCHEMA_VERSION})",
            path.display()
        )));
    }
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS units (
               name    TEXT PRIMARY KEY,
               version INTEGER NOT NULL
             ) STRICT;
             CREATE TABLE IF NOT EXISTS unit_globals (
               unit  TEXT PRIMARY KEY REFERENCES units(name),
               value TEXT NOT NULL
             ) STRICT;",
        )
        .map_err(|error| sqlite_failure("create metadata schema", error))?;
    if on_disk == 0 {
        connection
            .pragma_update(None, "user_version", STORAGE_SQLITE_SCHEMA_VERSION)
            .map_err(|error| sqlite_failure("stamp schema version", error))?;
    }
    Ok(())
}

type SharedConnection = Arc<Mutex<Option<Connection>>>;

struct BackendShared {
    connection: SharedConnection,
    units: Mutex<HashMap<String, Arc<dyn KvUnit>>>,
    closed: AtomicBool,
    failure: Mutex<Option<StorageError>>,
}

impl BackendShared {
    fn ensure_usable(&self) -> Result<(), StorageError> {
        if let Some(error) = self
            .failure
            .lock()
            .expect("sqlite failure state poisoned")
            .as_ref()
        {
            return Err(error.clone());
        }
        if self.closed.load(Ordering::SeqCst) {
            return Err(StorageError::closed("sqlite storage backend is closed"));
        }
        Ok(())
    }

    fn connection(&self) -> Result<std::sync::MutexGuard<'_, Option<Connection>>, StorageError> {
        self.ensure_usable()?;
        let guard = self.connection.lock().expect("sqlite connection poisoned");
        if guard.is_none() {
            return Err(StorageError::closed("sqlite storage backend is closed"));
        }
        Ok(guard)
    }

    fn release_unit(&self, name: &str) {
        self.units
            .lock()
            .expect("sqlite open units poisoned")
            .remove(name);
    }

    fn retain_failure(&self, error: StorageError) {
        *self.failure.lock().expect("sqlite failure state poisoned") = Some(error);
    }
}

/// SQLite backend: owns one database connection and the open-unit table.
pub struct SqliteStorageBackend {
    shared: Arc<BackendShared>,
    facet: Arc<SqliteKvFacet>,
}

impl SqliteStorageBackend {
    pub fn new(config: Config) -> Result<Self, StorageError> {
        let connection = open_database(&config.path, config.journal_mode)?;
        let shared = Arc::new(BackendShared {
            connection: Arc::new(Mutex::new(Some(connection))),
            units: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
            failure: Mutex::new(None),
        });
        Ok(Self {
            facet: Arc::new(SqliteKvFacet {
                shared: Arc::clone(&shared),
            }),
            shared,
        })
    }
}

#[async_trait]
impl StorageBackend for SqliteStorageBackend {
    fn kv(&self) -> Option<Arc<dyn KvFacet>> {
        Some(self.facet.clone())
    }

    async fn close(&self) -> Result<(), StorageError> {
        self.shared.closed.store(true, Ordering::SeqCst);
        let units: Vec<Arc<dyn KvUnit>> = self
            .shared
            .units
            .lock()
            .expect("sqlite open units poisoned")
            .values()
            .cloned()
            .collect();
        let mut first_error = None;
        for unit in units {
            if let Err(error) = unit.close().await {
                first_error.get_or_insert(error);
            }
        }
        // Dropping the connection here releases the medium even if a caller
        // retains a closed unit handle; every unit primitive is closed-guarded.
        let _ = self
            .shared
            .connection
            .lock()
            .expect("sqlite connection poisoned")
            .take();
        if let Some(error) = first_error {
            Err(error)
        } else {
            Ok(())
        }
    }
}

struct SqliteKvFacet {
    shared: Arc<BackendShared>,
}

#[async_trait]
impl KvFacet for SqliteKvFacet {
    async fn open(&self, descriptor: KvUnitDescriptor) -> Result<Arc<dyn KvUnit>, StorageError> {
        self.shared.ensure_usable()?;
        if !is_valid_unit_name(&descriptor.name) {
            return Err(storage_failure(format!(
                "kv unit name '{}' violates ^[a-z][a-z0-9_]*$",
                descriptor.name
            )));
        }
        for table in &descriptor.tables {
            if !is_valid_unit_name(table) {
                return Err(storage_failure(format!(
                    "kv table name '{table}' in unit '{}' violates ^[a-z][a-z0-9_]*$",
                    descriptor.name
                )));
            }
        }
        if self
            .shared
            .units
            .lock()
            .expect("sqlite open units poisoned")
            .contains_key(&descriptor.name)
        {
            return Err(storage_failure(format!(
                "kv unit '{}' is already open (double-open is a caller bug)",
                descriptor.name
            )));
        }

        let stored_version = {
            let guard = self.shared.connection()?;
            let connection = guard.as_ref().expect("checked in connection()");
            let row = connection
                .query_row(
                    "SELECT version FROM units WHERE name = ?",
                    params![descriptor.name],
                    |row| row.get::<_, i64>(0),
                )
                .optional()
                .map_err(|error| sqlite_failure("read unit version", error))?;
            let stored_version = match row {
                None => {
                    connection
                        .execute(
                            "INSERT INTO units (name, version) VALUES (?, ?)",
                            params![descriptor.name, descriptor.version],
                        )
                        .map_err(|error| sqlite_failure("insert unit", error))?;
                    descriptor.version
                }
                Some(version) => {
                    let version = version as u32;
                    if version != descriptor.version
                        && !descriptor.compatible_versions.contains(&version)
                    {
                        return Err(StorageError::version_mismatch(format!(
                            "kv unit '{}' is stamped version {version} on the medium, incompatible with descriptor version {}",
                            descriptor.name, descriptor.version
                        )));
                    }
                    version
                }
            };
            for table in &descriptor.tables {
                connection
                    .execute_batch(&format!(
                        "CREATE TABLE IF NOT EXISTS \"{}\" (
                           key   TEXT PRIMARY KEY,
                           value TEXT NOT NULL
                         ) STRICT",
                        record_table_name(&descriptor.name, table)
                    ))
                    .map_err(|error| sqlite_failure("create record table", error))?;
            }
            stored_version
        };

        let unit: Arc<dyn KvUnit> = Arc::new(SqliteKvUnit {
            shared: Arc::clone(&self.shared),
            descriptor: descriptor.clone(),
            needs_version_stamp: Mutex::new(stored_version != descriptor.version),
            closed: AtomicBool::new(false),
        });
        self.shared
            .units
            .lock()
            .expect("sqlite open units poisoned")
            .insert(descriptor.name, unit.clone());
        Ok(unit)
    }
}

/// One opened SQLite KV unit. Values are JSON text in row stores; batches and
/// version restamping commit atomically.
pub struct SqliteKvUnit {
    shared: Arc<BackendShared>,
    descriptor: KvUnitDescriptor,
    needs_version_stamp: Mutex<bool>,
    closed: AtomicBool,
}

impl SqliteKvUnit {
    fn ensure_open(&self) -> Result<(), StorageError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(StorageError::closed(format!(
                "kv unit '{}' is closed",
                self.descriptor.name
            )));
        }
        self.shared.ensure_usable()
    }

    fn parse_value(&self, text: &str, slot: &str) -> Result<Value, StorageError> {
        serde_json::from_str(text).map_err(|error| {
            StorageError::malformed(format!(
                "kv unit '{}' holds unparsable JSON at {slot}: {error}",
                self.descriptor.name
            ))
        })
    }

    fn write_with<F>(&self, operation: F, transactional: bool) -> Result<(), StorageError>
    where
        F: FnOnce(&Connection) -> Result<i64, StorageError>,
    {
        let mut guard = self.shared.connection()?;
        let connection = guard.as_mut().expect("checked in connection()");
        let needs_stamp = *self
            .needs_version_stamp
            .lock()
            .expect("sqlite unit stamp poisoned");
        if !needs_stamp && !transactional {
            operation(connection)?;
            return Ok(());
        }
        connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|error| sqlite_failure("begin write transaction", error))?;
        let result = operation(connection);
        let commit_result = match result {
            Ok(changes) => {
                if needs_stamp && changes > 0 {
                    connection
                        .execute(
                            "UPDATE units SET version = ? WHERE name = ?",
                            params![self.descriptor.version, self.descriptor.name],
                        )
                        .map_err(|error| sqlite_failure("restamp unit version", error))?;
                }
                connection
                    .execute_batch("COMMIT")
                    .map_err(|error| sqlite_failure("commit write", error))?;
                if changes > 0 {
                    *self
                        .needs_version_stamp
                        .lock()
                        .expect("sqlite unit stamp poisoned") = false;
                }
                Ok(())
            }
            Err(error) => Err(error),
        };
        if let Err(error) = commit_result {
            if !connection.is_autocommit() {
                if let Err(rollback) = connection.execute_batch("ROLLBACK") {
                    let failure = StorageError::unknown_state(format!(
                        "kv unit '{}' write and rollback failed; the backend is unusable and must be closed and reopened: {rollback}",
                        self.descriptor.name
                    ));
                    self.shared.retain_failure(failure.clone());
                    return Err(failure);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    fn validate_table(&self, table: &str) -> Result<String, StorageError> {
        if !self
            .descriptor
            .tables
            .iter()
            .any(|declared| declared == table)
        {
            return Err(storage_failure(format!(
                "kv unit '{}' declared no table '{table}'",
                self.descriptor.name
            )));
        }
        Ok(record_table_name(&self.descriptor.name, table))
    }
}

#[async_trait]
impl KvUnit for SqliteKvUnit {
    async fn load_all(&self) -> Result<KvSnapshot, StorageError> {
        self.ensure_open()?;
        let guard = self.shared.connection()?;
        let connection = guard.as_ref().expect("checked in connection()");
        let mut snapshot = KvSnapshot::default();
        for table in &self.descriptor.tables {
            let physical = record_table_name(&self.descriptor.name, table);
            let mut statement = connection
                .prepare(&format!("SELECT key, value FROM \"{physical}\""))
                .map_err(|error| sqlite_failure("prepare record scan", error))?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|error| sqlite_failure("scan records", error))?;
            let mut records = HashMap::new();
            for row in rows {
                let (key, text) = row.map_err(|error| sqlite_failure("read record row", error))?;
                let value = self.parse_value(&text, &format!("table '{table}' key '{key}'"))?;
                records.insert(key, value);
            }
            snapshot.tables.insert(table.clone(), records);
        }
        if self.descriptor.has_global {
            let text = connection
                .query_row(
                    "SELECT value FROM unit_globals WHERE unit = ?",
                    params![self.descriptor.name],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .map_err(|error| sqlite_failure("read global", error))?;
            if let Some(text) = text {
                snapshot.global = self.parse_value(&text, "global slot")?;
            }
        }
        Ok(snapshot)
    }

    async fn put_record(&self, table: &str, key: &str, value: Value) -> Result<(), StorageError> {
        self.ensure_open()?;
        let physical = self.validate_table(table)?;
        let text = serde_json::to_string(&value).map_err(|error| {
            storage_failure(format!("record value is not JSON-serializable: {error}"))
        })?;
        let key = key.to_string();
        self.write_with(
            move |connection| {
                connection
                    .execute(
                        &format!(
                            "INSERT INTO \"{physical}\" (key, value) VALUES (?, ?) \
                             ON CONFLICT(key) DO UPDATE SET value = excluded.value"
                        ),
                        params![key, text],
                    )
                    .map(|changes| changes as i64)
                    .map_err(|error| sqlite_failure("upsert record", error))
            },
            false,
        )
    }

    async fn delete_record(&self, table: &str, key: &str) -> Result<(), StorageError> {
        self.ensure_open()?;
        let physical = self.validate_table(table)?;
        let key = key.to_string();
        self.write_with(
            move |connection| {
                connection
                    .execute(
                        &format!("DELETE FROM \"{physical}\" WHERE key = ?"),
                        params![key],
                    )
                    .map(|changes| changes as i64)
                    .map_err(|error| sqlite_failure("delete record", error))
            },
            false,
        )
    }

    async fn delete_records(&self, table: &str, keys: &[String]) -> Result<(), StorageError> {
        self.ensure_open()?;
        let physical = self.validate_table(table)?;
        if keys.is_empty() {
            return Ok(());
        }
        let unique: Vec<String> = keys
            .iter()
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        self.write_with(
            move |connection| {
                let mut changes = 0i64;
                for key in unique {
                    changes += connection
                        .execute(
                            &format!("DELETE FROM \"{physical}\" WHERE key = ?"),
                            params![key],
                        )
                        .map_err(|error| sqlite_failure("batch delete record", error))?
                        as i64;
                }
                Ok(changes)
            },
            true,
        )
    }

    async fn set_global(&self, value: Value) -> Result<(), StorageError> {
        self.ensure_open()?;
        if !self.descriptor.has_global {
            return Err(storage_failure(format!(
                "kv unit '{}' declared no global slot",
                self.descriptor.name
            )));
        }
        let text = serde_json::to_string(&value).map_err(|error| {
            storage_failure(format!("global value is not JSON-serializable: {error}"))
        })?;
        let unit = self.descriptor.name.clone();
        self.write_with(
            move |connection| {
                connection
                    .execute(
                        "INSERT INTO unit_globals (unit, value) VALUES (?, ?) \
                         ON CONFLICT(unit) DO UPDATE SET value = excluded.value",
                        params![unit, text],
                    )
                    .map(|changes| changes as i64)
                    .map_err(|error| sqlite_failure("upsert global", error))
            },
            false,
        )
    }

    async fn close(&self) -> Result<(), StorageError> {
        self.closed.store(true, Ordering::SeqCst);
        self.shared.release_unit(&self.descriptor.name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_table_names_follow_the_typescript_shape() {
        assert_eq!(
            record_table_name("settings", "records"),
            "u_settings_records"
        );
    }

    #[tokio::test]
    async fn memory_backend_round_trips_records_and_global() {
        let backend = SqliteStorageBackend::new(Config {
            path: PathBuf::from(":memory:"),
            journal_mode: JournalMode::Wal,
        })
        .unwrap();
        let facet = backend.kv().unwrap();
        let unit = facet
            .open(KvUnitDescriptor {
                name: "settings".into(),
                version: 1,
                tables: vec!["records".into()],
                has_global: true,
                layout: Default::default(),
                compatible_versions: vec![],
            })
            .await
            .unwrap();
        unit.put_record("records", "a", serde_json::json!({"x": 1}))
            .await
            .unwrap();
        unit.set_global(serde_json::json!({"enabled": true}))
            .await
            .unwrap();
        let snapshot = unit.load_all().await.unwrap();
        assert_eq!(snapshot.tables["records"]["a"], serde_json::json!({"x": 1}));
        assert_eq!(snapshot.global, serde_json::json!({"enabled": true}));
    }
}
