//! Durable per-record `session_projcache` document store.
//!
//! This is the cache-domain slice of the JSON storage stack, kept inside the
//! lane boundary until the shared Rust storage-domain integration exists. It
//! preserves the externally visible medium: one pretty-printed document per
//! session at `<root>/session_projcache/sessions/<id>.json`, stamped with the
//! domain version and carrying `{ "record": ... }`.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::{chrono, tokio, uuid::Uuid};

use super::ProjectionCacheError;
use super::spec::{
    CheckpointRecord, PROJECTION_CACHE_DOMAIN_NAME, PROJECTION_CACHE_DOMAIN_SPEC,
    PROJECTION_CACHE_TABLE, accepts_domain_version, validate_checkpoint_record,
};

/// One durable change emitted after memory publication, in write-chain order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionCacheChange {
    pub domain: String,
    pub table: String,
    pub key: String,
    pub operation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

type ChangeListener = Arc<dyn Fn(&ProjectionCacheChange) + Send + Sync>;

/// Coherent in-memory table plus the per-session durable write chain.
///
/// Reads are synchronous from memory. Every replacement writes and fsyncs the
/// record document first, then mutates memory, then emits its change. Thus a
/// failed write leaves readers and the medium in the same prior state.
#[derive(Clone)]
pub struct ProjectionCacheStore {
    root: PathBuf,
    records: Arc<RwLock<HashMap<String, CheckpointRecord>>>,
    listeners: Arc<RwLock<Vec<ChangeListener>>>,
    write_chain: Arc<tokio::sync::Mutex<()>>,
    closed: Arc<AtomicBool>,
}

