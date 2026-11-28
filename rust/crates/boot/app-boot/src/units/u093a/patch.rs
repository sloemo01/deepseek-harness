//! Cordis entry patch composition and config-dump rendering.

use dsh_cordis::js_bridge::{parse_entry_yaml, stringify_entry_yaml};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// One patch object in Include's YAML dialect. Unknown keys are retained so
/// the same object can round-trip through the Loader-facing representation.
pub type PatchOptions = Map<String, Value>;

/// Resolve the config to boot. Replay swaps only a `cordis.yml`/`cordis.yaml`
/// basename for `cordis.snapshot.yml` in the same directory.
pub fn resolve_config_path(config_path: &str, snapshot_mode: Option<&str>, cwd: &Path) -> PathBuf {
    let path = Path::new(config_path);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    if snapshot_mode != Some("replay") {
        return absolute;
    }
    let Some(name) = absolute.file_name().and_then(|n| n.to_str()) else {
        return absolute;
    };
    let replay = if name.ends_with("cordis.yml") || name.ends_with("cordis.yaml") {
        name.replace("cordis.yml", "cordis.snapshot.yml")
            .replace("cordis.yaml", "cordis.snapshot.yml")
    } else {
        name.to_owned()
    };
    absolute.with_file_name(replay)
}

fn object(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

fn object_mut(value: &mut Value) -> Option<&mut Map<String, Value>> {
    value.as_object_mut()
}

fn entry_id(value: &Value) -> Option<&str> {
    object(value)?.get("id")?.as_str()
}

fn is_group_entry(value: &Value) -> bool {
    object(value)
        .and_then(|entry| entry.get("group"))
        .is_some_and(|group| group.as_bool().unwrap_or(false))
}

fn config_array_mut(value: &mut Value) -> Option<&mut Vec<Value>> {
    object_mut(value)?.get_mut("config")?.as_array_mut()
}

fn random_id(used: &mut dyn FnMut(&str) -> bool) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    loop {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as u64)
            .unwrap_or(0);
        let id = format!(
            "{:08x}",
            (nanos ^ COUNTER.fetch_add(0x9e37, Ordering::Relaxed)) & 0xffff_ffff
        );
        if !used(&id) {
            return id;
        }
    }
}

/// Give every entry (nested groups included) an id, mutating the list in place.
pub fn ensure_ids(entries: &mut [Value], used: &mut dyn FnMut(&str) -> bool) {
    for entry in entries {
        if let Some(map) = object_mut(entry) {
            let missing = map.get("id").and_then(Value::as_str).is_none();
            if missing {
                let id = random_id(&mut *used);
                map.insert("id".into(), Value::String(id));
            }
            let is_group = map.get("group").and_then(Value::as_bool).unwrap_or(false);
            if is_group {
                if let Some(config) = map.get_mut("config").and_then(Value::as_array_mut) {
                    ensure_ids(config, used);
                }
            }
        }
    }
}

/// Runtime changes are routed back to inserted rows by id, so every insert gets one.
pub fn ensure_insert_ids(patches: &mut [Value], mut used: impl FnMut(&str) -> bool) {
    for patch in patches {
        if let Some(insert) = object_mut(patch)
            .and_then(|patch| patch.get_mut("insert"))
            .and_then(Value::as_array_mut)
        {
            ensure_ids(insert, &mut used);
        }
    }
}

/// Who supplies an entry or one key in the patched tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchEntryOwner {
    File,
    Patch { index: usize },
    Embedded { index: usize, key: &'static str },
}

/// Ownership index built in the same pass as patch application.
#[derive(Debug, Clone, Default)]
pub struct PatchApplication {
    pub data: Vec<Value>,
    owners: HashMap<String, PatchEntryOwner>,
    keys: HashMap<String, HashMap<String, usize>>,
}

impl PatchApplication {
    pub fn entry_owner(&self, id: Option<&str>) -> PatchEntryOwner {
        match id.and_then(|id| self.owners.get(id)) {
            Some(owner) => owner.clone(),
            None => PatchEntryOwner::File,
        }
    }

    pub fn key_owner(&self, id: &str, key: &str) -> PatchEntryOwner {
        if let Some(index) = self.keys.get(id).and_then(|keys| keys.get(key)) {
            PatchEntryOwner::Patch { index: *index }
        } else {
            self.entry_owner(Some(id))
        }
    }

