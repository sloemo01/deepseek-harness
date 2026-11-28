//! JSON storage backend ported from `packages/storage/storage-json`.
//!
//! The backend stores human-readable, pretty-printed JSON. `single` units are
//! one atomically replaced document; `per-record` units are a tree of one
//! version-stamped document per record. The filesystem protocol preserves the
//! TypeScript behavior: same-directory temporary file, file fsync, atomic
//! rename, and parent-directory fsync on POSIX.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::Local;
use dsh_storage_storage::units::u034c::{
    KvFacet, KvSnapshot, KvUnit, KvUnitDescriptor, KvUnitLayout, StorageBackend, StorageError,
    StorageErrorCode, is_valid_unit_name,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Plugin configuration. `root` intentionally has no default: assemblies must
/// state where durable user data lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub root: PathBuf,
}

fn io_failure(unit: &str, operation: &str, error: &std::io::Error) -> StorageError {
    StorageError::new(
        StorageErrorCode::MalformedMedium,
        format!("unit '{unit}': {operation} failed: {error}"),
    )
}

fn invalid_input(message: impl Into<String>) -> StorageError {
    StorageError::new(StorageErrorCode::MalformedMedium, message)
}

/// Durably replace `path` with `data` using the same publish protocol as the
/// TypeScript implementation.
pub fn write_atomic(path: &Path, data: &str) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(".{}.tmp", Uuid::new_v4()));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        fsync_directory(parent)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Persist a directory entry change on POSIX. Windows cannot fsync a directory
/// through this representation and the TypeScript implementation skips it too.
pub fn fsync_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let _ = path;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        File::open(path)?.sync_all()
    }
}

/// In-memory authoritative state of one unit.
#[derive(Debug, Clone, PartialEq)]
pub struct UnitState {
    pub version: u32,
    pub global: Value,
    pub tables: HashMap<String, HashMap<String, Value>>,
}

impl UnitState {
    fn empty(descriptor: &KvUnitDescriptor) -> Self {
        Self {
            version: descriptor.version,
            global: Value::Null,
            tables: descriptor
                .tables
                .iter()
                .map(|table| (table.clone(), HashMap::new()))
                .collect(),
        }
    }

    fn snapshot(&self) -> KvSnapshot {
        KvSnapshot {
            tables: self.tables.clone(),
            global: self.global.clone(),
        }
    }
}

/// Serialize one whole-unit document exactly in the TypeScript shape.
pub fn serialize_unit(name: &str, state: &UnitState) -> String {
    let mut tables = Map::new();
    for (table, records) in &state.tables {
        tables.insert(
            table.clone(),
            Value::Object(
                records
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
        );
    }
    let document = json!({
        "unit": { "name": name, "version": state.version },
        "global": state.global,
        "tables": tables,
    });
    format!(
        "{}\n",
        serde_json::to_string_pretty(&document).expect("JSON serialization cannot fail")
    )
}

/// Parse and validate one whole-unit document.
pub fn parse_unit(text: &str, descriptor: &KvUnitDescriptor) -> Result<UnitState, StorageError> {
    let document: Value = serde_json::from_str(text).map_err(|error| {
        StorageError::malformed(format!(
            "unit '{}': file is not valid JSON: {error}",
            descriptor.name
        ))
    })?;
    let object = document.as_object().ok_or_else(|| {
        StorageError::malformed(format!(
            "unit '{}': file is not a JSON object",
            descriptor.name
        ))
    })?;
    let unit = object.get("unit").and_then(Value::as_object);
    let header_valid = unit.is_some_and(|header| {
        header.get("name").and_then(Value::as_str) == Some(descriptor.name.as_str())
            && header.get("version").and_then(Value::as_u64).is_some()
    });
    if !header_valid {
        return Err(StorageError::malformed(format!(
            "unit '{}': missing or foreign unit header",
            descriptor.name
        )));
    }
    let version = unit
        .and_then(|header| header.get("version"))
        .and_then(Value::as_u64)
        .expect("validated above") as u32;
    if version != descriptor.version && !descriptor.compatible_versions.contains(&version) {
        return Err(StorageError::version_mismatch(format!(
            "unit '{}': stored version {version} is not accepted by version {}",
            descriptor.name, descriptor.version
        )));
    }
    let tables_value = object.get("tables").ok_or_else(|| {
        StorageError::malformed(format!(
            "unit '{}': tables is not an object",
            descriptor.name
        ))
    })?;
    if !tables_value.is_object() {
        return Err(StorageError::malformed(format!(
            "unit '{}': tables is not an object",
            descriptor.name
        )));
    }
    let tables_object = tables_value.as_object().expect("checked above");
    let mut state = UnitState {
        version,
        global: object.get("global").cloned().unwrap_or(Value::Null),
        tables: HashMap::new(),
    };
    for table in &descriptor.tables {
        let mut records = HashMap::new();
        if let Some(value) = tables_object.get(table) {
            let record_object =
                value
                    .as_object()
                    .filter(|_| !value.is_array())
                    .ok_or_else(|| {
                        StorageError::malformed(format!(
                            "unit '{}': table '{table}' is not an object",
                            descriptor.name
                        ))
                    })?;
            for (key, record) in record_object {
                records.insert(key.clone(), record.clone());
            }
        }
        state.tables.insert(table.clone(), records);
    }
    Ok(state)
}

/// Serialize one per-record document: version header plus record.
pub fn serialize_record(version: u32, value: &Value) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(&json!({ "version": version, "record": value }))
            .expect("JSON serialization cannot fail")
    )
}

