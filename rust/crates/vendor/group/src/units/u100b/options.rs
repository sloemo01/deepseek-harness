//! Entry options helpers ported from `vendor/loader/src/config/entry.ts`
//! (`Entry.merge`, `sortKeys`) and `vendor/loader/src/config/tree.ts`
//! (`EntryTree.ensureId`), plus the JavaScript object key ordering that
//! `EntryGroup.update` relies on through `Reflect.ownKeys`.

use dsh_prelude::serde_json::{Map, Value};

/// Merge partial options into `target`; a nullish value deletes its key.
///
/// Mirrors `Entry.merge`: keys absent from `patch` are untouched, explicit
/// `null` removes the key, every other value replaces.
pub fn merge_options(target: &mut Value, patch: &Value) {
    let (Some(target_map), Some(patch_map)) = (target.as_object_mut(), patch.as_object()) else {
        return;
    };
    for (key, value) in patch_map {
        if value.is_null() {
            target_map.remove(key);
        } else {
            target_map.insert(key.clone(), value.clone());
        }
    }
}

/// Reorder an entry options object in place, mirroring `sortKeys`:
/// `id` and `name` first, `config` last, remaining keys sorted.
///
/// Upstream sorts with `String.prototype.localeCompare` in the host locale;
/// for the ASCII keys loader options carry in practice this is code-unit
/// order, which is what Rust's `Ord` for `str` implements.
pub fn sort_keys(options: &mut Value) {
    let Some(map) = options.as_object_mut() else {
        return;
    };
    let mut rest: Vec<(String, Value)> = Vec::new();
    let mut id = None;
    let mut name = None;
    let mut config = None;
    for (key, value) in std::mem::take(map) {
        match key.as_str() {
            "id" => id = Some((key, value)),
            "name" => name = Some((key, value)),
            "config" => config = Some((key, value)),
            _ => rest.push((key, value)),
        }
    }
    rest.sort_by(|a, b| a.0.cmp(&b.0));
    let mut sorted = Map::new();
    for part in [id, name].into_iter().flatten() {
        sorted.insert(part.0, part.1);
    }
    for (key, value) in rest {
        sorted.insert(key, value);
    }
    if let Some(part) = config {
        sorted.insert(part.0, part.1);
    }
    *map = sorted;
}

/// Generate one random tree-local id, mirroring the shape of upstream's
/// `Math.random().toString(16).slice(2, 10)`: up to eight lowercase hex
/// digits. A UUID v4 supplies the randomness; its first eight hex digits
/// carry the same uniform distribution over 32 bits.
pub fn generate_id() -> String {
    dsh_prelude::uuid::Uuid::new_v4().simple().to_string()[..8].to_owned()
}

/// Assign a random tree-local id when `id` is absent, retrying while the
/// candidate collides with an existing store entry. Mirrors
/// `EntryTree.ensureId`; writes the generated id into `options`.
///
/// Returns the existing or generated id, or `None` when `options` is not an
/// object (rejected later by validation, matching upstream where non-objects
/// never reach `ensureId` through `create`).
pub fn ensure_id(options: &mut Value, taken: impl Fn(&str) -> bool) -> Option<String> {
    let map = options.as_object_mut()?;
    if let Some(id) = map.get("id").and_then(Value::as_str) {
        if !id.is_empty() {
            return Some(id.to_owned());
        }
    }
    loop {
        let id = generate_id();
        if !taken(&id) {
            map.insert("id".to_owned(), Value::String(id.clone()));
            return Some(id);
        }
    }
}

/// Whether `key` is a canonical JavaScript array index: a decimal digit
/// string without leading zeros naming a value below `2^32 - 1`. Such keys
/// iterate in numeric order before all other string keys in
/// `Reflect.ownKeys`, which determines `EntryGroup.update` processing order.
fn canonical_array_index(key: &str) -> Option<u32> {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let value: u64 = key.parse().ok()?;
    (value < u32::MAX as u64).then_some(value as u32)
}

/// One reconciliation key in `EntryGroup.update`. String keys mirror the
/// `options?.id` object keys; `Anonymous` mirrors the per-entry
/// `Symbol('anonymous')` keys that never match across updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconKey {
    Key(String),
    Anonymous(u64),
}

/// One keyed entry of a reconciliation map: the key, the index of the config
/// element it was built from, and whether the element is truthy in the
/// JavaScript sense (which decides the create/remove branch in
/// `EntryGroup.update`).
#[derive(Debug, Clone)]
pub struct ReconEntry {
    pub key: ReconKey,
    pub index: usize,
    pub truthy: bool,
}

