//! File-backed Cordis configuration include service.
//!
//! This is a Rust port of the upstream journal/patch/include pipeline. YAML is
//! parsed and emitted through the documented narrow JS-compatibility dialect in
//! `dsh-cordis::js_bridge`, so `!!js` nodes survive as `{ "__jsExpr": source }`
//! without this crate embedding a JavaScript evaluator.

use dsh_cordis::js_bridge::{parse_entry_yaml, stringify_entry_yaml};
use dsh_prelude::serde_json::{self, Value, json};
use dsh_vendor_loader::units::u101b::{EntryOptions, generate_anonymous_id};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

fn deep_equal(a: &Value, b: &Value) -> bool { a == b }

fn normalize_options(value: &Value) -> BTreeMap<String, Value> {
    value.as_object().map(|object| object.iter().map(|(k,v)| (k.clone(), v.clone())).collect()).unwrap_or_default()
}

/// Compare option objects exactly as `diffOptions`: `id` is identity metadata
/// and every other key participates in deep equality.
pub fn diff_options(a: &Value, b: &Value) -> bool {
    let a = normalize_options(a);
    let b = normalize_options(b);
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).filter(|key| key.as_str() != "id").collect();
    keys.into_iter().all(|key| deep_equal(a.get(key).unwrap_or(&Value::Null), b.get(key).unwrap_or(&Value::Null)))
}

/// Runtime journal record. `position` is the index among siblings.
#[derive(Debug, Clone, PartialEq)]
pub struct JournalRecord {
    pub id: String,
    pub parent: Option<String>,
    pub position: Option<usize>,
    pub created: bool,
    pub changes: BTreeMap<String, Value>,
}

impl JournalRecord {
    pub fn create(id: impl Into<String>, parent: Option<String>, position: usize, options: BTreeMap<String, Value>) -> Self {
        Self { id: id.into(), parent, position: Some(position), created: true, changes: options }
    }
    pub fn remove(id: impl Into<String>) -> Self {
        Self { id: id.into(), parent: None, position: None, created: false, changes: BTreeMap::new() }
    }
}

/// Merge duplicate records in order. Creation followed by removal leaves no
/// trace; removal followed by recreation is an update of a pre-existing entry;
/// relocation always comes from the newest record and other changes shallow-merge.
pub fn merge_records(records: Vec<JournalRecord>) -> Vec<JournalRecord> {
    let mut order = Vec::<String>::new();
    let mut merged = BTreeMap::<String, JournalRecord>::new();
    let mut vanished = BTreeSet::<String>::new();
    for record in records {
        let id = record.id.clone();
        if vanished.contains(&id) { continue }
        if let Some(existing) = merged.get_mut(&id) {
            if !record.created && existing.created && record.changes.is_empty() && record.parent.is_none() {
                merged.remove(&id);
                order.retain(|item| item != &id);
                vanished.insert(id);
                continue;
            }
            if existing.created && record.created {
                existing.created = false;
            }
            if record.parent.is_some() { existing.parent = record.parent; }
            if record.position.is_some() { existing.position = record.position; }
            for (key, value) in record.changes { existing.changes.insert(key, value); }
        } else {
            order.push(id.clone());
            merged.insert(id, record);
        }
    }
    order.into_iter().filter_map(|id| merged.remove(&id)).collect()
}

/// Flattened entry tree node used by journal reconciliation.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatEntry {
    pub id: String,
    pub parent: Option<String>,
    pub position: usize,
    pub options: Value,
}

pub fn flatten_entries(entries: &[EntryOptions], parent: Option<String>) -> Vec<FlatEntry> {
    entries.iter().enumerate().map(|(position, entry)| FlatEntry {
        id: entry.id.clone().unwrap_or_else(generate_anonymous_id),
        parent: parent.clone(),
        position,
        options: entry.to_json(),
    }).collect()
}