/// Parse one per-record document. Foreign malformed/stale documents read as
/// absent rather than bricking the whole unit.
pub fn parse_record(text: &str, versions: &[u32]) -> Option<Value> {
    let document: Value = serde_json::from_str(text).ok()?;
    let object = document.as_object()?;
    let stamped = object.get("version")?.as_u64()? as u32;
    if !versions.contains(&stamped) {
        return None;
    }
    object.get("record").cloned()
}

fn validate_descriptor(descriptor: &KvUnitDescriptor) -> Result<(), StorageError> {
    if !is_valid_unit_name(&descriptor.name) {
        return Err(invalid_input(format!(
            "invalid unit name '{}'",
            descriptor.name
        )));
    }
    for table in &descriptor.tables {
        if !is_valid_unit_name(table) {
            return Err(invalid_input(format!(
                "invalid table name '{table}' in unit '{}'",
                descriptor.name
            )));
        }
    }
    Ok(())
}

fn ensure_private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

struct BackendShared {
    root: PathBuf,
    open: Mutex<HashMap<String, Arc<dyn KvUnit>>>,
    closed: AtomicBool,
}

impl BackendShared {
    fn release_unit(&self, name: &str) {
        self.open
            .lock()
            .expect("json backend open units poisoned")
            .remove(name);
    }
}

/// JSON backend: owns the configured file-tree root and serves the KV facet.
pub struct JsonStorageBackend {
    shared: Arc<BackendShared>,
    facet: Arc<JsonKvFacet>,
}

impl JsonStorageBackend {
    pub fn new(config: Config) -> Self {
        let shared = Arc::new(BackendShared {
            root: config.root,
            open: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
        });
        Self {
            facet: Arc::new(JsonKvFacet {
                shared: Arc::clone(&shared),
            }),
            shared,
        }
    }

    pub fn root(&self) -> &Path {
        &self.shared.root
    }
}

#[async_trait]
impl StorageBackend for JsonStorageBackend {
    fn kv(&self) -> Option<Arc<dyn KvFacet>> {
        Some(self.facet.clone())
    }

    async fn close(&self) -> Result<(), StorageError> {
        self.shared.closed.store(true, Ordering::SeqCst);
        let units: Vec<Arc<dyn KvUnit>> = self
            .shared
            .open
            .lock()
            .expect("json backend open units poisoned")
            .values()
            .cloned()
            .collect();
        let mut first_error = None;
        for unit in units {
            if let Err(error) = unit.close().await {
                first_error.get_or_insert(error);
            }
        }
        if let Some(error) = first_error {
            Err(error)
        } else {
            Ok(())
        }
    }
}