/// Key one options list the way `EntryGroup.update` builds its lookup maps,
/// mirroring `Object.fromEntries` overwrite semantics:
///
/// - the key list preserves first-insertion order with duplicates collapsed;
/// - the element index recorded for a duplicate key is its last occurrence,
///   matching how a later spread / `fromEntries` pair overwrites the value.
///
/// `old` selects upstream's `oldMap` behavior: a nullish id keys the entry
/// under the literal string `"undefined"` (JavaScript stringifies the
/// `undefined` key), so entries without ids overwrite each other. `new`
/// selects `newMap` behavior: a nullish id keys the entry under a fresh
/// anonymous symbol, so every anonymous entry is distinct and never matches
/// an old key.
pub fn keyed_entries(config: &[Value], old: bool, token_seed: &mut u64) -> Vec<ReconEntry> {
    let mut order: Vec<ReconKey> = Vec::new();
    let mut by_key: Vec<(ReconKey, usize, bool)> = Vec::new();
    for (index, options) in config.iter().enumerate() {
        let id = options.get("id").and_then(Value::as_str);
        let key = match (id, old) {
            (Some(id), _) => ReconKey::Key(id.to_owned()),
            (None, true) => ReconKey::Key("undefined".to_owned()),
            (None, false) => {
                *token_seed += 1;
                ReconKey::Anonymous(*token_seed)
            }
        };
        let truthy = js_truthy(options);
        if let Some(slot) = by_key.iter_mut().find(|(k, _, _)| *k == key) {
            slot.1 = index;
            slot.2 = truthy;
        } else {
            order.push(key.clone());
            by_key.push((key, index, truthy));
        }
    }
    order
        .into_iter()
        .map(|key| {
            let (_, index, truthy) = by_key
                .iter()
                .find(|(k, _, _)| *k == key)
                .expect("key collected");
            ReconEntry {
                key,
                index: *index,
                truthy: *truthy,
            }
        })
        .collect()
}

/// JavaScript truthiness for the values an entry options list can carry.
fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Order the merged keys of two reconciliation maps the way
/// `Reflect.ownKeys({ ...oldMap, ...newMap })` iterates them: canonical
/// array-index keys numerically first, then string keys in first insertion
/// order, then anonymous (symbol) keys in insertion order. Duplicate keys
/// keep their first insertion position, matching spread overwrite semantics.
pub fn merged_key_order(old_keys: &[ReconKey], new_keys: &[ReconKey]) -> Vec<ReconKey> {
    let mut insertion: Vec<ReconKey> = Vec::new();
    for key in old_keys.iter().chain(new_keys.iter()) {
        if !insertion.contains(key) {
            insertion.push(key.clone());
        }
    }
    let mut indexed: Vec<(u32, ReconKey)> = Vec::new();
    let mut strings: Vec<ReconKey> = Vec::new();
    let mut symbols: Vec<ReconKey> = Vec::new();
    for key in insertion {
        match &key {
            ReconKey::Key(s) => {
                if let Some(index) = canonical_array_index(s) {
                    indexed.push((index, key));
                } else {
                    strings.push(key);
                }
            }
            ReconKey::Anonymous(_) => symbols.push(key),
        }
    }
    indexed.sort_by_key(|(index, _)| *index);
    indexed
        .into_iter()
        .map(|(_, key)| key)
        .chain(strings)
        .chain(symbols)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn merge_deletes_nullish_keys_and_replaces_others() {
        let mut target = json!({"id": "a", "name": "x", "config": {"a": 1}, "disabled": true});
        merge_options(&mut target, &json!({"config": {"b": 2}, "disabled": null}));
        assert_eq!(target, json!({"id": "a", "name": "x", "config": {"b": 2}}));
    }

    #[test]
    fn sort_keys_orders_id_name_first_config_last_rest_alphabetical() {
        let mut options = json!({"config": {}, "zebra": 1, "name": "n", "alpha": 2, "id": "i"});
        sort_keys(&mut options);
        let keys: Vec<&str> = options
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["id", "name", "alpha", "zebra", "config"]);
    }

    #[test]
    fn array_index_keys_iterate_numerically_first() {
        let order = merged_key_order(
            &[ReconKey::Key("b".into()), ReconKey::Key("10".into())],
            &[ReconKey::Key("2".into()), ReconKey::Key("a".into())],
        );
        assert_eq!(
            order,
            vec![
                ReconKey::Key("2".into()),
                ReconKey::Key("10".into()),
                ReconKey::Key("b".into()),
                ReconKey::Key("a".into()),
            ]
        );
    }

    #[test]
    fn symbols_iterate_after_all_string_keys() {
        let order = merged_key_order(
            &[ReconKey::Anonymous(1), ReconKey::Key("x".into())],
            &[ReconKey::Key("y".into()), ReconKey::Anonymous(2)],
        );
        assert_eq!(
            order,
            vec![
                ReconKey::Key("x".into()),
                ReconKey::Key("y".into()),
                ReconKey::Anonymous(1),
                ReconKey::Anonymous(2),
            ]
        );
    }
}