/// Compute file-winning reconciliation: entries whose options differ are reset
/// to file state, entries absent in the file are removed, and file-only entries
/// are created at their file positions.
pub fn reconcile(file: &[FlatEntry], runtime: &[FlatEntry]) -> Vec<JournalRecord> {
    let mut output = Vec::new();
    let file_by_id: BTreeMap<_, _> = file.iter().map(|entry| (entry.id.clone(), entry)).collect();
    let runtime_by_id: BTreeMap<_, _> = runtime.iter().map(|entry| (entry.id.clone(), entry)).collect();
    for runtime_entry in runtime {
        if let Some(file_entry) = file_by_id.get(&runtime_entry.id) {
            if !diff_options(&file_entry.options, &runtime_entry.options) || file_entry.parent != runtime_entry.parent || file_entry.position != runtime_entry.position {
                output.push(JournalRecord {
                    id: runtime_entry.id.clone(),
                    parent: file_entry.parent.clone(),
                    position: Some(file_entry.position),
                    created: false,
                    changes: normalize_options(&file_entry.options),
                });
            }
        } else {
            output.push(JournalRecord::remove(runtime_entry.id.clone()));
        }
    }
    for file_entry in file {
        if !runtime_by_id.contains_key(&file_entry.id) {
            output.push(JournalRecord {
                id: file_entry.id.clone(),
                parent: file_entry.parent.clone(),
                position: Some(file_entry.position),
                created: true,
                changes: normalize_options(&file_entry.options),
            });
        }
    }
    merge_records(output)
}

/// Ownership of an entry id in a composite configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchOwner {
    File,
    Patch,
    Embedded,
}

/// Index of patch ownership, insertion anchors, and patch option overlays.
#[derive(Debug, Clone, Default)]
pub struct PatchIndex {
    pub owners: BTreeMap<String, PatchOwner>,
    pub patches: BTreeMap<String, Value>,
    pub embedded: BTreeMap<String, String>,
}

pub fn ensure_ids(entries: &mut [Value]) {
    for entry in entries {
        if let Some(object) = entry.as_object_mut() && !object.contains_key("id") {
            object.insert("id".into(), json!(generate_anonymous_id()));
        }
    }
}

/// Ensure insertion patches carry ids on every nested entry.
pub fn ensure_insert_ids(patch: &mut Value) {
    match patch {
        Value::Array(entries) => ensure_ids(entries),
        Value::Object(object) => {
            if let Some(Value::Array(entries)) = object.get_mut("entries") { ensure_ids(entries); }
        }
        _ => {}
    }
}

/// A patch application warning is intentionally loud data rather than silent loss.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchWarning(pub String);

pub fn apply_patches(file_entries: &[Value], patches: &[Value]) -> (Vec<Value>, PatchIndex, Vec<PatchWarning>) {
    let mut output = file_entries.to_vec();
    let mut index = PatchIndex::default();
    let mut warnings = Vec::new();
    for entry in output.iter_mut().flat_map(|entry| entry.as_object().into_iter()) {
        if let Some(id) = entry.get("id").and_then(Value::as_str) { index.owners.insert(id.into(), PatchOwner::File); }
    }
    for patch in patches {
        let Some(object) = patch.as_object() else { continue };
        let id = object.get("id").and_then(Value::as_str).map(str::to_owned);
        let entries = object.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
        if let Some(id) = id {
            index.patches.insert(id.clone(), patch.clone());
            if let Some(target) = output.iter_mut().find_map(|entry| entry.as_object_mut().filter(|entry| entry.get("id").and_then(Value::as_str) == Some(id.as_str()))) {
                if let Some(name) = object.get("name") && target.get("name") != Some(name) {
                    warnings.push(PatchWarning(format!("patch \"{id}\" name does not match target group")));
                }
                target.insert("entries".into(), Value::Array(entries.clone()));
                for child in entries.iter().filter_map(|entry| entry.get("id")).filter_map(Value::as_str) {
                    index.owners.insert(child.into(), PatchOwner::Patch);
                    index.embedded.insert(child.into(), id.clone());
                }
            } else {
                warnings.push(PatchWarning(format!("patch target \"{id}\" not found")));
            }
        } else {
            for mut entry in entries {
                ensure_insert_ids(&mut entry);
                if let Some(child) = entry.get("id").and_then(Value::as_str) { index.owners.insert(child.into(), PatchOwner::Patch); }
                output.push(entry);
            }
        }
    }
    (output, index, warnings)
}

