//! Immutable config references shared by schema validators and plugin runtimes.

use dsh_prelude::serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

/// A stable reference; keep the reference, or capture its value for one operation only.
///
/// Values returned by [`Volatile::get`] are immutable snapshots. Rust's cloned
/// `Value` tree provides the same no-shared-mutation guarantee as upstream's
/// recursive `Object.freeze` snapshot.
#[derive(Debug)]
pub struct Volatile<T = Value> {
    current: Arc<RwLock<T>>,
}

impl<T> Clone for Volatile<T> {
    fn clone(&self) -> Self {
        Self {
            current: self.current.clone(),
        }
    }
}

impl<T: Clone> Volatile<T> {
    /// Create a detached reference containing an immutable copy of the supplied data.
    pub fn new(value: T) -> Self {
        Self {
            current: Arc::new(RwLock::new(value)),
        }
    }

    /// Return the current immutable snapshot.
    pub fn get(&self) -> T {
        self.current.read().expect("volatile poisoned").clone()
    }

    /// Replace the current snapshot. This is crate-visible because only the
    /// owning schema/runtime may commit a newly validated config candidate.
    pub(crate) fn write(&self, value: T) {
        *self.current.write().expect("volatile poisoned") = value;
    }
}

/// Create a volatile reference containing validated config data.
pub fn create_volatile<T: Clone>(value: T) -> Volatile<T> {
    Volatile::new(value)
}

/// Identify references in Rust. The runtime type itself is the brand, so this
/// is mainly useful when converting dynamic schema outputs.
pub fn is_volatile<T>(value: &VolatileNode<T>) -> bool {
    matches!(value, VolatileNode::Volatile(_))
}

/// Dynamic tree node used by schema validation when object fields may contain
/// either plain JSON or stable volatile references.
#[derive(Debug, Clone)]
pub enum VolatileNode<T = Value> {
    Json(Value),
    Volatile(Volatile<T>),
    Array(Vec<VolatileNode<T>>),
    Object(BTreeMap<String, VolatileNode<T>>),
}

impl VolatileNode<Value> {
    pub fn from_json(value: &Value) -> Self {
        match value {
            Value::Array(items) => Self::Array(items.iter().map(Self::from_json).collect()),
            Value::Object(map) => Self::Object(
                map.iter()
                    .map(|(key, value)| (key.clone(), Self::from_json(value)))
                    .collect(),
            ),
            _ => Self::Json(value.clone()),
        }
    }

    /// Produce a plain JSON snapshot, expanding volatile references at this instant.
    pub fn snapshot_json(&self) -> Value {
        match self {
            Self::Json(value) => value.clone(),
            Self::Volatile(reference) => reference.get(),
            Self::Array(items) => Value::Array(items.iter().map(Self::snapshot_json).collect()),
            Self::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, value)| (key.clone(), value.snapshot_json()))
                    .collect(),
            ),
        }
    }
}

/// One volatile reference and its object-key path, including an empty path for a root reference.
#[derive(Debug, Clone)]
pub struct VolatileEntry<T = Value> {
    pub path: Vec<String>,
    pub reference: Volatile<T>,
}

/// Collect config references without descending into their snapshots or opaque objects.
pub fn volatile_entries(value: &VolatileNode<Value>) -> Vec<VolatileEntry<Value>> {
    fn visit(
        value: &VolatileNode<Value>,
        path: Vec<String>,
        output: &mut Vec<VolatileEntry<Value>>,
    ) {
        match value {
            VolatileNode::Volatile(reference) => output.push(VolatileEntry {
                path,
                reference: reference.clone(),
            }),
            VolatileNode::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    let mut child_path = path.clone();
                    child_path.push(index.to_string());
                    visit(child, child_path, output);
                }
            }
            VolatileNode::Object(map) => {
                for (key, child) in map {
                    let mut child_path = path.clone();
                    child_path.push(key.clone());
                    visit(child, child_path, output);
                }
            }
            VolatileNode::Json(_) => {}
        }
    }
    let mut output = Vec::new();
    visit(value, Vec::new(), &mut output);
    output
}

/// Commit an already validated immutable snapshot from another reference.
pub fn update_volatile<T: Clone>(target: &Volatile<T>, source: &Volatile<T>) {
    target.write(source.get());
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn references_are_stable_and_update_explicitly() {
        let target = create_volatile(json!({"a": 1}));
        let source = create_volatile(json!({"a": 2}));
        let before = target.get();
        assert_eq!(before, json!({"a": 1}));
        update_volatile(&target, &source);
        assert_eq!(before, json!({"a": 1}));
        assert_eq!(target.get(), json!({"a": 2}));
    }

    #[test]
    fn entries_include_paths() {
        let reference = create_volatile(json!(1));
        let mut object = BTreeMap::new();
        object.insert("x".to_owned(), VolatileNode::Volatile(reference));
        let entries = volatile_entries(&VolatileNode::Object(object));
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, ["x"]);
    }
}
