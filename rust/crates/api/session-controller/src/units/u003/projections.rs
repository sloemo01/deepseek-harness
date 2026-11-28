//! Host-push projection value store.
//!
//! This is the Rust port of `client/sessions/projection-store.ts`: sequenced
//! rows merge by higher seq wins, cached checkpoint rows fill only keys with no
//! sequenced row, baselines discard cached rows and clear omitted capabilities
//! unless a newer frame superseded the cut.

use super::events::Listener;
use super::wire::{
    JsonValue, SessionProjectionBaseline, SessionProjectionValues, SessionSeqCursor,
};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Cached {
        value: JsonValue,
    },
    Sequenced {
        value: JsonValue,
        seq: SessionSeqCursor,
    },
}

impl Row {
    fn value(&self) -> &JsonValue {
        match self {
            Self::Cached { value } | Self::Sequenced { value, .. } => value,
        }
    }
}

#[derive(Default)]
struct ProjectionInner {
    rows: HashMap<String, Row>,
    key_listeners: HashMap<String, Vec<Listener>>,
    any_listeners: Vec<Listener>,
}

/// Per-session projection values with uniform framework semantics.
#[derive(Clone, Default)]
pub struct ProjectionValueStore {
    inner: Arc<RwLock<ProjectionInner>>,
}

impl ProjectionValueStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current whole value for a key, or `None` while the capability is absent.
    pub fn get(&self, key: &str) -> Option<JsonValue> {
        self.inner
            .read()
            .expect("projection lock poisoned")
            .rows
            .get(key)
            .map(|row| row.value().clone())
    }

    /// Current Host watermark for a key; cached rows intentionally have none.
    pub fn seq_of(&self, key: &str) -> Option<SessionSeqCursor> {
        match self
            .inner
            .read()
            .expect("projection lock poisoned")
            .rows
            .get(key)
        {
            Some(Row::Sequenced { seq, .. }) => Some(*seq),
            _ => None,
        }
    }

    /// Read every current projection value as one detached snapshot.
    pub fn values(&self) -> SessionProjectionValues {
        self.inner
            .read()
            .expect("projection lock poisoned")
            .rows
            .iter()
            .map(|(key, row)| (key.clone(), row.value().clone()))
            .collect()
    }

    /// Subscribe to changes of one projection key.
    pub fn subscribe_key(
        &self,
        key: impl Into<String>,
        listener: Listener,
    ) -> Box<dyn Fn() + Send + Sync + 'static> {
        let key = key.into();
        self.inner
            .write()
            .expect("projection lock poisoned")
            .key_listeners
            .entry(key.clone())
            .or_default()
            .push(listener.clone());
        let inner = Arc::clone(&self.inner);
        Box::new(move || {
            if let Some(listeners) = inner
                .write()
                .expect("projection lock poisoned")
                .key_listeners
                .get_mut(&key)
            {
                listeners.retain(|candidate| !Arc::ptr_eq(candidate, &listener));
            }
        })
    }

    /// Subscribe to any-key changes — the manager's list rebuild channel.
    pub fn subscribe_any(&self, listener: Listener) -> Box<dyn Fn() + Send + Sync + 'static> {
        self.inner
            .write()
            .expect("projection lock poisoned")
            .any_listeners
            .push(listener.clone());
        let inner = Arc::clone(&self.inner);
        Box::new(move || {
            inner
                .write()
                .expect("projection lock poisoned")
                .any_listeners
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        })
    }

    /// Apply one finished value from the Session control stream.
    pub fn apply(&self, key: impl Into<String>, value: JsonValue, seq: SessionSeqCursor) {
        let key = key.into();
        let should_write = {
            let inner = self.inner.read().expect("projection lock poisoned");
            match inner.rows.get(&key) {
                Some(Row::Sequenced { seq: existing, .. }) if seq <= *existing => false,
                _ => true,
            }
        };
        if !should_write {
            return;
        }
        self.inner
            .write()
            .expect("projection lock poisoned")
            .rows
            .insert(key.clone(), Row::Sequenced { value, seq });
        self.changed(&key);
    }

    /// Fill keys from a persisted-checkpoint block labelled `cached`.
    pub fn apply_cached(&self, values: &SessionProjectionValues) {
        let mut changed_keys = Vec::new();
        {
            let mut inner = self.inner.write().expect("projection lock poisoned");
            for (key, value) in values {
                if matches!(inner.rows.get(key), Some(Row::Sequenced { .. })) {
                    continue;
                }
                inner.rows.insert(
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

    /// Seed from a history tail page's projections block.
    pub fn seed(&self, baseline: &SessionProjectionBaseline) {
        let mut changed_keys = Vec::new();
        {
            let mut inner = self.inner.write().expect("projection lock poisoned");
            let cached_keys: Vec<String> = inner
                .rows
                .iter()
                .filter_map(|(key, row)| matches!(row, Row::Cached { .. }).then(|| key.clone()))
                .collect();
            for key in cached_keys {
                inner.rows.remove(&key);
                changed_keys.push(key);
            }
        }
        for key in changed_keys {
            self.changed(&key);
        }

        for (key, value) in &baseline.values {
            self.apply(key.clone(), value.clone(), baseline.as_of_seq);
        }

        let mut removed = Vec::new();
        {
            let mut inner = self.inner.write().expect("projection lock poisoned");
            let keys: Vec<String> = inner.rows.keys().cloned().collect();
            for key in keys {
                if baseline.values.contains_key(&key) {
                    continue;
                }
                let keep_newer = match inner.rows.get(&key) {
                    Some(Row::Sequenced { seq, .. }) => *seq > baseline.as_of_seq,
                    _ => false,
                };
                if !keep_newer {
                    inner.rows.remove(&key);
                    removed.push(key);
                }
            }
        }
        for key in removed {
            self.changed(&key);
        }
    }

    /// Discard one Host generation's values and watermarks while preserving subscribers.
    pub fn clear(&self) {
        let keys = {
            let mut inner = self.inner.write().expect("projection lock poisoned");
            let keys: Vec<String> = inner.rows.keys().cloned().collect();
            inner.rows.clear();
            keys
        };
        for key in keys {
            self.changed(&key);
        }
    }

    fn changed(&self, key: &str) {
        let (key_listeners, any_listeners) = {
            let inner = self.inner.read().expect("projection lock poisoned");
            (
                inner.key_listeners.get(key).cloned().unwrap_or_default(),
                inner.any_listeners.clone(),
            )
        };
        for listener in key_listeners.into_iter().chain(any_listeners) {
            listener();
        }
    }
}