impl ProjectionCacheStore {
    /// Open the cache tree under one storage root, accepting the current and
    /// declared compatible document versions and applying the domain's
    /// `backup-and-skip` invalid-record policy.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, ProjectionCacheError> {
        let root = root.into();
        let records = load_records(&root)?;
        Ok(Self {
            root,
            records: Arc::new(RwLock::new(records)),
            listeners: Arc::new(RwLock::new(Vec::new())),
            write_chain: Arc::new(tokio::sync::Mutex::new(())),
            closed: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Read one session record synchronously from the coherent in-memory table.
    pub fn get(&self, key: &str) -> Option<CheckpointRecord> {
        self.assert_readable()
            .expect("projection cache store read after close");
        self.records
            .read()
            .expect("projection cache records lock poisoned")
            .get(key)
            .cloned()
    }

    /// Snapshot the in-memory table in key order.
    pub fn entries(&self) -> Vec<(String, CheckpointRecord)> {
        self.assert_readable()
            .expect("projection cache store read after close");
        let mut entries: Vec<_> = self
            .records
            .read()
            .expect("projection cache records lock poisoned")
            .iter()
            .map(|(key, record)| (key.clone(), record.clone()))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    /// Register a post-commit change listener.
    pub fn on_change(&self, listener: ChangeListener) {
        self.listeners
            .write()
            .expect("projection cache listeners lock poisoned")
            .push(listener);
    }

    /// Durably replace one session's complete checkpoint record.
    pub async fn put(
        &self,
        key: &str,
        record: CheckpointRecord,
    ) -> Result<(), ProjectionCacheError> {
        assert_safe_key(key)?;
        validate_checkpoint_record(&record)?;
        self.assert_readable()?;
        // Once queued, this write belongs to the drain set even when close()
        // begins before its slot. Close rejection happens only at enqueue time
        // (the assert above), matching the source domain write chain.
        let _chain = self.write_chain.lock().await;
        let path = self.record_path(key);
        let text = serialize_record_document(&record)?;
        let write_path = path.clone();
        tokio::task::spawn_blocking(move || {
            write_atomic(&write_path, &text).map_err(|error| io_error("write", &write_path, error))
        })
        .await
        .map_err(|error| ProjectionCacheError::Io {
            operation: "write",
            path: path.clone(),
            message: format!("durable write task failed: {error}"),
        })??;

        self.records
            .write()
            .expect("projection cache records lock poisoned")
            .insert(key.to_owned(), record.clone());
        let value = serde_json::to_value(record)
            .map_err(|error| ProjectionCacheError::Serialization(error.to_string()))?;
        self.emit(ProjectionCacheChange {
            domain: PROJECTION_CACHE_DOMAIN_NAME.to_owned(),
            table: PROJECTION_CACHE_TABLE.to_owned(),
            key: key.to_owned(),
            operation: "put".to_owned(),
            value: Some(value),
        });
        Ok(())
    }

    /// Reject new writes and drain already queued writes.
    pub async fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _drain = self.write_chain.lock().await;
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn assert_readable(&self) -> Result<(), ProjectionCacheError> {
        if self.is_closed() {
            Err(ProjectionCacheError::Closed)
        } else {
            Ok(())
        }
    }

    fn record_path(&self, key: &str) -> PathBuf {
        self.root
            .join(PROJECTION_CACHE_DOMAIN_NAME)
            .join(PROJECTION_CACHE_TABLE)
            .join(format!("{key}.json"))
    }

    fn emit(&self, change: ProjectionCacheChange) {
        let listeners = self
            .listeners
            .read()
            .expect("projection cache listeners lock poisoned")
            .clone();
        for listener in listeners {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(&change))).is_err()
            {
                dsh_prelude::tracing::warn!(
                    "domain '{PROJECTION_CACHE_DOMAIN_NAME}': domain/changed listener failed"
                );
            }
        }
    }
}

fn load_records(root: &Path) -> Result<HashMap<String, CheckpointRecord>, ProjectionCacheError> {
    let unit_dir = root.join(PROJECTION_CACHE_DOMAIN_NAME);
    let table_dir = unit_dir.join(PROJECTION_CACHE_TABLE);
    let mut records = HashMap::new();
    if table_dir.is_dir() {
        load_table_records(&table_dir, &mut records)?;
    } else {
        if unit_dir.exists() {
            // Match the backend open: an unreadable existing unit directory is
            // an I/O failure, while a missing one is simply an empty medium.
            if let Err(error) = fs::read_dir(&unit_dir) {
                return Err(io_error("read directory", &unit_dir, error));
            }
        }
        bootstrap_legacy_unit(root, &mut records)?;
    }
    Ok(records)
}

fn load_table_records(
    table_dir: &Path,
    records: &mut HashMap<String, CheckpointRecord>,
) -> Result<(), ProjectionCacheError> {
    let entries =
        fs::read_dir(table_dir).map_err(|error| io_error("read directory", table_dir, error))?;
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error("read directory entry", table_dir, error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type().map_or(false, |kind| kind.is_file()) || !name.ends_with(".json") {
            continue;
        }
        let key = &name[..name.len() - ".json".len()];
        if is_safe_key(key) {
            paths.push((key.to_owned(), entry.path()));
        }
    }
    paths.sort_by(|left, right| left.0.cmp(&right.0));
    for (key, path) in paths {
        match read_record_document(&path)? {
            RecordRead::Absent => {}
            RecordRead::Invalid(cause) => {
                let moved = backup_record(&path, &key)?;
                tracing_error(&format!(
                    "domain '{PROJECTION_CACHE_DOMAIN_NAME}': stored record '{key}' in table '{PROJECTION_CACHE_TABLE}' failed schema validation; moved to '{}' and treated as absent. Cause: {cause}",
                    moved.display(),
                ));
            }
            RecordRead::Valid(record) => {
                records.insert(key, record);
            }
        }
    }
    Ok(())
}

/// Materialize a legacy whole-unit v3+ archive as current-version per-record
/// documents when the new tree has not been materialized. The legacy file is
/// never modified or deleted.
fn bootstrap_legacy_unit(
    root: &Path,
    records: &mut HashMap<String, CheckpointRecord>,
) -> Result<(), ProjectionCacheError> {
    let legacy_path = root.join(format!("{PROJECTION_CACHE_DOMAIN_NAME}.json"));
    let text = match fs::read_to_string(&legacy_path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(io_error("read", &legacy_path, error)),
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return Ok(());
    };
    let Some(unit) = document.get("unit").and_then(Value::as_object) else {
        return Ok(());
    };
    if unit.get("name").and_then(Value::as_str) != Some(PROJECTION_CACHE_DOMAIN_NAME) {
        return Ok(());
    }
    if !unit
        .get("version")
        .is_some_and(|version| json_number_is_accepted_version(version))
    {
        return Ok(());
    }
    let Some(sessions) = document
        .get("tables")
        .and_then(Value::as_object)
        .and_then(|tables| tables.get(PROJECTION_CACHE_TABLE))
        .and_then(Value::as_object)
    else {
        return Ok(());
    };

    for (key, raw_record) in sessions {
        if !is_safe_key(key) {
            continue;
        }
        let path = root
            .join(PROJECTION_CACHE_DOMAIN_NAME)
            .join(PROJECTION_CACHE_TABLE)
            .join(format!("{key}.json"));
        let text = serialize_record_value_document(raw_record.clone())?;
        write_atomic(&path, &text).map_err(|error| io_error("write", &path, error))?;
        let parsed: Result<CheckpointRecord, _> = serde_json::from_value(raw_record.clone());
        match parsed {
            Ok(record) if validate_checkpoint_record(&record).is_ok() => {
                records.insert(key.clone(), record);
            }
            Ok(_) | Err(_) => {
                let cause = match parsed {
                    Ok(record) => validate_checkpoint_record(&record).err().map_or_else(
                        || "invalid checkpoint record".to_owned(),
                        |error| error.to_string(),
                    ),
                    Err(error) => error.to_string(),
                };
                let moved = backup_record(&path, key)?;
                tracing_error(&format!(
                    "domain '{PROJECTION_CACHE_DOMAIN_NAME}': stored record '{key}' in table '{PROJECTION_CACHE_TABLE}' failed schema validation; moved to '{}' and treated as absent. Cause: {cause}",
                    moved.display(),
                ));
            }
        }
    }
    Ok(())
}

fn json_number_is_accepted_version(value: &Value) -> bool {
    value.as_f64().is_some_and(|number| {
        accepts_domain_version(number as u32) && number == f64::from(number as u32)
    })
}

enum RecordRead {
    Absent,
    Invalid(String),
    Valid(CheckpointRecord),
}

fn read_record_document(path: &Path) -> Result<RecordRead, ProjectionCacheError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        // The per-record backend treats every unreadable document as foreign
        // and therefore absent; one bad file never bricks the unit.
        Err(_) => return Ok(RecordRead::Absent),
    };
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return Ok(RecordRead::Absent);
    };
    let Some(object) = document.as_object() else {
        return Ok(RecordRead::Absent);
    };
    if !object
        .get("version")
        .is_some_and(|version| json_number_is_accepted_version(version))
    {
        return Ok(RecordRead::Absent);
    }
    let raw_record = object.get("record").cloned().unwrap_or(Value::Null);
    let record: CheckpointRecord = match serde_json::from_value(raw_record) {
        Ok(record) => record,
        Err(error) => return Ok(RecordRead::Invalid(error.to_string())),
    };
    if let Err(error) = validate_checkpoint_record(&record) {
        return Ok(RecordRead::Invalid(error.to_string()));
    }
    Ok(RecordRead::Valid(record))
}