struct JsonKvFacet {
    shared: Arc<BackendShared>,
}

#[async_trait]
impl KvFacet for JsonKvFacet {
    async fn open(&self, descriptor: KvUnitDescriptor) -> Result<Arc<dyn KvUnit>, StorageError> {
        if self.shared.closed.load(Ordering::SeqCst) {
            return Err(StorageError::closed("json backend is closed"));
        }
        validate_descriptor(&descriptor)?;
        if self
            .shared
            .open
            .lock()
            .expect("json backend open units poisoned")
            .contains_key(&descriptor.name)
        {
            return Err(invalid_input(format!(
                "unit '{}' is already open; a unit has exactly one live handle",
                descriptor.name
            )));
        }
        ensure_private_dir(&self.shared.root)
            .map_err(|error| io_failure(&descriptor.name, "create backend root", &error))?;
        let unit_name = descriptor.name.clone();
        let unit: Arc<dyn KvUnit> = match descriptor.layout {
            KvUnitLayout::Single => Arc::new(SingleJsonUnit::open(
                descriptor,
                self.shared.root.clone(),
                Arc::clone(&self.shared),
            )?),
            KvUnitLayout::PerRecord => Arc::new(PerRecordJsonUnit::new(
                descriptor,
                self.shared.root.clone(),
                Arc::clone(&self.shared),
            )),
        };
        if self.shared.closed.load(Ordering::SeqCst) {
            unit.close().await?;
            return Err(StorageError::closed("json backend is closed"));
        }
        self.shared
            .open
            .lock()
            .expect("json backend open units poisoned")
            .insert(unit_name, unit.clone());
        Ok(unit)
    }
}

struct SingleJsonUnit {
    descriptor: KvUnitDescriptor,
    path: PathBuf,
    state: Mutex<UnitState>,
    closed: AtomicBool,
    backend: Arc<BackendShared>,
}

impl SingleJsonUnit {
    fn open(
        descriptor: KvUnitDescriptor,
        root: PathBuf,
        backend: Arc<BackendShared>,
    ) -> Result<Self, StorageError> {
        let path = root.join(format!("{}.json", descriptor.name));
        let mut state = match fs::read_to_string(&path) {
            Ok(text) => parse_unit(&text, &descriptor)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                UnitState::empty(&descriptor)
            }
            Err(error) => return Err(io_failure(&descriptor.name, "read unit", &error)),
        };
        // Opening does not restamp the file; the next publish writes the current stamp.
        state.version = descriptor.version;
        Ok(Self {
            path,
            descriptor,
            state: Mutex::new(state),
            closed: AtomicBool::new(false),
            backend,
        })
    }

    fn assert_open(&self) -> Result<(), StorageError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(StorageError::closed(format!(
                "unit '{}' is closed",
                self.descriptor.name
            )));
        }
        Ok(())
    }

    fn publish(&self, state: &UnitState) -> Result<(), StorageError> {
        write_atomic(&self.path, &serialize_unit(&self.descriptor.name, state))
            .map_err(|error| io_failure(&self.descriptor.name, "publish unit", &error))
    }
}

#[async_trait]
impl KvUnit for SingleJsonUnit {
    async fn load_all(&self) -> Result<KvSnapshot, StorageError> {
        self.assert_open()?;
        Ok(self
            .state
            .lock()
            .expect("json unit state poisoned")
            .snapshot())
    }

    async fn put_record(&self, table: &str, key: &str, value: Value) -> Result<(), StorageError> {
        self.assert_open()?;
        let mut state = self.state.lock().expect("json unit state poisoned");
        if !state.tables.contains_key(table) {
            return Err(invalid_input(format!(
                "unit '{}' does not declare table '{table}'",
                self.descriptor.name
            )));
        }
        let previous = state
            .tables
            .get_mut(table)
            .expect("checked above")
            .insert(key.to_string(), value);
        if let Err(error) = self.publish(&state) {
            let records = state.tables.get_mut(table).expect("checked above");
            match previous {
                Some(old) => {
                    records.insert(key.to_string(), old);
                }
                None => {
                    records.remove(key);
                }
            }
            return Err(error);
        }
        Ok(())
    }

