//! File-backed Cordis configuration include service.
//!
//! YAML is parsed/emitted through the documented narrow compatibility dialect in
//! `dsh-cordis::js_bridge`: `!!js` nodes survive as `{ "__jsExpr": source }` and
//! no JavaScript evaluator is embedded here. The journal and patch algorithms
//! below follow the upstream tree mutation semantics closely, including the
//! distinction between an absent relocation (`undefined`) and a root relocation
//! (`null`), key deletion, ownership indexing, and file-wins conflict handling.

use dsh_cordis::js_bridge::{parse_entry_yaml, stringify_entry_yaml};
use dsh_prelude::serde_json::{self, Map, Value, json};
use dsh_vendor_loader::units::u101b::generate_anonymous_id;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

pub type Dict = BTreeMap<String, Value>;
/// A patch change value: `None` models JavaScript `undefined` and deletes a key.
pub type Changes = BTreeMap<String, Option<Value>>;

fn object(value: &Value) -> Dict {
    value
        .as_object()
        .map(|object| {
            object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .unwrap_or_default()
}

fn mutable_object(value: &mut Value) -> Option<&mut Map<String, Value>> {
    value.as_object_mut()
}

fn omit_id(options: &Value) -> Changes {
    object(options)
        .into_iter()
        .filter(|(key, _)| key != "id")
        .map(|(key, value)| (key, Some(value)))
        .collect()
}

fn json_deep_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    a == b
}

/// Per-key difference between two option objects. `id` never participates.
pub fn diff_options(legacy: &Value, options: &Value) -> Changes {
    let legacy = object(legacy);
    let options = object(options);
    let keys: BTreeSet<_> = legacy
        .keys()
        .chain(options.keys())
        .filter(|key| key.as_str() != "id")
        .cloned()
        .collect();
    let mut changes = Changes::new();
    for key in keys {
        let old = legacy.get(&key);
        let new = options.get(&key);
        if json_deep_equal(old, new) {
            continue;
        }
        changes.insert(key, new.cloned());
    }
    changes
}

/// Convenience equality predicate over the same domain as [`diff_options`].
pub fn options_equal_ignore_id(a: &Value, b: &Value) -> bool {
    diff_options(a, b).is_empty()
}

#[derive(Debug, Clone, PartialEq)]
pub enum JournalRecord {
    Remove,
    Upsert {
        created: bool,
        /// `None` is upstream `undefined` (no relocation); `Some(None)` is the root.
        parent: Option<Option<String>>,
        position: usize,
        changes: Changes,
    },
}

impl JournalRecord {
    pub fn remove() -> Self {
        Self::Remove
    }
    pub fn create(parent: Option<String>, position: usize, changes: Changes) -> Self {
        Self::Upsert {
            created: true,
            parent: Some(parent),
            position,
            changes,
        }
    }
    pub fn update(parent: Option<Option<String>>, position: usize, changes: Changes) -> Self {
        Self::Upsert {
            created: false,
            parent,
            position,
            changes,
        }
    }
}

/// Insertion-ordered-enough journal keyed by entry id. Rust uses a deterministic
/// key order; merge semantics do not depend on key ordering except for structural
/// reindexing, which is recomputed after every mutation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Journal(pub BTreeMap<String, JournalRecord>);

/// Fold a later record into an earlier one exactly as upstream `mergeRecords`.
pub fn merge_records(older: Option<JournalRecord>, newer: JournalRecord) -> Option<JournalRecord> {
    let older = older?;
    if matches!(newer, JournalRecord::Remove) {
        return if matches!(&older, JournalRecord::Upsert { created: true, .. }) {
            None
        } else {
            Some(JournalRecord::Remove)
        };
    }
    let JournalRecord::Upsert {
        created: _,
        parent: newer_parent,
        position: newer_position,
        changes: newer_changes,
    } = newer
    else {
        unreachable!()
    };
    if matches!(older, JournalRecord::Remove) {
        return Some(JournalRecord::Upsert {
            created: false,
            parent: newer_parent,
            position: newer_position,
            changes: newer_changes,
        });
    }
    let JournalRecord::Upsert {
        created: older_created,
        parent: older_parent,
        position: older_position,
        changes: mut older_changes,
    } = older
    else {
        unreachable!()
    };
    let relocated = newer_parent.is_some();
    for (key, value) in newer_changes {
        older_changes.insert(key, value);
    }
    Some(JournalRecord::Upsert {
        created: older_created,
        parent: if relocated {
            newer_parent
        } else {
            older_parent
        },
        position: if relocated {
            newer_position
        } else {
            older_position
        },
        changes: older_changes,
    })
}

impl Journal {
    pub fn merge(&mut self, id: impl Into<String>, record: JournalRecord) {
        let id = id.into();
        match merge_records(self.0.remove(&id), record) {
            Some(record) => {
                self.0.insert(id, record);
            }
            None => {
                self.0.remove(&id);
            }
        }
    }

    /// Record a tree mutation. `legacy` is the pre-change object; `options` absent
    /// means removal. Creation stores all non-id keys, updates store only deltas.
    pub fn record_change(
        &mut self,
        id: impl Into<String>,
        legacy: Option<&Value>,
        options: Option<&Value>,
        parent: Option<String>,
        position: usize,
        moved: bool,
    ) {
        let id = id.into();
        let Some(options) = options else {
            self.merge(id, JournalRecord::Remove);
            return;
        };
        if let Some(legacy) = legacy {
            self.merge(
                id,
                JournalRecord::Upsert {
                    created: false,
                    parent: if moved { Some(parent) } else { None },
                    position,
                    changes: diff_options(legacy, options),
                },
            );
        } else {
            self.merge(
                id,
                JournalRecord::Upsert {
                    created: true,
                    parent: Some(parent),
                    position,
                    changes: omit_id(options),
                },
            );
        }
    }
}

/// Flat index row for nested entry data. Group children live in `options.config`.
#[derive(Debug, Clone, PartialEq)]
pub struct FlatEntry {
    pub parent: Option<String>,
    pub position: usize,
    pub options: Value,
}

fn entry_id(value: &Value) -> Option<&str> {
    value.get("id").and_then(Value::as_str)
}
fn is_group(value: &Value) -> bool {
    value.get("group").and_then(Value::as_bool).unwrap_or(false)
}
fn config_array(value: &Value) -> Option<&Vec<Value>> {
    value.get("config").and_then(Value::as_array)
}

/// Index every entry (including nested group members) by id.
pub fn flatten(data: &[Value]) -> BTreeMap<String, FlatEntry> {
    fn walk(list: &[Value], parent: Option<String>, output: &mut BTreeMap<String, FlatEntry>) {
        for (position, options) in list.iter().enumerate() {
            if let Some(id) = entry_id(options) {
                output.insert(
                    id.to_owned(),
                    FlatEntry {
                        parent: parent.clone(),
                        position,
                        options: options.clone(),
                    },
                );
                if is_group(options)
                    && let Some(children) = config_array(options)
                {
                    walk(children, Some(id.to_owned()), output);
                }
            }
        }
    }
    let mut output = BTreeMap::new();
    walk(data, None, &mut output);
    output
}

pub fn apply_changes(options: &mut Value, changes: &Changes, filter: impl Fn(&str) -> bool) {
    let Some(object) = mutable_object(options) else {
        return;
    };
    for (key, value) in changes {
        if !filter(key) {
            continue;
        }
        match value {
            Some(value) => {
                object.insert(key.clone(), value.clone());
            }
            None => {
                object.remove(key);
            }
        }
    }
}

fn detach_in_list(list: &mut Vec<Value>, id: &str) -> Option<Value> {
    if let Some(index) = list.iter().position(|entry| entry_id(entry) == Some(id)) {
        return Some(list.remove(index));
    }
    for entry in list.iter_mut() {
        let child = entry
            .as_object_mut()
            .and_then(|object| object.get_mut("config"))
            .and_then(Value::as_array_mut);
        if let Some(children) = child
            && let Some(found) = detach_in_list(children, id)
        {
            return Some(found);
        }
    }
    None
}

/// Remove an entry from wherever it appears in nested group data.
pub fn detach(data: &mut Vec<Value>, id: &str) -> Option<Value> {
    detach_in_list(data, id)
}

fn detach_value(data: &mut Value, id: &str) -> Option<Value> {
    data.as_array_mut()
        .and_then(|list| detach_in_list(list, id))
}

fn find_entry_mut<'a>(list: &'a mut [Value], id: &str) -> Option<&'a mut Value> {
    for entry in list.iter_mut() {
        if entry_id(entry) == Some(id) {
            return Some(entry);
        }
        if let Some(children) = entry
            .as_object_mut()
            .and_then(|object| object.get_mut("config"))
            .and_then(Value::as_array_mut)
            && let Some(found) = find_entry_mut(children, id)
        {
            return Some(found);
        }
    }
    None
}