/// Serialize one per-record document exactly like the JSON backend:
/// two-space pretty JSON with a trailing newline. Checkpoint rows are written
/// in their preserved insertion order instead of relying on serializer map ordering.
fn serialize_record_document(record: &CheckpointRecord) -> Result<String, ProjectionCacheError> {
    let mut out = String::from("{\n  \"version\": ");
    out.push_str(&PROJECTION_CACHE_DOMAIN_SPEC.version.to_string());
    out.push_str(",\n  \"record\": ");
    write_checkpoint_record_json(record, &mut out, 2)?;
    out.push_str("\n}\n");
    Ok(out)
}

fn serialize_record_value_document(record: Value) -> Result<String, ProjectionCacheError> {
    let mut out = String::from("{\n  \"version\": ");
    out.push_str(&PROJECTION_CACHE_DOMAIN_SPEC.version.to_string());
    out.push_str(",\n  \"record\": ");
    write_json_value(&record, &mut out, 2)?;
    out.push_str("\n}\n");
    Ok(out)
}

fn write_checkpoint_record_json(
    record: &CheckpointRecord,
    out: &mut String,
    indent: usize,
) -> Result<(), ProjectionCacheError> {
    out.push_str("{\n");
    write_indent(out, indent + 2);
    out.push_str("\"identity\": ");
    write_identity_json(&record.identity, out, indent + 2)?;
    out.push_str(",\n");
    write_indent(out, indent + 2);
    out.push_str("\"rows\": ");
    write_rows_json(&record.rows, out, indent + 2)?;
    out.push('\n');
    write_indent(out, indent);
    out.push('}');
    Ok(())
}

fn write_identity_json(
    identity: &super::spec::CheckpointIdentity,
    out: &mut String,
    indent: usize,
) -> Result<(), ProjectionCacheError> {
    let mut properties = Vec::new();
    if let Some(version) = identity.format_version {
        properties.push(("formatVersion", Value::from(version)));
    }
    properties.push(("createdAt", Value::from(identity.created_at)));
    if let Some(cwd) = &identity.cwd {
        properties.push(("cwd", Value::from(cwd.clone())));
    }
    if let Some(is_seeded) = identity.is_seeded {
        properties.push(("isSeeded", Value::from(is_seeded)));
    }
    if let Some(inherited) = identity.inherited_event_count {
        properties.push(("inheritedEventCount", Value::from(inherited.get())));
    }
    write_json_properties(&properties, out, indent)
}

fn write_rows_json(
    rows: &super::spec::ProjectionCheckpoint,
    out: &mut String,
    indent: usize,
) -> Result<(), ProjectionCacheError> {
    if rows.is_empty() {
        out.push_str("{}");
        return Ok(());
    }
    out.push_str("{\n");
    for (index, (key, row)) in rows.iter().enumerate() {
        if index != 0 {
            out.push_str(",\n");
        }
        write_indent(out, indent + 2);
        write_json_string(key, out)?;
        out.push_str(": ");
        write_checkpoint_row_json(row, out, indent + 2)?;
    }
    out.push('\n');
    write_indent(out, indent);
    out.push('}');
    Ok(())
}