    async fn delete_record(&self, table: &str, key: &str) -> Result<(), StorageError> {
        self.delete_records(table, &[key.to_string()]).await
    }

    async fn delete_records(&self, table: &str, keys: &[String]) -> Result<(), StorageError> {
        self.assert_open()?;
        let mut state = self.state.lock().expect("json unit state poisoned");
        if !state.tables.contains_key(table) {
            return Err(invalid_input(format!(
                "unit '{}' does not declare table '{table}'",
                self.descriptor.name
            )));
        }
        let mut removed = HashMap::new();
        {
            let records = state.tables.get_mut(table).expect("checked above");
            for key in keys.iter().collect::<std::collections::HashSet<_>>() {
                if let Some(value) = records.remove(key.as_str()) {
                    removed.insert(key.to_string(), value);
                }
            }
        }
        if removed.is_empty() {
            return Ok(());
        }
        if let Err(error) = self.publish(&state) {
            let records = state.tables.get_mut(table).expect("checked above");
            for (key, value) in removed {
                records.insert(key, value);
            }
            return Err(error);
        }
        Ok(())
    }

    async fn set_global(&self, value: Value) -> Result<(), StorageError> {
        self.assert_open()?;
        if !self.descriptor.has_global {
            return Err(invalid_input(format!(
                "unit '{}' does not declare a global slot",
                self.descriptor.name
            )));
        }
        let mut state = self.state.lock().expect("json unit state poisoned");
        let previous = std::mem::replace(&mut state.global, value);
        if let Err(error) = self.publish(&state) {
            state.global = previous;
            return Err(error);
        }
        Ok(())
    }

    async fn close(&self) -> Result<(), StorageError> {
        self.closed.store(true, Ordering::SeqCst);
        self.backend.release_unit(&self.descriptor.name);
        Ok(())
    }
}

fn is_safe_record_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

fn assert_safe_key(unit: &str, key: &str) -> Result<(), StorageError> {
    if is_safe_record_key(key) {
        Ok(())
    } else {
        Err(invalid_input(format!(
            "unit '{unit}': per-record key '{key}' is not path-safe (must match [a-zA-Z0-9_-]+)"
        )))
    }
}

struct PerRecordJsonUnit {
    descriptor: KvUnitDescriptor,
    dir: PathBuf,
    closed: AtomicBool,
    unusable: Mutex<Option<StorageError>>,
    backend: Arc<BackendShared>,
}

impl PerRecordJsonUnit {
    fn new(descriptor: KvUnitDescriptor, root: PathBuf, backend: Arc<BackendShared>) -> Self {
        Self {
            dir: root.join(&descriptor.name),
            descriptor,
            closed: AtomicBool::new(false),
            unusable: Mutex::new(None),
            backend,
        }
    }