    pub fn file_owned(&self, id: &str, key: Option<&str>) -> bool {
        matches!(
            match key {
                Some(key) => self.key_owner(id, key),
                None => self.entry_owner(Some(id)),
            },
            PatchEntryOwner::File
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchDiagnostic {
    pub message: String,
}

fn format_warning(format: &str, args: &[Value]) -> String {
    let mut out = String::new();
    let mut rest = format;
    let mut index = 0;
    while let Some(position) = rest.find("%C") {
        out.push_str(&rest[..position]);
        if let Some(arg) = args.get(index) {
            out.push_str(&serde_json::to_string(arg).unwrap_or_else(|_| "null".into()));
        }
        index += 1;
        rest = &rest[position + 2..];
    }
    out.push_str(rest);
    out
}

fn mount_all(
    list: &[Value],
    owner: PatchEntryOwner,
    entries: &mut HashMap<String, usize>,
    owners: &mut HashMap<String, PatchEntryOwner>,
    keys: &mut HashMap<String, HashMap<String, usize>>,
    path: &mut Vec<usize>,
    roots: &[Value],
) {
    for (position, item) in list.iter().enumerate() {
        if let Some(id) = entry_id(item) {
            entries.insert(id.to_owned(), position);
            owners.insert(id.to_owned(), owner.clone());
            keys.remove(id);
        }
        if is_group_entry(item) {
            if let Some(children) = object(item)
                .and_then(|e| e.get("config"))
                .and_then(Value::as_array)
            {
                path.push(position);
                // Entries are keyed globally in the TypeScript include. Ownership, not
                // lookup position, is what later patching needs; scan recursively here.
                mount_all(children, owner.clone(), entries, owners, keys, path, roots);
                path.pop();
            }
        }
    }
    let _ = roots;
}

fn unmount_all(
    list: &[Value],
    entries: &mut HashMap<String, usize>,
    owners: &mut HashMap<String, PatchEntryOwner>,
    keys: &mut HashMap<String, HashMap<String, usize>>,
) {
    for item in list {
        if let Some(id) = entry_id(item) {
            entries.remove(id);
            owners.remove(id);
            keys.remove(id);
        }
        if is_group_entry(item) {
            if let Some(children) = object(item)
                .and_then(|e| e.get("config"))
                .and_then(Value::as_array)
            {
                unmount_all(children, entries, owners, keys);
            }
        }
    }
}

fn collect_ids(list: &[Value], ids: &mut HashSet<String>) {
    for item in list {
        if let Some(id) = entry_id(item) {
            ids.insert(id.to_owned());
        }
        if is_group_entry(item) {
            if let Some(children) = object(item)
                .and_then(|e| e.get("config"))
                .and_then(Value::as_array)
            {
                collect_ids(children, ids);
            }
        }
    }
}

fn find_entry_mut<'a>(list: &'a mut [Value], id: &str) -> Option<&'a mut Value> {
    for item in list {
        if entry_id(item) == Some(id) {
            return Some(item);
        }
        let nested = if is_group_entry(item) {
            config_array_mut(item).and_then(|children| find_entry_mut(children, id))
        } else {
            None
        };
        if nested.is_some() {
            return nested;
        }
    }
    None
}

/// Apply patches to a fresh clone of `data`, following `vendor/include/src/patch.ts`.
/// Warnings mirror the Include `%C` diagnostics after JSON substitution.
pub fn apply_entry_patches(data: &[Value], patches: &[Value]) -> (PatchApplication, Vec<String>) {
    let mut data = data.to_vec();
    let mut warnings = Vec::new();
    let mut entries = HashMap::new();
    let mut owners = HashMap::new();
    let mut keys: HashMap<String, HashMap<String, usize>> = HashMap::new();
    mount_all(
        &data,
        PatchEntryOwner::File,
        &mut entries,
        &mut owners,
        &mut keys,
        &mut Vec::new(),
        &data,
    );

    for (index, patch_value) in patches.iter().enumerate() {
        let Some(patch) = object(patch_value) else {
            continue;
        };
        let id = patch.get("id").and_then(Value::as_str);
        let insert = patch.get("insert").and_then(Value::as_array).cloned();
        let target_exists = id.is_some_and(|id| find_entry_mut(&mut data, id).is_some());

        if let Some(insert) = insert {
            if id.is_some() && !target_exists {
                warnings.push(format_warning(
                    "patch insert: entry %C not found",
                    &[json!(id)],
                ));
                continue;
            }
            let target_is_group = id
                .and_then(|id| find_entry_mut(&mut data, id))
                .is_some_and(|value| is_group_entry(value));
            if id.is_some() && !target_is_group {
                warnings.push(format_warning(
                    "patch insert: entry %C is not a group",
                    &[json!(id)],
                ));
                continue;
            }
            let clone = insert;
            if let Some(id) = id {
                if let Some(target) = find_entry_mut(&mut data, id) {
                    if let Some(map) = object_mut(target) {
                        if !map.get("config").is_some_and(Value::is_array) {
                            map.insert("config".into(), Value::Array(Vec::new()));
                        }
                        if let Some(config) = map.get_mut("config").and_then(Value::as_array_mut) {
                            config.extend(clone.iter().cloned());
                        }
                    }
                }
            } else {
                data.extend(clone.iter().cloned());
            }
            mount_all(
                &clone,
                PatchEntryOwner::Embedded {
                    index,
                    key: "insert",
                },
                &mut entries,
                &mut owners,
                &mut keys,
                &mut Vec::new(),
                &data,
            );
            continue;
        }

        let Some(id) = id else {
            warnings.push("patch: id is required for non-insert patches".into());
            continue;
        };
        if !target_exists {
            warnings.push(format_warning("patch: entry %C not found", &[json!(id)]));
            continue;
        }
        let target_name = find_entry_mut(&mut data, id)
            .and_then(|target| object(target)?.get("name")?.as_str().map(str::to_owned));
        if let Some(expected) = patch.get("name").and_then(Value::as_str) {
            if Some(expected.to_owned()) != target_name {
                warnings.push(format_warning(
                    "patch: name mismatch for %C (expected %C, got %C), skipping",
                    &[json!(id), json!(target_name), json!(expected)],
                ));
                continue;
            }
        }

        let overrides: Vec<(String, Value)> = patch
            .iter()
            .filter(|(key, _)| {
                key.as_str() != "id" && key.as_str() != "insert" && key.as_str() != "name"
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let replacing_config = overrides.iter().any(|(key, _)| key == "config");
        let replacing_group_config = replacing_config
            && find_entry_mut(&mut data, id).is_some_and(|target| {
                is_group_entry(target)
                    && object(target)
                        .and_then(|entry| entry.get("config"))
                        .is_some_and(Value::is_array)
            });
        if replacing_group_config {
            if let Some(target) = find_entry_mut(&mut data, id) {
                if let Some(children) = object(target)
                    .and_then(|entry| entry.get("config"))
                    .and_then(Value::as_array)
                    .cloned()
                {
                    unmount_all(&children, &mut entries, &mut owners, &mut keys);
                }
            }
        }

        let overridden = keys.entry(id.to_owned()).or_default();
        if let Some(target) = find_entry_mut(&mut data, id) {
            if let Some(target_map) = object_mut(target) {
                for (key, value) in &overrides {
                    target_map.insert(key.clone(), value.clone());
                    overridden.insert(key.clone(), index);
                }
            }
        }

        if replacing_group_config {
            let mut existing = HashSet::new();
            collect_ids(&data, &mut existing);
            if let Some(target) = find_entry_mut(&mut data, id) {
                let mut supplied = object(target)
                    .and_then(|entry| entry.get("config"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                ensure_ids(&mut supplied, &mut |candidate: &str| {
                    existing.contains(candidate)
                });
                if let Some(target_map) = object_mut(target) {
                    target_map.insert("config".into(), Value::Array(supplied.clone()));
                }
                mount_all(
                    &supplied,
                    PatchEntryOwner::Embedded {
                        index,
                        key: "config",
                    },
                    &mut entries,
                    &mut owners,
                    &mut keys,
                    &mut Vec::new(),
                    &data,
                );
            }
        }
    }

    (PatchApplication { data, owners, keys }, warnings)
}

/// Compose one ordered list of patch layers into effective rows.
pub fn compose_entries(patches: &[Vec<Value>]) -> Vec<Value> {
    let flattened: Vec<Value> = patches.iter().flatten().cloned().collect();
    apply_entry_patches(&[], &flattened).0.data
}

fn path_to_file_url(path: &Path) -> String {
    url::Url::from_file_path(path)
        .map(|url| url.to_string())
        .unwrap_or_else(|_| path.display().to_string())
}

/// Convert inserted filesystem paths to file URLs, anchoring relative paths beside the patch.
pub fn anchor_inserted_plugin_names(patches: &mut [Value], file: &Path) {
    let base = file
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fn visit(entry: &mut Value, base: &Path) {
        let mut child_config = false;
        if let Some(map) = object_mut(entry) {
            if let Some(name) = map.get("name").and_then(Value::as_str).map(str::to_owned) {
                let path = Path::new(&name);
                if path.is_absolute() || name.starts_with("./") || name.starts_with("../") {
                    let resolved = if path.is_absolute() {
                        path.to_path_buf()
                    } else {
                        base.join(path)
                    };
                    map.insert("name".into(), Value::String(path_to_file_url(&resolved)));
                }
            }
            child_config = map.get("group").and_then(Value::as_bool).unwrap_or(false)
                && map.get("config").is_some_and(Value::is_array);
        }
        if child_config {
            if let Some(children) = object_mut(entry)
                .and_then(|map| map.get_mut("config"))
                .and_then(Value::as_array_mut)
            {
                for child in children {
                    visit(child, base);
                }
            }
        }
    }
    for patch in patches {
        if let Some(insert) = object_mut(patch)
            .and_then(|patch| patch.get_mut("insert"))
            .and_then(Value::as_array_mut)
        {
            for entry in insert {
                visit(entry, &base);
            }
        }
    }
}

/// Parse one loader patch list, failing loud for a non-array or non-mapping row.
pub fn parse_patch_list(
    bin_name: &str,
    file: &Path,
    content: &str,
    label: &str,
) -> Result<Vec<Value>, String> {
    let parsed = parse_entry_yaml(content)
        .map_err(|error| {
            format!(
                "{bin_name}: failed to parse {label} {}: {error}",
                file.display()
            )
        })?
        .unwrap_or(Value::Null);
    let Value::Array(entries) = parsed else {
        return Err(format!(
            "{bin_name}: {label} {} must be a top-level YAML array of loader patch entries",
            file.display()
        ));
    };
    for (index, entry) in entries.iter().enumerate() {
        if !entry.is_object() {
            return Err(format!(
                "{bin_name}: {label} entry {} in {} must be a mapping (a loader patch entry)",
                index + 1,
                file.display()
            ));
        }
    }
    let mut entries = entries;
    anchor_inserted_plugin_names(&mut entries, file);
    Ok(entries)
}

pub fn load_optional_patches(bin_name: &str, file: &Path) -> Result<Option<Vec<Value>>, String> {
    match fs::read_to_string(file) {
        Ok(content) => parse_patch_list(bin_name, file, &content, "patches").map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "{bin_name}: failed to read patches {}: {error}",
            file.display()
        )),
    }
}

pub fn load_overlay_patches(bin_name: &str, file: &Path) -> Result<Vec<Value>, String> {
    let content = fs::read_to_string(file).map_err(|error| {
        format!(
            "{bin_name}: failed to read overlay {}: {error}",
            file.display()
        )
    })?;
    parse_patch_list(bin_name, file, &content, "overlay")
}

/// One overlay patch list with the source label printed in dump comments.
pub struct ConfigDumpLayer {
    pub label: String,
    pub patches: Vec<Value>,
}

/// Render the composed rows grouped under one source-and-patches comment per contiguous run.
pub fn grouped_dump(composed: &[Value], origins: &[(String, Vec<String>)]) -> String {
    let mut lines = Vec::new();
    let mut current_label: Option<String> = None;
    let mut group = Vec::new();
    fn flush(lines: &mut Vec<String>, current_label: &mut Option<String>, group: &mut Vec<Value>) {
        let Some(label) = current_label.clone() else {
            return;
        };
        if group.is_empty() {
            return;
        }
        lines.push(format!("# == {label}"));
        lines.push(
            stringify_entry_yaml(&Value::Array(group.clone()))
                .trim_end()
                .to_owned(),
        );
        group.clear();
    }
    for (index, row) in composed.iter().enumerate() {
        let Some((origin, patched_by)) = origins.get(index) else {
            continue;
        };
        let label = if patched_by.is_empty() {
            origin.clone()
        } else {
            format!("{origin}, patched by {}", patched_by.join(", "))
        };
        if current_label.as_deref() != Some(label.as_str()) {
            flush(&mut lines, &mut current_label, &mut group);
            current_label = Some(label);
        }
        group.push(row.clone());
    }
    flush(&mut lines, &mut current_label, &mut group);
    format!("{}\n", lines.join("\n"))
}

/// Compose and render a base config plus ordered overlay layers. Patch rows are
/// applied as one flattened list for each prefix snapshot, preserving the
/// include algorithm's later-layer visibility exactly.
pub fn render_config_dump(
    bin_name: &str,
    absolute_config_path: &Path,
    layers: &[ConfigDumpLayer],
    mut warn: impl FnMut(&str),
) -> Result<String, String> {
    let content = fs::read_to_string(absolute_config_path).map_err(|error| {
        format!(
            "{bin_name}: failed to read config {}: {error}",
            absolute_config_path.display()
        )
    })?;
    let parsed = parse_entry_yaml(&content)
        .map_err(|error| {
            format!(
                "{bin_name}: failed to parse config {}: {error}",
                absolute_config_path.display()
            )
        })?
        .unwrap_or(Value::Null);
    let Value::Array(base) = parsed else {
        return Err(format!(
            "{bin_name}: config {} must be a top-level YAML array of entries",
            absolute_config_path.display()
        ));
    };
    let patches: Vec<Value> = layers
        .iter()
        .flat_map(|layer| layer.patches.clone())
        .collect();
    let ends: Vec<usize> = layers
        .iter()
        .scan(0usize, |sum, layer| {
            *sum += layer.patches.len();
            Some(*sum)
        })
        .collect();
    let base_label = absolute_config_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("cordis.yml")
        .to_owned();
    let mut previous = base.clone();
    let mut origins: Vec<(String, Vec<String>)> = base
        .iter()
        .map(|_| (base_label.clone(), Vec::new()))
        .collect();
    let mut composed = base.clone();
    let mut previous_warnings = 0usize;
    for (index, layer) in layers.iter().enumerate() {
        let count = ends.get(index).copied().unwrap_or(0);
        let (application, warnings) = apply_entry_patches(&base, &patches[..count]);
        composed = application.data;
        for line in warnings.iter().skip(previous_warnings) {
            warn(&format!("{bin_name}: [{}] {line}", layer.label));
        }
        previous_warnings = warnings.len();
        let before: Vec<String> = previous
            .iter()
            .map(|row| serde_json::to_string(row).unwrap_or_default())
            .collect();
        for (row_index, row) in composed.iter().enumerate() {
            let serialized = serde_json::to_string(row).unwrap_or_default();
            if row_index >= before.len() {
                origins.push((layer.label.clone(), Vec::new()));
            } else if serialized != before[row_index] {
                if let Some((_, patched)) = origins.get_mut(row_index) {
                    patched.push(layer.label.clone());
                }
            }
        }
        previous = composed.clone();
    }
    Ok(grouped_dump(&composed, &origins))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replay_swaps_only_cordis_basename() {
        assert_eq!(
            resolve_config_path("cordis.yml", Some("replay"), Path::new("/tmp")),
            PathBuf::from("/tmp/cordis.snapshot.yml")
        );
        assert_eq!(
            resolve_config_path("other.yml", Some("replay"), Path::new("/tmp")),
            PathBuf::from("/tmp/other.yml")
        );
        assert_eq!(
            resolve_config_path("cordis.yml", Some("record"), Path::new("/tmp")),
            PathBuf::from("/tmp/cordis.yml")
        );
    }

    #[test]
    fn patches_override_insert_and_report_misses() {
        let base = vec![json!({"id":"a","name":"one","config":{"x":1}})];
        let patches = vec![
            json!({"id":"a","config":{"x":2}}),
            json!({"id":"missing","disabled":true}),
            json!({"insert":[{"id":"b","name":"./plugin"}]}),
        ];
        let (application, warnings) = apply_entry_patches(&base, &patches);
        assert_eq!(application.data[0]["config"]["x"], 2);
        assert_eq!(application.data[1]["id"], "b");
        assert_eq!(warnings, ["patch: entry \"missing\" not found"]);
        assert_eq!(
            application.key_owner("a", "config"),
            PatchEntryOwner::Patch { index: 0 }
        );
        assert_eq!(
            application.entry_owner(Some("b")),
            PatchEntryOwner::Embedded {
                index: 2,
                key: "insert"
            }
        );
    }

    #[test]
    fn parse_requires_top_level_array() {
        let err = parse_patch_list("dsh", Path::new("/x.yml"), "x: 1", "patches").unwrap_err();
        assert!(err.contains("top-level YAML array"));
    }
}