fn write_checkpoint_row_json(
    row: &super::spec::CheckpointRow,
    out: &mut String,
    indent: usize,
) -> Result<(), ProjectionCacheError> {
    out.push_str("{\n");
    write_indent(out, indent + 2);
    out.push_str("\"ver\": ");
    out.push_str(&row.ver.to_string());
    out.push_str(",\n");
    write_indent(out, indent + 2);
    out.push_str("\"seq\": ");
    out.push_str(&row.seq.get().to_string());
    out.push_str(",\n");
    write_indent(out, indent + 2);
    out.push_str("\"val\": ");
    write_json_value(&row.val, out, indent + 2)?;
    out.push('\n');
    write_indent(out, indent);
    out.push('}');
    Ok(())
}

fn write_json_properties(
    properties: &[(&str, Value)],
    out: &mut String,
    indent: usize,
) -> Result<(), ProjectionCacheError> {
    if properties.is_empty() {
        out.push_str("{}");
        return Ok(());
    }
    out.push_str("{\n");
    for (index, (key, value)) in properties.iter().enumerate() {
        if index != 0 {
            out.push_str(",\n");
        }
        write_indent(out, indent + 2);
        write_json_string(key, out)?;
        out.push_str(": ");
        write_json_value(value, out, indent + 2)?;
    }
    out.push('\n');
    write_indent(out, indent);
    out.push('}');
    Ok(())
}

fn write_json_value(
    value: &Value,
    out: &mut String,
    indent: usize,
) -> Result<(), ProjectionCacheError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Number(_) | Value::String(_) => {
            let text = serde_json::to_string(value)
                .map_err(|error| ProjectionCacheError::Serialization(error.to_string()))?;
            out.push_str(&text);
        }
        Value::Array(values) => {
            if values.is_empty() {
                out.push_str("[]");
            } else {
                out.push_str("[\n");
                for (index, item) in values.iter().enumerate() {
                    if index != 0 {
                        out.push_str(",\n");
                    }
                    write_indent(out, indent + 2);
                    write_json_value(item, out, indent + 2)?;
                }
                out.push('\n');
                write_indent(out, indent);
                out.push(']');
            }
        }
        Value::Object(object) => {
            if object.is_empty() {
                out.push_str("{}");
            } else {
                out.push_str("{\n");
                for (index, (key, item)) in object.iter().enumerate() {
                    if index != 0 {
                        out.push_str(",\n");
                    }
                    write_indent(out, indent + 2);
                    write_json_string(key, out)?;
                    out.push_str(": ");
                    write_json_value(item, out, indent + 2)?;
                }
                out.push('\n');
                write_indent(out, indent);
                out.push('}');
            }
        }
    }
    Ok(())
}

fn write_json_string(value: &str, out: &mut String) -> Result<(), ProjectionCacheError> {
    let text = serde_json::to_string(value)
        .map_err(|error| ProjectionCacheError::Serialization(error.to_string()))?;
    out.push_str(&text);
    Ok(())
}

fn write_indent(out: &mut String, spaces: usize) {
    out.extend(std::iter::repeat_n(' ', spaces));
}

/// Atomically replace one document and fsync both file content and the parent
/// directory entry on platforms that support directory fsync.
fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    create_private_dir_all(parent)?;
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let tmp = parent.join(format!(
        ".{}-{}.tmp",
        Uuid::new_v4(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
    ));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        fsync_directory(parent)?;
        Ok(())
    })();
    if result.is_err() {
        let _remove_residue = fs::remove_file(&tmp);
    }
    result
}

fn create_private_dir_all(path: &Path) -> std::io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        if parent != path {
            create_private_dir_all(parent)?;
        }
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(not(windows))]
fn fsync_directory(path: &Path) -> std::io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(windows)]
fn fsync_directory(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

fn backup_record(path: &Path, key: &str) -> Result<PathBuf, ProjectionCacheError> {
    let stamp = chrono::Local::now().format("%Y%m%d%H%M");
    let moved = path.with_file_name(format!("{key}.json.bak.{stamp}"));
    fs::rename(path, &moved).map_err(|error| io_error("backup", path, error))?;
    Ok(moved)
}

fn is_safe_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn assert_safe_key(key: &str) -> Result<(), ProjectionCacheError> {
    if is_safe_key(key) {
        Ok(())
    } else {
        Err(ProjectionCacheError::UnsafeKey(key.to_owned()))
    }
}

fn io_error(operation: &'static str, path: &Path, error: std::io::Error) -> ProjectionCacheError {
    ProjectionCacheError::Io {
        operation,
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

fn tracing_error(message: &str) {
    dsh_prelude::tracing::error!("{message}");
}