    fn assert_open(&self) -> Result<(), StorageError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(StorageError::closed(format!(
                "unit '{}' is closed",
                self.descriptor.name
            )));
        }
        if let Some(error) = self
            .unusable
            .lock()
            .expect("json unit failure poisoned")
            .as_ref()
        {
            return Err(error.clone());
        }
        Ok(())
    }

    fn table_dir(&self, table: &str) -> Result<PathBuf, StorageError> {
        if !self
            .descriptor
            .tables
            .iter()
            .any(|declared| declared == table)
        {
            return Err(invalid_input(format!(
                "unit '{}' does not declare table '{table}'",
                self.descriptor.name
            )));
        }
        Ok(self.dir.join(table))
    }

    fn write_document(&self, path: &Path, value: &Value) -> Result<(), StorageError> {
        if let Some(parent) = path.parent() {
            ensure_private_dir(parent).map_err(|error| {
                io_failure(&self.descriptor.name, "create record directory", &error)
            })?;
        }
        write_atomic(path, &serialize_record(self.descriptor.version, value))
            .map_err(|error| io_failure(&self.descriptor.name, "write record", &error))
    }

    fn remove_documents(&self, dir: &Path, keys: &[String]) -> Result<(), StorageError> {
        let mut staged = Vec::<(PathBuf, PathBuf)>::new();
        let mut staging_error = None;
        for key in keys {
            let from = dir.join(format!("{key}.json"));
            let to = dir.join(format!("{key}.json.deleting"));
            match fs::rename(&from, &to) {
                Ok(()) => staged.push((from, to)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    staging_error = Some(error);
                    break;
                }
            }
        }
        if staging_error.is_none() && !staged.is_empty() {
            if let Err(error) = fsync_directory(dir) {
                staging_error = Some(error);
            }
        }
        if let Some(error) = staging_error {
            let mut restore_failed = false;
            for (from, to) in &staged {
                if fs::rename(to, from).is_err() {
                    restore_failed = true;
                }
            }
            if !staged.is_empty() && fsync_directory(dir).is_err() {
                restore_failed = true;
            }
            if !restore_failed {
                return Err(io_failure(
                    &self.descriptor.name,
                    "stage batch delete",
                    &error,
                ));
            }
            let failure = StorageError::unknown_state(format!(
                "unit '{}' could not restore a failed batch delete; its state is unknown",
                self.descriptor.name
            ));
            *self.unusable.lock().expect("json unit failure poisoned") = Some(failure.clone());
            return Err(failure);
        }
        // The staged entries are already unreadable; cleanup failure leaves inert residue.
        for (_, to) in staged {
            let _ = fs::remove_file(to);
        }
        Ok(())
    }
}

fn read_record(path: &Path, versions: &[u32]) -> Option<Value> {
    parse_record(&fs::read_to_string(path).ok()?, versions)
}

fn load_table_records(
    records: &mut HashMap<String, Value>,
    versions: &[u32],
    dir: &Path,
) -> Result<(), StorageError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_failure("per-record", "read table directory", &error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| io_failure("per-record", "read table entry", &error))?;
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(key) = name.strip_suffix(".json") else {
            continue;
        };
        if !is_safe_record_key(key) {
            continue;
        }
        if let Some(record) = read_record(&entry.path(), versions) {
            records.insert(key.to_string(), record);
        }
    }
    Ok(())
}

fn bootstrap_legacy_unit(
    descriptor: &KvUnitDescriptor,
    dir: &Path,
    state: &mut UnitState,
) -> Result<(), StorageError> {
    let legacy_path = dir
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{}.json", descriptor.name));
    let text = match fs::read_to_string(legacy_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_failure(&descriptor.name, "read legacy unit", &error)),
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return Ok(());
    };
    let Some(unit) = document.get("unit").and_then(Value::as_object) else {
        return Ok(());
    };
    if unit.get("name").and_then(Value::as_str) != Some(descriptor.name.as_str()) {
        return Ok(());
    }
    let Some(stamped) = unit
        .get("version")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
    else {
        return Ok(());
    };
    if !descriptor.accepted_versions().contains(&stamped) {
        return Ok(());
    }
    let Some(tables) = document.get("tables").and_then(Value::as_object) else {
        return Ok(());
    };
    for (table, records_value) in tables {
        let Some(target) = state.tables.get_mut(table) else {
            continue;
        };
        let Some(records) = records_value.as_object() else {
            continue;
        };
        for (key, value) in records {
            let path = dir.join(table).join(format!("{key}.json"));
            if let Some(parent) = path.parent() {
                ensure_private_dir(parent).map_err(|error| {
                    io_failure(&descriptor.name, "create bootstrap directory", &error)
                })?;
            }
            write_atomic(&path, &serialize_record(descriptor.version, value))
                .map_err(|error| io_failure(&descriptor.name, "bootstrap legacy record", &error))?;
            target.insert(key.clone(), value.clone());
        }
    }
    Ok(())
}