/// Route one runtime journal record into the main file or a patch overlay.
pub fn route_journal(record: &JournalRecord, index: &PatchIndex) -> PatchOwner {
    index.owners.get(&record.id).copied().unwrap_or(PatchOwner::File)
}

#[derive(Debug)]
pub enum IncludeError {
    UnsupportedExtension(String),
    Yaml(String),
    Io(io::Error),
    StaleWrite,
}

impl fmt::Display for IncludeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedExtension(ext) => write!(f, "extension \"{ext}\" not supported"),
            Self::Yaml(message) => f.write_str(message),
            Self::Io(error) => error.fmt(f),
            Self::StaleWrite => f.write_str("configuration file changed since last refresh"),
        }
    }
}
impl std::error::Error for IncludeError {}
impl From<io::Error> for IncludeError {
    fn from(value: io::Error) -> Self { Self::Io(value) }
}

#[derive(Debug, Clone, PartialEq)]
pub enum IncludeDocument {
    Json(Value),
    Yaml(Value),
}

fn parse_document(path: &Path, content: &str) -> Result<IncludeDocument, IncludeError> {
    let ext = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    match ext {
        "json" => serde_json::from_str(content).map(IncludeDocument::Json).map_err(|error| IncludeError::Yaml(error.to_string())),
        "yaml" | "yml" => parse_entry_yaml(content)
            .map_err(|error| IncludeError::Yaml(error.to_string()))?
            .map(IncludeDocument::Yaml)
            .ok_or_else(|| IncludeError::Yaml("empty configuration document".into())),
        _ => Err(IncludeError::UnsupportedExtension(ext.into())),
    }
}

fn serialize_document(path: &Path, value: &Value) -> Result<String, IncludeError> {
    let ext = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    match ext {
        "json" => serde_json::to_string_pretty(value).map_err(|error| IncludeError::Yaml(error.to_string())),
        "yaml" | "yml" => Ok(stringify_entry_yaml(value)),
        _ => Err(IncludeError::UnsupportedExtension(ext.into())),
    }
}

/// File-backed include state. Reads are revalidated before writes and writes are
/// atomic sibling renames with Windows transient-error retries.
pub struct Include {
    pub path: PathBuf,
    inner: Arc<Mutex<IncludeInner>>,
}

struct IncludeInner {
    cache: Value,
    raw_content: String,
    journal: Vec<JournalRecord>,
    patch_index: PatchIndex,
    writing: bool,
}

impl Include {
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, IncludeError> {
        let path = path.into();
        let content = std::fs::read_to_string(&path)?;
        let document = parse_document(&path, &content)?;
        let cache = match document { IncludeDocument::Json(value) | IncludeDocument::Yaml(value) => value };
        Ok(Self {
            path,
            inner: Arc::new(Mutex::new(IncludeInner {
                cache,
                raw_content: content,
                journal: Vec::new(),
                patch_index: PatchIndex::default(),
                writing: false,
            })),
        })
    }

    pub fn entries(&self) -> Value { self.inner.lock().expect("include poisoned").cache.clone() }
    pub fn journal(&self) -> Vec<JournalRecord> { self.inner.lock().expect("include poisoned").journal.clone() }
    pub fn patch_index(&self) -> PatchIndex { self.inner.lock().expect("include poisoned").patch_index.clone() }

    /// Re-read the file. File content wins conflicts and queued runtime journal
    /// entries are retained for routing into the next write.
    pub fn refresh(&self) -> Result<(), IncludeError> {
        let content = std::fs::read_to_string(&self.path)?;
        let document = parse_document(&self.path, &content)?;
        let value = match document { IncludeDocument::Json(value) | IncludeDocument::Yaml(value) => value };
        let mut inner = self.inner.lock().expect("include poisoned");
        inner.cache = value;
        inner.raw_content = content;
        Ok(())
    }

