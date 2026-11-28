//! Browser-storage seam used by client-side persistence records.
//!
//! The TypeScript oracle reads `localStorage` directly. GPUI/native integration injects an implementation backed
//! by the product's profile storage; tests and non-windowed use can use the in-memory implementation. All fallible
//! behavior remains nonfatal exactly as browser storage quota/privacy failures are in the oracle.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Minimal localStorage-compatible key/value surface.
pub trait KeyValueStorage: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn remove(&self, key: &str) -> Result<(), String>;
    fn keys(&self) -> Vec<String>;
}

/// In-memory storage with localStorage serialization semantics.
#[derive(Clone, Default)]
pub struct MemoryKeyValueStorage {
    values: Arc<Mutex<BTreeMap<String, String>>>,
}

impl MemoryKeyValueStorage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl KeyValueStorage for MemoryKeyValueStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.values
            .lock()
            .expect("memory key/value storage poisoned")
            .get(key)
            .cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.values
            .lock()
            .expect("memory key/value storage poisoned")
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), String> {
        self.values
            .lock()
            .expect("memory key/value storage poisoned")
            .remove(key);
        Ok(())
    }

    fn keys(&self) -> Vec<String> {
        self.values
            .lock()
            .expect("memory key/value storage poisoned")
            .keys()
            .cloned()
            .collect()
    }
}

/// Storage unavailable in the current embedding. Reads miss and writes are ignored without making startup fail.
pub struct UnavailableKeyValueStorage;

impl KeyValueStorage for UnavailableKeyValueStorage {
    fn get(&self, _key: &str) -> Option<String> {
        None
    }

    fn set(&self, _key: &str, _value: &str) -> Result<(), String> {
        Err("storage unavailable".into())
    }

    fn remove(&self, _key: &str) -> Result<(), String> {
        Err("storage unavailable".into())
    }

    fn keys(&self) -> Vec<String> {
        Vec::new()
    }
}