fn load_per_record_state(
    descriptor: &KvUnitDescriptor,
    dir: &Path,
) -> Result<UnitState, StorageError> {
    let versions = descriptor.accepted_versions();
    let mut state = UnitState::empty(descriptor);
    let entries = match fs::read_dir(dir) {
        Ok(entries) => Some(entries),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(io_failure(&descriptor.name, "read unit directory", &error)),
    };
    let mut has_new_state = false;
    if let Some(entries) = entries {
        for entry in entries {
            let entry =
                entry.map_err(|error| io_failure(&descriptor.name, "read unit entry", &error))?;
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if path.is_dir() {
                if let Some(records) = state.tables.get_mut(&name) {
                    load_table_records(records, &versions, &path)?;
                    has_new_state = true;
                }
            } else if name == "global.json" && descriptor.has_global {
                if let Some(global) = read_record(&path, &versions) {
                    state.global = global;
                }
                has_new_state = true;
            }
        }
    }
    if !has_new_state {
        bootstrap_legacy_unit(descriptor, dir, &mut state)?;
    }
    Ok(state)
}

#[async_trait]
impl KvUnit for PerRecordJsonUnit {
    async fn load_all(&self) -> Result<KvSnapshot, StorageError> {
        self.assert_open()?;
        load_per_record_state(&self.descriptor, &self.dir).map(|state| state.snapshot())
    }

    async fn put_record(&self, table: &str, key: &str, value: Value) -> Result<(), StorageError> {
        self.assert_open()?;
        assert_safe_key(&self.descriptor.name, key)?;
        let path = self.table_dir(table)?.join(format!("{key}.json"));
        self.write_document(&path, &value)
    }

    async fn delete_record(&self, table: &str, key: &str) -> Result<(), StorageError> {
        self.delete_records(table, &[key.to_string()]).await
    }

    async fn delete_records(&self, table: &str, keys: &[String]) -> Result<(), StorageError> {
        self.assert_open()?;
        let dir = self.table_dir(table)?;
        let mut unique = Vec::new();
        for key in keys {
            assert_safe_key(&self.descriptor.name, key)?;
            if !unique.contains(key) {
                unique.push(key.clone());
            }
        }
        self.remove_documents(&dir, &unique)
    }

    async fn backup_record(&self, table: &str, key: &str) -> Option<Result<String, StorageError>> {
        Some((|| {
            self.assert_open()?;
            assert_safe_key(&self.descriptor.name, key)?;
            let path = self.table_dir(table)?.join(format!("{key}.json"));
            let stamp = Local::now().format("%Y%m%d%H%M");
            let moved = path.with_file_name(format!("{key}.json.bak.{stamp}"));
            fs::rename(&path, &moved)
                .map_err(|error| io_failure(&self.descriptor.name, "back up record", &error))?;
            Ok(moved.to_string_lossy().to_string())
        })())
    }

    async fn set_global(&self, value: Value) -> Result<(), StorageError> {
        self.assert_open()?;
        if !self.descriptor.has_global {
            return Err(invalid_input(format!(
                "unit '{}' does not declare a global slot",
                self.descriptor.name
            )));
        }
        self.write_document(&self.dir.join("global.json"), &value)
    }

    async fn close(&self) -> Result<(), StorageError> {
        self.closed.store(true, Ordering::SeqCst);
        self.backend.release_unit(&self.descriptor.name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor(layout: KvUnitLayout) -> KvUnitDescriptor {
        KvUnitDescriptor {
            name: "settings".into(),
            version: 2,
            tables: vec!["records".into()],
            has_global: true,
            layout,
            compatible_versions: vec![1],
        }
    }

    #[test]
    fn record_documents_discard_foreign_content() {
        assert_eq!(
            parse_record("{\"version\":2,\"record\":1}", &[2]),
            Some(json!(1))
        );
        assert_eq!(parse_record("{\"version\":1,\"record\":1}", &[2]), None);
        assert_eq!(parse_record("not json", &[2]), None);
    }

    #[test]
    fn whole_unit_round_trips_shape() {
        let d = descriptor(KvUnitLayout::Single);
        let mut state = UnitState::empty(&d);
        state.global = json!({"enabled": true});
        state
            .tables
            .get_mut("records")
            .unwrap()
            .insert("a".into(), json!({"x": 1}));
        let parsed = parse_unit(&serialize_unit("settings", &state), &d).unwrap();
        assert_eq!(parsed.global, state.global);
        assert_eq!(parsed.tables["records"]["a"], json!({"x": 1}));
    }
}
