//! Duplicate-install-safe JSON and immutable-value helpers.

mod partial_json;

pub use partial_json::{LengthReadOptions, PartialArguments};

use std::collections::HashMap;
use std::hash::Hash;

use dsh_prelude::serde_json::Value as JsonValue;

/// Mark an unreachable closed-union branch.
///
/// Rust normally proves unreachable branches statically. This helper is for
/// values crossing dynamic or deserialized boundaries and always panics with
/// the oracle's diagnostic shape.
pub fn assert_never(value: &JsonValue, context: Option<&str>) -> ! {
    let rendered =
        dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "<unprintable>".to_string());
    panic!(
        "unreachable variant{}: {}",
        context.map_or(String::new(), |name| format!(" in {name}")),
        rendered
    )
}

/// Test whether a serialized JSON value contains only finite, JSON-safe data.
///
/// `serde_json::Value` already excludes `undefined`, symbols, functions, and
/// non-string object keys. JSON numbers in this implementation are finite, so
/// this validates recursively for defense at plugin and wire boundaries.
pub fn is_json_value(value: &JsonValue) -> bool {
    match value {
        JsonValue::Null | JsonValue::Bool(_) | JsonValue::String(_) => true,
        JsonValue::Number(number) => number.as_f64().is_none_or(f64::is_finite),
        JsonValue::Array(items) => items.iter().all(is_json_value),
        JsonValue::Object(object) => object.values().all(is_json_value),
    }
}

/// Validate and detach lossless JSON. Rust values are already owned, so the
/// detached snapshot is a deep clone when valid.
pub fn snapshot_json_value(value: &JsonValue) -> Option<JsonValue> {
    is_json_value(value).then(|| value.clone())
}

/// Compare JSON-compatible values structurally.
pub fn deep_equal_json(a: &JsonValue, b: &JsonValue) -> bool {
    a == b
}

/// Immutable-view wrapper used where the JavaScript implementation deep-froze
/// object graphs. Rust ownership already prevents mutation through shared
/// references; this type makes that contract explicit at API boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeepFrozen<T>(T);

impl<T> DeepFrozen<T> {
    pub fn new(value: T) -> Self {
        Self(value)
    }

    pub fn value(&self) -> &T {
        &self.0
    }

    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> std::ops::Deref for DeepFrozen<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Key lookup with a strongly retained insertion-ordered set of associated
/// values. JavaScript weak keys cannot be represented generically in stable
/// Rust; owner-scoped keys should use the pointer-keyed facade below when weak
/// lifetime is semantically important. Each value must belong to only one key.
#[derive(Debug, Clone)]
pub struct WeakMapWithValues<Key, Value> {
    entries: HashMap<Key, Value>,
    values: Vec<Value>,
}

impl<Key, Value> Default for WeakMapWithValues<Key, Value> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            values: Vec::new(),
        }
    }
}

impl<Key: Eq + Hash, Value: PartialEq + Clone> WeakMapWithValues<Key, Value> {
    /// Read the value associated with a key.
    pub fn get(&self, key: &Key) -> Option<&Value> {
        self.entries.get(key)
    }

    /// Test whether a key has an association.
    pub fn has(&self, key: &Key) -> bool {
        self.entries.contains_key(key)
    }

    /// Live strongly retained values in insertion order.
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.values.iter()
    }

    /// Associate one key with one caller-unique value.
    pub fn set(&mut self, key: Key, value: Value) -> &mut Self {
        if let Some(previous) = self.entries.get(&key) {
            if previous == &value {
                return self;
            }
            if let Some(index) = self.values.iter().position(|item| item == previous) {
                self.values.remove(index);
            }
        }
        self.entries.insert(key, value.clone());
        if !self.values.contains(&value) {
            self.values.push(value);
        }
        self
    }

    /// Remove one association and its strongly retained value.
    pub fn delete(&mut self, key: &Key) -> bool {
        let Some(value) = self.entries.remove(key) else {
            return false;
        };
        if let Some(index) = self.values.iter().position(|item| item == &value) {
            self.values.remove(index);
        }
        true
    }

    /// Remove every association and strongly retained value.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.values.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn json_helpers_validate_snapshot_and_compare() {
        let value = json!({"a":[1,true,null]});
        assert!(is_json_value(&value));
        assert_eq!(snapshot_json_value(&value), Some(value.clone()));
        assert!(deep_equal_json(&value, &json!({"a":[1,true,null]})));
        assert!(!deep_equal_json(&value, &json!({"a":[1,false,null]})));
    }

    #[test]
    fn map_replaces_values_and_preserves_insertion_order() {
        let mut map = WeakMapWithValues::default();
        map.set("a", 1);
        map.set("b", 2);
        map.set("a", 3);
        assert_eq!(map.get(&"a"), Some(&3));
        assert_eq!(map.values().copied().collect::<Vec<_>>(), vec![2, 3]);
        assert!(map.delete(&"b"));
        assert_eq!(map.values().copied().collect::<Vec<_>>(), vec![3]);
    }
}
