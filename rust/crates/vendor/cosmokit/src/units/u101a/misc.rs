//! Shared object helpers ported from `vendor/cosmokit/src/misc.ts`.

use std::collections::BTreeMap;

/// Input shaped like JavaScript's `T | T[]` union.
#[derive(Clone, Debug, PartialEq)]
pub enum MaybeArray<T> {
    One(T),
    Many(Vec<T>),
}

impl<T> MaybeArray<T> {
    pub fn into_vec(self) -> Vec<T> {
        match self {
            Self::One(value) => vec![value],
            Self::Many(values) => values,
        }
    }
}

/// No-op callback equivalent.
pub fn noop() {}

/// Rust analogue of `isNullable` for optional values.
pub fn is_nullable<T>(value: &Option<T>) -> bool {
    value.is_none()
}

/// Rust analogue of `isNonNullable` for optional values.
pub fn is_non_nullable<T>(value: &Option<T>) -> bool {
    value.is_some()
}

/// Return true for JSON objects (arrays are not plain objects).
pub fn is_plain_object(data: &dsh_prelude::serde_json::Value) -> bool {
    data.is_object()
}

/// Filter map entries and return a new map.
pub fn filter_keys<K, T, F>(object: &BTreeMap<K, T>, mut filter: F) -> BTreeMap<K, T>
where
    K: Clone + Ord,
    T: Clone,
    F: FnMut(&K, &T) -> bool,
{
    object
        .iter()
        .filter(|(key, value)| filter(key, value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// Map object values while preserving the original key set.
pub fn map_values<K, T, U, F>(object: &BTreeMap<K, T>, mut transform: F) -> BTreeMap<K, U>
where
    K: Clone + Ord,
    F: FnMut(&T, &K) -> U,
{
    object
        .iter()
        .map(|(key, value)| (key.clone(), transform(value, key)))
        .collect()
}

/// Alias for [`map_values`], matching cosmokit.
pub fn value_map<K, T, U, F>(object: &BTreeMap<K, T>, transform: F) -> BTreeMap<K, U>
where
    K: Clone + Ord,
    F: FnMut(&T, &K) -> U,
{
    map_values(object, transform)
}

/// Pick selected keys from a shallow object copy. When `forced` is false the
/// keys are simply absent/present in Rust maps, matching defined JavaScript values.
pub fn pick<K, T>(source: &BTreeMap<K, T>, keys: Option<&[K]>) -> BTreeMap<K, T>
where
    K: Clone + Ord,
    T: Clone,
{
    match keys {
        None => source.clone(),
        Some(keys) => keys
            .iter()
            .filter_map(|key| source.get_key_value(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    }
}

/// Omit selected keys from a shallow object copy.
pub fn omit<K, T>(source: &BTreeMap<K, T>, keys: Option<&[K]>) -> BTreeMap<K, T>
where
    K: Clone + Ord,
    T: Clone,
{
    let mut result = source.clone();
    if let Some(keys) = keys {
        for key in keys {
            result.remove(key);
        }
    }
    result
}