fn find_group_list_mut<'a>(list: &'a mut [Value], parent: &str) -> Option<&'a mut Vec<Value>> {
    let group = find_entry_mut(list, parent)?;
    if !is_group(group) {
        return None;
    }
    let object = group.as_object_mut()?;
    if !object.contains_key("config") {
        object.insert("config".into(), Value::Array(Vec::new()));
    }
    object.get_mut("config")?.as_array_mut()
}

/// Insert `options` below `parent` (`None` means root) at a clamped position.
pub fn place(data: &mut Value, options: Value, parent: Option<&str>, position: usize) -> bool {
    let list = if let Some(parent) = parent {
        let Some(root) = data.as_array_mut() else {
            return false;
        };
        match find_group_list_mut(root, parent) {
            Some(list) => list,
            None => return false,
        }
    } else {
        let Some(root) = data.as_array_mut() else {
            return false;
        };
        root
    };
    list.insert(position.min(list.len()), options);
    true
}

/// Overlay a journal onto `data` in place. `filter(id, None)` controls whole-entry
/// operations and `filter(id, Some(key))` controls key changes.
pub fn apply_journal(
    data: &mut Value,
    journal: &Journal,
    filter: impl Fn(&str, Option<&str>) -> bool,
    mut warn: impl FnMut(String),
) {
    for (id, record) in &journal.0 {
        if !filter(id, None) {
            continue;
        }
        match record {
            JournalRecord::Remove => {
                detach_value(data, id);
            }
            JournalRecord::Upsert {
                parent,
                position,
                changes,
                ..
            } => {
                let exists =
                    flatten(data.as_array().map(Vec::as_slice).unwrap_or(&[])).contains_key(id);
                if !exists {
                    let mut options = json!({"id": id});
                    apply_changes(&mut options, changes, |key| filter(id, Some(key)));
                    let target_parent = parent.clone().unwrap_or(None);
                    if !place(data, options, target_parent.as_deref(), *position) {
                        warn(format!(
                            "cannot place entry {id}: group {:?} not found",
                            target_parent
                        ));
                    }
                    continue;
                }
                if let Some(root) = data.as_array_mut()
                    && let Some(current) = find_entry_mut(root, id)
                {
                    apply_changes(current, changes, |key| filter(id, Some(key)));
                }
                if let Some(target_parent) = parent {
                    let current_parent = flatten(data.as_array().map(Vec::as_slice).unwrap_or(&[]))
                        .get(id)
                        .and_then(|flat| flat.parent.clone());
                    if current_parent != *target_parent {
                        let current = flatten(data.as_array().map(Vec::as_slice).unwrap_or(&[]))
                            .get(id)
                            .cloned();
                        if let Some(current) = current
                            && let Some(options) = detach_value(data, id)
                        {
                            if !place(data, options.clone(), target_parent.as_deref(), *position) {
                                warn(format!(
                                    "cannot move entry {id}: group {:?} not found",
                                    target_parent
                                ));
                                place(data, options, current.parent.as_deref(), current.position);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub id: String,
    pub reason: String,
}

/// Three-way reconciliation. The file wins every conflict; conflicting runtime
/// keys are dropped from the journal and reported.
pub fn reconcile_journal(
    journal: &mut Journal,
    base: &BTreeMap<String, FlatEntry>,
    theirs: &BTreeMap<String, FlatEntry>,
    file_owned: impl Fn(&str, Option<&str>) -> bool,
) -> Vec<Conflict> {
    let mut conflicts = Vec::new();
    let ids: Vec<_> = journal.0.keys().cloned().collect();
    for id in ids {
        if !file_owned(&id, None) {
            continue;
        }
        let Some(mut record) = journal.0.remove(&id) else {
            continue;
        };
        let b = base.get(&id);
        let t = theirs.get(&id);
        match &mut record {
            JournalRecord::Remove => {
                if t.is_none() {
                    continue;
                }
                if b.is_none() || b.is_some_and(|b| t.is_some_and(|t| t.options != b.options)) {
                    conflicts.push(Conflict {
                        id: id.clone(),
                        reason: if b.is_some() {
                            "modified in file, removed at runtime"
                        } else {
                            "added in file, removed at runtime"
                        }
                        .into(),
                    });
                    continue;
                }
                journal.0.insert(id, record);
            }
            JournalRecord::Upsert {
                created,
                parent,
                changes,
                ..
            } => {
                let Some(t) = t else {
                    if b.is_some() {
                        conflicts.push(Conflict {
                            id: id.clone(),
                            reason: "removed in file, modified at runtime".into(),
                        });
                        continue;
                    }
                    journal.0.insert(id, record);
                    continue;
                };
                if *created {
                    *created = false;
                }
                let keys: Vec<_> = changes.keys().cloned().collect();
                for key in keys {
                    if !file_owned(&id, Some(&key)) {
                        continue;
                    }
                    let bv = b.and_then(|b| b.options.get(&key));
                    let tv = t.options.get(&key);
                    if bv == tv || tv == changes.get(&key).and_then(Option::as_ref) {
                        continue;
                    }
                    conflicts.push(Conflict {
                        id: id.clone(),
                        reason: format!("key \"{key}\" modified both in file and at runtime"),
                    });
                    changes.remove(&key);
                }
                if parent.is_some()
                    && let (Some(b), Some(parent_value)) = (b, parent.clone())
                    && t.parent != b.parent
                    && t.parent != parent_value
                {
                    conflicts.push(Conflict {
                        id: id.clone(),
                        reason: "moved both in file and at runtime".into(),
                    });
                    *parent = None;
                }
                let moved = parent.as_ref().is_some_and(|parent| *parent != t.parent);
                if changes.is_empty() && !moved {
                    continue;
                }
                journal.0.insert(id, record);
            }
        }
    }
    conflicts
}

/// Give every entry (nested groups included) an id, in place.
pub fn ensure_ids(entries: &mut [Value]) {
    fn used_in(entries: &[Value], id: &str) -> bool {
        entries.iter().any(|entry| {
            entry_id(entry) == Some(id)
                || entry
                    .get("config")
                    .and_then(Value::as_array)
                    .is_some_and(|children| used_in(children, id))
        })
    }
    fn walk(entries: &mut [Value]) {
        let snapshot: Vec<Value> = entries.to_vec();
        for entry in entries.iter_mut() {
            if entry_id(entry).is_none() {
                let mut id = generate_anonymous_id();
                while used_in(&snapshot, &id) {
                    id = generate_anonymous_id();
                }
                if let Some(object) = entry.as_object_mut() {
                    object.insert("id".into(), json!(id));
                }
            }
            if is_group(entry)
                && let Some(children) = entry
                    .as_object_mut()
                    .and_then(|object| object.get_mut("config"))
                    .and_then(Value::as_array_mut)
            {
                walk(children);
            }
        }
    }
    walk(entries)
}

/// Ensure all entries in patch `insert` and group `config` lists have ids.
pub fn ensure_insert_ids(patches: &mut [Value]) {
    for patch in patches {
        for key in ["insert", "config"] {
            if let Some(entries) = patch
                .as_object_mut()
                .and_then(|object| object.get_mut(key))
                .and_then(Value::as_array_mut)
            {
                ensure_ids(entries);
            }
        }
    }
}

/// Owner of an entry or key in the patched tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryOwner {
    File,
    Patch { index: usize },
    Embedded { index: usize, key: EmbeddedKey },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EmbeddedKey {
    Insert,
    Config,
}

impl EmbeddedKey {
    fn as_str(self) -> &'static str {
        match self {
            Self::Insert => "insert",
            Self::Config => "config",
        }
    }
}

/// Where every entry and key of a patched tree comes from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PatchIndex {
    pub owners: BTreeMap<String, EntryOwner>,
    pub keys: BTreeMap<String, BTreeMap<String, usize>>,
}

impl PatchIndex {
    pub fn entry(&self, id: Option<&str>) -> EntryOwner {
        id.and_then(|id| self.owners.get(id))
            .cloned()
            .unwrap_or(EntryOwner::File)
    }
    pub fn key(&self, id: &str, key: &str) -> EntryOwner {
        if let Some(index) = self.keys.get(id).and_then(|keys| keys.get(key)) {
            EntryOwner::Patch { index: *index }
        } else {
            self.entry(Some(id))
        }
    }
    pub fn file_owned(&self, id: &str, key: Option<&str>) -> bool {
        matches!(
            key.map_or_else(|| self.entry(Some(id)), |key| self.key(id, key)),
            EntryOwner::File
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PatchResult {
    pub data: Value,
    pub index: PatchIndex,
    pub warnings: Vec<String>,
}

fn mount_index(
    list: &[Value],
    owner: EntryOwner,
    entries: &mut BTreeMap<String, Value>,
    owners: &mut BTreeMap<String, EntryOwner>,
    keys: &mut BTreeMap<String, BTreeMap<String, usize>>,
) {
    for options in list {
        if let Some(id) = entry_id(options) {
            entries.insert(id.to_owned(), options.clone());
            owners.insert(id.to_owned(), owner.clone());
            keys.remove(id);
        }
        if is_group(options)
            && let Some(children) = config_array(options)
        {
            mount_index(children, owner.clone(), entries, owners, keys);
        }
    }
}

fn unmount_index(
    list: &[Value],
    entries: &mut BTreeMap<String, Value>,
    owners: &mut BTreeMap<String, EntryOwner>,
    keys: &mut BTreeMap<String, BTreeMap<String, usize>>,
) {
    for options in list {
        if let Some(id) = entry_id(options) {
            entries.remove(id);
            owners.remove(id);
            keys.remove(id);
        }
        if is_group(options)
            && let Some(children) = config_array(options)
        {
            unmount_index(children, entries, owners, keys);
        }
    }
}

/// Overlay patches onto a fresh clone of `data` and build ownership in one pass.
pub fn apply_patches(data: &Value, patches: &[Value]) -> PatchResult {
    let mut data = data.clone();
    if !data.is_array() {
        data = Value::Array(Vec::new())
    }
    let mut entries = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut keys = BTreeMap::new();
    mount_index(
        data.as_array().unwrap(),
        EntryOwner::File,
        &mut entries,
        &mut owners,
        &mut keys,
    );
    let mut warnings = Vec::new();

    for (index, patch) in patches.iter().enumerate() {
        let Some(patch_object) = patch.as_object() else {
            continue;
        };
        let id = patch_object
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let insert = patch_object
            .get("insert")
            .and_then(Value::as_array)
            .cloned();
        let target = id.as_ref().and_then(|id| entries.get(id).cloned());
        if let Some(insert) = insert {
            if id.is_some() && target.is_none() {
                warnings.push(format!("patch insert: entry {:?} not found", id));
                continue;
            }
            if target.as_ref().is_some_and(|target| !is_group(target)) {
                warnings.push(format!("patch insert: entry {:?} is not a group", id));
                continue;
            }
            let clone = Value::Array(insert).clone();
            if let Some(target_id) = id.clone() {
                if let Some(root) = data.as_array_mut()
                    && let Some(target) = find_entry_mut(root, &target_id)
                {
                    let object = target.as_object_mut().expect("entry object");
                    if !object.contains_key("config") {
                        object.insert("config".into(), Value::Array(Vec::new()));
                    }
                    if let Some(list) = object.get_mut("config").and_then(Value::as_array_mut) {
                        list.extend(clone.as_array().unwrap().clone());
                    }
                }
            } else if let Some(root) = data.as_array_mut() {
                root.extend(clone.as_array().unwrap().clone());
            }
            mount_index(
                clone.as_array().unwrap(),
                EntryOwner::Embedded {
                    index,
                    key: EmbeddedKey::Insert,
                },
                &mut entries,
                &mut owners,
                &mut keys,
            );
            continue;
        }
        let Some(id) = id else {
            warnings.push("patch: id is required for non-insert patches".into());
            continue;
        };
        let Some(target_snapshot) = target else {
            warnings.push(format!("patch: entry {id} not found"));
            continue;
        };
        if let Some(name) = patch_object.get("name")
            && Some(name) != target_snapshot.get("name")
        {
            warnings.push(format!(
                "patch: name mismatch for {id} (expected {:?}, got {:?}), skipping",
                target_snapshot.get("name"),
                name
            ));
            continue;
        }
        let has_config = patch_object.contains_key("config");
        if has_config
            && is_group(&target_snapshot)
            && let Some(children) = config_array(&target_snapshot)
        {
            unmount_index(children, &mut entries, &mut owners, &mut keys);
        }
        let overridden = keys.entry(id.clone()).or_default();
        for (key, value) in patch_object
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "id" | "insert" | "name"))
        {
            if let Some(root) = data.as_array_mut()
                && let Some(target) = find_entry_mut(root, &id)
                && let Some(object) = target.as_object_mut()
            {
                object.insert(key.clone(), value.clone());
            }
            overridden.insert(key.clone(), index);
        }
        if has_config && is_group(&target_snapshot) {
            let config_entries = patch_object
                .get("config")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut owned_config = config_entries;
            ensure_ids(&mut owned_config);
            if let Some(root) = data.as_array_mut()
                && let Some(target) = find_entry_mut(root, &id)
                && let Some(object) = target.as_object_mut()
            {
                object.insert("config".into(), Value::Array(owned_config.clone()));
            }
            mount_index(
                &owned_config,
                EntryOwner::Embedded {
                    index,
                    key: EmbeddedKey::Config,
                },
                &mut entries,
                &mut owners,
                &mut keys,
            );
        }
    }
    PatchResult {
        data,
        index: PatchIndex { owners, keys },
        warnings,
    }
}

/// Route file- and patch-owned runtime journal changes back into their storage.
/// Returns whether any patch changed.
pub fn route_journal(
    journal: &Journal,
    data: &mut Value,
    patches: &mut [Value],
    mut warn: impl FnMut(String),
) -> bool {
    let mut patched = false;
    for (id, record) in &journal.0 {
        let index = apply_patches(data, patches).index;
        let owner = index.entry(Some(id));
        match record {
            JournalRecord::Remove => {
                if matches!(owner, EntryOwner::Embedded { .. }) {
                    for patch in patches.iter_mut() {
                        for key in ["insert", "config"] {
                            if let Some(list) = patch
                                .as_object_mut()
                                .and_then(|o| o.get_mut(key))
                                .and_then(Value::as_array_mut)
                            {
                                if detach_in_list(list, id).is_some() {
                                    patched = true;
                                    break;
                                }
                            }
                        }
                    }
                }
                detach_value(data, id);
            }
            JournalRecord::Upsert {
                parent,
                position,
                changes,
                ..
            } => {
                let mut options = flatten(data.as_array().map(Vec::as_slice).unwrap_or(&[]))
                    .get(id)
                    .map(|flat| flat.options.clone())
                    .unwrap_or_else(|| json!({"id": id}));
                apply_changes(&mut options, changes, |_| true);
                let existed =
                    flatten(data.as_array().map(Vec::as_slice).unwrap_or(&[])).contains_key(id);
                if let Some(target_parent) = parent {
                    if existed {
                        detach_value(data, id);
                    }
                    if !place(data, options.clone(), target_parent.as_deref(), *position) {
                        warn(format!(
                            "cannot place entry {id}: group {:?} not found",
                            target_parent
                        ));
                    }
                } else if existed {
                    if let Some(root) = data.as_array_mut()
                        && let Some(target) = find_entry_mut(root, id)
                    {
                        *target = options.clone();
                    }
                } else if !place(data, options.clone(), None, *position) {
                    warn(format!("cannot place entry {id}: group None not found"));
                }
                if matches!(owner, EntryOwner::Embedded { .. }) {
                    for patch in patches.iter_mut() {
                        for key in ["insert", "config"] {
                            if let Some(list) = patch
                                .as_object_mut()
                                .and_then(|o| o.get_mut(key))
                                .and_then(Value::as_array_mut)
                                && let Some(target) = find_entry_mut(list, id)
                            {
                                *target = options.clone();
                                patched = true;
                            }
                        }
                    }
                }
                for (key, value) in changes {
                    if let EntryOwner::Patch { index: patch_index } = index.key(id, key)
                        && let Some(patch) =
                            patches.get_mut(patch_index).and_then(Value::as_object_mut)
                    {
                        match value {
                            Some(value) => {
                                patch.insert(key.clone(), value.clone());
                            }
                            None => {
                                patch.remove(key);
                            }
                        }
                        patched = true;
                    }
                }
            }
        }
    }
    patched
}

type AnonymousMap = BTreeMap<String, (Option<String>, Value)>;

fn collect_explicit_ids(entries: &[Value], used: &mut BTreeSet<String>) {
    for options in entries {
        if let Some(id) = entry_id(options) {
            used.insert(id.to_owned());
        }
        if is_group(options)
            && let Some(children) = config_array(options)
        {
            collect_explicit_ids(children, used);
        }
    }
}

/// Assign stable in-memory ids to entries the file leaves anonymous. An exact
/// same options object under the same parent keeps its previous id; anything
/// else receives a fresh collision-free eight-digit hex id.
pub fn assign_anonymous_ids(data: &mut Value, patches: &[Value], anonymous: &mut AnonymousMap) {
    let mut used = BTreeSet::new();
    if let Some(entries) = data.as_array() {
        collect_explicit_ids(entries, &mut used);
    }
    for patch in patches {
        if let Some(entries) = patch.get("insert").and_then(Value::as_array) {
            collect_explicit_ids(entries, &mut used);
        }
    }
    let mut previous = std::mem::take(anonymous);
    fn assign(
        entries: &mut [Value],
        parent: Option<String>,
        used: &mut BTreeSet<String>,
        previous: &mut AnonymousMap,
        anonymous: &mut AnonymousMap,
    ) {
        for options in entries.iter_mut() {
            let mut assigned = None;
            if entry_id(options).is_none() {
                let without_id = options.clone();
                for (candidate, (candidate_parent, candidate_options)) in previous.clone().iter() {
                    if *candidate_parent == parent
                        && !used.contains(candidate)
                        && *candidate_options == without_id
                    {
                        assigned = Some(candidate.clone());
                        previous.remove(candidate);
                        break;
                    }
                }
                let id = assigned.unwrap_or_else(|| {
                    loop {
                        let candidate = generate_anonymous_id();
                        if !used.contains(&candidate) {
                            break candidate;
                        }
                    }
                });
                used.insert(id.clone());
                if let Some(object) = options.as_object_mut() {
                    object.insert("id".into(), json!(id.clone()));
                }
                anonymous.insert(id.clone(), (parent.clone(), without_id));
                assigned = Some(id);
            }
            let group_id = entry_id(options).map(str::to_owned).or(assigned);
            if is_group(options)
                && let Some(children) = options
                    .as_object_mut()
                    .and_then(|object| object.get_mut("config"))
                    .and_then(Value::as_array_mut)
            {
                assign(children, group_id, used, previous, anonymous);
            }
        }
    }
    if let Some(entries) = data.as_array_mut() {
        assign(entries, None, &mut used, &mut previous, anonymous);
    }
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
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum IncludeDocument {
    Json(Value),
    Yaml(Value),
}

fn parse_document(path: &Path, content: &str) -> Result<IncludeDocument, IncludeError> {
    let ext = path.extension().and_then(|ext| ext.to_str()).unwrap_or("");
    match ext {
        "json" => serde_json::from_str(content)
            .map(IncludeDocument::Json)
            .map_err(|error| IncludeError::Yaml(error.to_string())),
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
        "json" => serde_json::to_string_pretty(value)
            .map_err(|error| IncludeError::Yaml(error.to_string())),
        "yaml" | "yml" => Ok(stringify_entry_yaml(value)),
        _ => Err(IncludeError::UnsupportedExtension(ext.into())),
    }
}

struct IncludeInner {
    cache: Value,
    patches: Vec<Value>,
    raw_content: String,
    journal: Journal,
    patch_index: PatchIndex,
    anonymous: AnonymousMap,
    writing: bool,
}

/// File-backed include state. File content wins conflicts; writes are atomic
/// sibling renames with bounded transient retries.
pub struct Include {
    pub path: PathBuf,
    inner: Arc<Mutex<IncludeInner>>,
}

impl Include {
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, IncludeError> {
        let path = path.into();
        let content = std::fs::read_to_string(&path)?;
        let document = parse_document(&path, &content)?;
        let cache = match document {
            IncludeDocument::Json(value) | IncludeDocument::Yaml(value) => value,
        };
        let mut anonymous = AnonymousMap::new();
        let mut cache = cache;
        assign_anonymous_ids(&mut cache, &[], &mut anonymous);
        let result = apply_patches(&cache, &[]);
        Ok(Self {
            path,
            inner: Arc::new(Mutex::new(IncludeInner {
                cache,
                patches: Vec::new(),
                raw_content: content,
                journal: Journal::default(),
                patch_index: result.index,
                anonymous,
                writing: false,
            })),
        })
    }

    pub fn entries(&self) -> Value {
        let inner = self.inner.lock().expect("include poisoned");
        let patched = apply_patches(&inner.cache, &inner.patches);
        let mut data = patched.data;
        apply_journal(&mut data, &inner.journal, |_, _| true, |_| {});
        data
    }
    pub fn journal(&self) -> Journal {
        self.inner.lock().expect("include poisoned").journal.clone()
    }
    pub fn patch_index(&self) -> PatchIndex {
        self.inner
            .lock()
            .expect("include poisoned")
            .patch_index
            .clone()
    }

    pub fn refresh(&self) -> Result<Vec<Conflict>, IncludeError> {
        let content = std::fs::read_to_string(&self.path)?;
        let document = parse_document(&self.path, &content)?;
        let theirs_value = match document {
            IncludeDocument::Json(value) | IncludeDocument::Yaml(value) => value,
        };
        let mut inner = self.inner.lock().expect("include poisoned");
        let base = flatten(inner.cache.as_array().map(Vec::as_slice).unwrap_or(&[]));
        let theirs = flatten(theirs_value.as_array().map(Vec::as_slice).unwrap_or(&[]));
        let index = inner.patch_index.clone();
        let conflicts = reconcile_journal(&mut inner.journal, &base, &theirs, |id, key| {
            index.file_owned(id, key)
        });
        let mut theirs_value = theirs_value;
        let patches_for_ids = inner.patches.clone();
        assign_anonymous_ids(&mut theirs_value, &patches_for_ids, &mut inner.anonymous);
        inner.cache = theirs_value;
        inner.raw_content = content;
        let result = apply_patches(&inner.cache, &inner.patches);
        inner.patch_index = result.index;
        Ok(conflicts)
    }

    pub fn set_patches(&self, patches: Vec<Value>) -> Vec<String> {
        let mut patches = patches;
        ensure_insert_ids(&mut patches);
        let mut inner = self.inner.lock().expect("include poisoned");
        let result = apply_patches(&inner.cache, &patches);
        inner.patch_index = result.index;
        inner.patches = patches;
        result.warnings
    }

    pub fn record(&self, id: impl Into<String>, record: JournalRecord) {
        self.inner
            .lock()
            .expect("include poisoned")
            .journal
            .merge(id, record);
    }

    pub fn flush(&self) -> Result<(), IncludeError> {
        let (file_data, patches, journal, expected) = {
            let inner = self.inner.lock().expect("include poisoned");
            (
                inner.cache.clone(),
                inner.patches.clone(),
                inner.journal.clone(),
                inner.raw_content.clone(),
            )
        };
        let current = std::fs::read_to_string(&self.path).unwrap_or_default();
        if current != expected {
            return Err(IncludeError::StaleWrite);
        }
        let mut file_data = file_data;
        let mut patches = patches;
        route_journal(&journal, &mut file_data, &mut patches, |_| {});
        let text = serialize_document(&self.path, &file_data)?;
        static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);
        let temp = self.path.with_file_name(format!(
            ".{}.{}.{}.tmp",
            self.path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("cordis"),
            std::process::id(),
            WRITE_SEQ.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::write(&temp, text)?;
        let mut last = None;
        for attempt in 0..=10 {
            let current = std::fs::read_to_string(&self.path).unwrap_or_default();
            if current != expected {
                let _ = std::fs::remove_file(&temp);
                return Err(IncludeError::StaleWrite);
            }
            match std::fs::rename(&temp, &self.path) {
                Ok(()) => {
                    let mut inner = self.inner.lock().expect("include poisoned");
                    inner.raw_content = std::fs::read_to_string(&self.path).unwrap_or_default();
                    inner.cache = file_data.clone();
                    inner.journal = Journal::default();
                    inner.patches = patches;
                    inner.writing = false;
                    return Ok(());
                }
                Err(error) => {
                    let transient = matches!(error.raw_os_error(), Some(1 | 13 | 16));
                    last = Some(error);
                    if attempt >= 10 || !transient {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20 * (attempt as u64 + 1)));
                }
            }
        }
        let _ = std::fs::remove_file(&temp);
        Err(IncludeError::Io(last.expect("rename attempted")))
    }

    pub fn write(&self, update: impl FnOnce(&mut Value)) -> Result<(), IncludeError> {
        {
            let mut inner = self.inner.lock().expect("include poisoned");
            update(&mut inner.cache);
            inner.writing = true;
        }
        self.flush()
    }

    pub fn get_location(&self, id: &str) -> EntryLocation {
        let inner = self.inner.lock().expect("include poisoned");
        match inner.patch_index.entry(Some(id)) {
            EntryOwner::File => EntryLocation::File {
                path: self.path.clone(),
            },
            EntryOwner::Patch { index } => EntryLocation::Patch {
                patch: Some(index),
                key: None,
                path: self.path.clone(),
            },
            EntryOwner::Embedded { index, key } => EntryLocation::Patch {
                patch: Some(index),
                key: Some(key.as_str().into()),
                path: self.path.clone(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryLocation {
    File {
        path: PathBuf,
    },
    Patch {
        patch: Option<usize>,
        key: Option<String>,
        path: PathBuf,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_creation_then_removal_leaves_no_trace() {
        let merged = merge_records(
            Some(JournalRecord::create(None, 0, Changes::new())),
            JournalRecord::Remove,
        );
        assert!(merged.is_none());
    }

    #[test]
    fn remove_then_upsert_is_not_created() {
        let merged = merge_records(
            Some(JournalRecord::Remove),
            JournalRecord::create(None, 0, Changes::new()),
        )
        .unwrap();
        assert!(matches!(
            merged,
            JournalRecord::Upsert { created: false, .. }
        ));
    }

    #[test]
    fn diff_ignores_id_and_models_deletion() {
        assert!(diff_options(&json!({"id":"a","x":1}), &json!({"id":"b","x":1})).is_empty());
        let changes = diff_options(&json!({"x":1}), &json!({}));
        assert!(changes.contains_key("x"));
        assert_eq!(changes["x"], None);
    }

    #[test]
    fn nested_entries_flatten_and_place() {
        let mut data = json!([{"id":"g","name":"group","group":true,"config":[]}]);
        assert!(place(
            &mut data,
            json!({"id":"child","name":"x"}),
            Some("g"),
            0
        ));
        let flat = flatten(data.as_array().unwrap());
        assert_eq!(flat["child"].parent, Some("g".into()));
        assert!(detach_value(&mut data, "child").is_some());
        assert!(!flatten(data.as_array().unwrap()).contains_key("child"));
    }

    #[test]
    fn unsupported_extension_is_loud() {
        let error = parse_document(Path::new("cordis.txt"), "x").unwrap_err();
        assert_eq!(error.to_string(), "extension \"txt\" not supported");
    }
}

pub mod compose;

pub use compose::{ComposedEntries, compose, parse_patch, read_patch, validate_rows};
