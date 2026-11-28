//! Generic per-session projection value store.
//!
//! The host is the only computation site; the client holds finished whole
//! values per key in `sequenced` or `cached` rows. No client-side domain
//! folding exists here, matching the TypeScript Session Controller contract.

use dsh_prelude::serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Follow-opening projection baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionsBaseline {
    /// The consistent-cut seq.
    pub as_of_seq: i64,
    /// Whole current values by key; omitted keys mean capability absent.
    pub values: BTreeMap<String, Value>,
}

#[derive(Debug, Clone)]
enum Row {
    Cached { value: Value },
    Sequenced { value: Value, seq: i64 },
}

impl Row {
    fn value(&self) -> &Value {
        match self {
            Self::Cached { value } | Self::Sequenced { value, .. } => value,
        }
    }
}

type Listener = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default)]
struct ListenerTable {
    next: AtomicUsize,
    listeners: Mutex<HashMap<usize, Listener>>,
}

impl ListenerTable {
    fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> usize {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("projection listeners poisoned")
            .insert(id, Arc::new(listener));
        id
    }

    fn unsubscribe(&self, id: usize) {
        self.listeners
            .lock()
            .expect("projection listeners poisoned")
            .remove(&id);
    }

    fn notify(&self) {
        let listeners: Vec<_> = self
            .listeners
            .lock()
            .expect("projection listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }
}

/// Identity-stable key-addressed observable face.
pub struct ProjectionFace {
    key: String,
    rows: Arc<Mutex<HashMap<String, Row>>>,
    listeners: Arc<ListenerTable>,
}

impl ProjectionFace {
    /// Read the current whole value for this key.
    pub fn snapshot(&self) -> Option<Value> {
        self.rows
            .lock()
            .expect("projection rows poisoned")
            .get(&self.key)
            .map(|row| row.value().clone())
    }

    /// Subscribe to changes of this key. Notification is synchronous in Rust;
    /// batching is owned by the integrating client runtime.
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let id = self.listeners.subscribe(listener);
        let listeners = Arc::clone(&self.listeners);
        move || listeners.unsubscribe(id)
    }
}

/// One session's projection values with higher-seq-wins semantics.
pub struct ProjectionValueStore {
    rows: Arc<Mutex<HashMap<String, Row>>>,
    key_listeners: Arc<Mutex<HashMap<String, Arc<ListenerTable>>>>,
    any_listeners: Arc<ListenerTable>,
    values_cache: Mutex<Option<BTreeMap<String, Value>>>,
}

impl Default for ProjectionValueStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ProjectionValueStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self {
            rows: Arc::new(Mutex::new(HashMap::new())),
            key_listeners: Arc::new(Mutex::new(HashMap::new())),
            any_listeners: Arc::new(ListenerTable::default()),
            values_cache: Mutex::new(None),
        }
    }

    /// Key-addressed bare observable face. Absence is an empty snapshot, never
    /// a missing face, so consumers can subscribe before a key first appears.
    pub fn face_of(&self, key: &str) -> ProjectionFace {
        let mut tables = self.key_listeners.lock().expect("projection keys poisoned");
        let listeners = tables
            .entry(key.to_owned())
            .or_insert_with(|| Arc::new(ListenerTable::default()));
        ProjectionFace {
            key: key.to_owned(),
            rows: Arc::clone(&self.rows),
            listeners: Arc::clone(listeners),
        }
    }

    /// Current whole value for a key.
    pub fn get(&self, key: &str) -> Option<Value> {
        self.rows
            .lock()
            .expect("projection rows poisoned")
            .get(key)
            .map(|row| row.value().clone())
    }

    /// Accepted Host watermark for a key, absent for absent and cached rows.
    pub fn seq_of(&self, key: &str) -> Option<i64> {
        match self.rows.lock().expect("projection rows poisoned").get(key) {
            Some(Row::Sequenced { seq, .. }) => Some(*seq),
            _ => None,
        }
    }

    /// Read every current projection value as one stable snapshot.
    pub fn values(&self) -> BTreeMap<String, Value> {
        if let Some(values) = self
            .values_cache
            .lock()
            .expect("projection cache poisoned")
            .clone()
        {
            return values;
        }
        let values: BTreeMap<_, _> = self
            .rows
            .lock()
            .expect("projection rows poisoned")
            .iter()
            .map(|(key, row)| (key.clone(), row.value().clone()))
            .collect();
        *self.values_cache.lock().expect("projection cache poisoned") = Some(values.clone());
        values
    }

    /// Subscribe to any-key changes.
    pub fn subscribe_any(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let id = self.any_listeners.subscribe(listener);
        let listeners = Arc::clone(&self.any_listeners);
        move || listeners.unsubscribe(id)
    }

    /// Apply one finished sequenced value from the Session control stream.
    pub fn apply(&self, key: &str, value: Value, seq: i64) {
        let changed = {
            let mut rows = self.rows.lock().expect("projection rows poisoned");
            if matches!(rows.get(key), Some(Row::Sequenced { seq: current, .. }) if seq <= *current)
            {
                false
            } else {
                rows.insert(key.to_owned(), Row::Sequenced { value, seq });
                true
            }
        };
        if changed {
            self.changed(key);
        }
    }

    /// Fill keys from a Host block labeled `cached`; cached rows yield to every
    /// sequenced row.
    pub fn apply_cached(&self, values: &BTreeMap<String, Value>) {
        let mut changed_keys = Vec::new();
        {
            let mut rows = self.rows.lock().expect("projection rows poisoned");
            for (key, value) in values {
                if matches!(rows.get(key), Some(Row::Sequenced { .. })) {
                    continue;
                }
                rows.insert(
                    key.clone(),
                    Row::Cached {
                        value: value.clone(),
                    },
                );
                changed_keys.push(key.clone());
            }
        }
        for key in changed_keys {
            self.changed(&key);
        }
    }

    /// Seed from a history tail page's projection block.
    pub fn seed(&self, baseline: &ProjectionsBaseline) {
        let mut changed_keys = Vec::new();
        {
            let mut rows = self.rows.lock().expect("projection rows poisoned");
            let cached_keys: Vec<_> = rows
                .iter()
                .filter_map(|(key, row)| matches!(row, Row::Cached { .. }).then(|| key.clone()))
                .collect();
            for key in cached_keys {
                rows.remove(&key);
                changed_keys.push(key);
            }
            for (key, value) in &baseline.values {
                let stale = matches!(rows.get(key), Some(Row::Sequenced { seq, .. }) if baseline.as_of_seq <= *seq);
                if !stale {
                    rows.insert(
                        key.clone(),
                        Row::Sequenced {
                            value: value.clone(),
                            seq: baseline.as_of_seq,
                        },
                    );
                    changed_keys.push(key.clone());
                }
            }
            let keys: Vec<_> = rows.keys().cloned().collect();
            for key in keys {
                if baseline.values.contains_key(&key) {
                    continue;
                }
                let keep = matches!(rows.get(&key), Some(Row::Sequenced { seq, .. }) if *seq > baseline.as_of_seq);
                if !keep {
                    rows.remove(&key);
                    changed_keys.push(key);
                }
            }
        }
        changed_keys.sort();
        changed_keys.dedup();
        for key in changed_keys {
            self.changed(&key);
        }
    }

    /// Discard one Host generation's values while preserving subscribed faces.
    pub fn clear(&self) {
        let keys: Vec<_> = self
            .rows
            .lock()
            .expect("projection rows poisoned")
            .keys()
            .cloned()
            .collect();
        self.rows.lock().expect("projection rows poisoned").clear();
        for key in keys {
            self.changed(&key);
        }
    }

    fn changed(&self, key: &str) {
        *self.values_cache.lock().expect("projection cache poisoned") = None;
        if let Some(table) = self
            .key_listeners
            .lock()
            .expect("projection keys poisoned")
            .get(key)
        {
            table.notify();
        }
        self.any_listeners.notify();
    }
}