    /// Apply patches to the cached document and refresh the ownership index.
    pub fn apply_patches(&self, patches: &[Value]) -> Vec<PatchWarning> {
        let mut inner = self.inner.lock().expect("include poisoned");
        let entries = inner.cache.as_array().cloned().unwrap_or_default();
        let (entries, index, warnings) = apply_patches(&entries, patches);
        inner.cache = Value::Array(entries);
        inner.patch_index = index;
        warnings
    }

    pub fn record(&self, record: JournalRecord) {
        let mut inner = self.inner.lock().expect("include poisoned");
        inner.journal.push(record);
        inner.journal = merge_records(inner.journal.clone());
    }

    /// Atomic write with transient rename retries. The implementation uses the
    /// same retry count/backoff as upstream; Rust rename errors do not expose
    /// stable EACCES/EPERM/EBUSY categories across platforms, so all rename
    /// errors are retried within that tiny bounded window.
    pub fn flush(&self) -> Result<(), IncludeError> {
        let (cache, expected) = {
            let inner = self.inner.lock().expect("include poisoned");
            (inner.cache.clone(), inner.raw_content.clone())
        };
        let current = std::fs::read_to_string(&self.path).unwrap_or_default();
        if current != expected { return Err(IncludeError::StaleWrite); }
        let text = serialize_document(&self.path, &cache)?;
        let temp = self.path.with_file_name(format!(".{}.tmp", self.path.file_name().and_then(|s| s.to_str()).unwrap_or("cordis")));
        std::fs::write(&temp, text)?;
        let mut last = None;
        for attempt in 0..10 {
            match std::fs::rename(&temp, &self.path) {
                Ok(()) => {
                    let mut inner = self.inner.lock().expect("include poisoned");
                    inner.raw_content = std::fs::read_to_string(&self.path).unwrap_or_default();
                    inner.journal.clear();
                    inner.writing = false;
                    return Ok(());
                }
                Err(error) => {
                    last = Some(error);
                    if attempt + 1 < 10 { std::thread::sleep(Duration::from_millis(20)); }
                }
            }
        }
        Err(IncludeError::Io(last.expect("rename attempted")))
    }

    /// Mutate cache, then attempt a flush. Conflicting file edits are reported
    /// loudly rather than overwritten.
    pub fn write(&self, update: impl FnOnce(&mut Value)) -> Result<(), IncludeError> {
        {
            let mut inner = self.inner.lock().expect("include poisoned");
            update(&mut inner.cache);
            inner.writing = true;
        }
        self.flush()
    }

    /// Map an entry id back to its storage location.
    pub fn get_location(&self, id: &str) -> EntryLocation {
        let inner = self.inner.lock().expect("include poisoned");
        match inner.patch_index.owners.get(id).copied().unwrap_or(PatchOwner::File) {
            PatchOwner::File => EntryLocation::File { path: self.path.clone() },
            PatchOwner::Patch => EntryLocation::Patch { patch: inner.patch_index.embedded.get(id).cloned(), path: self.path.clone() },
            PatchOwner::Embedded => EntryLocation::Embedded { path: self.path.clone() },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryLocation {
    File { path: PathBuf },
    Patch { patch: Option<String>, path: PathBuf },
    Embedded { path: PathBuf },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_creation_then_removal_leaves_no_trace() {
        let id = "x";
        let records = vec![
            JournalRecord::create(id, None, 0, BTreeMap::new()),
            JournalRecord::remove(id),
        ];
        assert!(merge_records(records).is_empty());
    }

    #[test]
    fn diff_ignores_id_only() {
        assert!(diff_options(&json!({"id":"a","x":1}), &json!({"id":"b","x":1})));
        assert!(!diff_options(&json!({"id":"a","x":1}), &json!({"id":"b","x":2})));
    }

    #[test]
    fn unsupported_extension_is_loud() {
        let error = parse_document(Path::new("cordis.txt"), "x").unwrap_err();
        assert_eq!(error.to_string(), "extension \"txt\" not supported");
    }
}
