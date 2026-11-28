//! Synced Config objects for direct client-plugin activation in specs.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use serde_json::Value;

use super::core::{Listener, Subscription};

/// JSON values of a plugin's top-level volatile fields.
pub type SyncedConfigValues = HashMap<String, Value>;

struct RefState {
    value: Mutex<Option<Value>>,
    listeners: Mutex<HashMap<usize, Listener>>,
    next_listener: Mutex<usize>,
}

/// One lazily materialized field reference.
pub struct SyncedConfigRef {
    state: Arc<RefState>,
}

impl Clone for SyncedConfigRef {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}

impl SyncedConfigRef {
    fn new(value: Option<Value>) -> Self {
        Self {
            state: Arc::new(RefState {
                value: Mutex::new(value),
                listeners: Mutex::new(HashMap::new()),
                next_listener: Mutex::new(0),
            }),
        }
    }

    /// Current frozen value; `None` is the wire-level absence (`undefined`),
    /// while `Some(Value::Null)` is an explicit JSON null.
    pub fn get(&self) -> Option<Value> {
        self.state
            .value
            .lock()
            .expect("synced config ref poisoned")
            .clone()
    }

    pub fn get_snapshot(&self) -> Option<Value> {
        self.get()
    }

    /// Observe value changes. Every changed field of one update is set before
    /// any subscriber runs; notification order is field insertion order.
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        let id = {
            let mut next = self
                .state
                .next_listener
                .lock()
                .expect("synced config ref ids poisoned");
            let id = *next;
            *next += 1;
            self.state
                .listeners
                .lock()
                .expect("synced config ref listeners poisoned")
                .insert(id, listener);
            id
        };
        let state = Arc::downgrade(&self.state);
        Subscription::new(move || {
            if let Some(state) = state.upgrade()
                && let Ok(mut listeners) = state.listeners.lock()
            {
                listeners.remove(&id);
            }
        })
    }

    fn set(&self, value: Option<Value>) {
        *self.state.value.lock().expect("synced config ref poisoned") = value;
    }

    fn notify(&self) {
        let listeners = self
            .state
            .listeners
            .lock()
            .expect("synced config ref listeners poisoned")
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for listener in listeners {
            listener();
        }
    }
}

struct ActivationState {
    values: Mutex<SyncedConfigValues>,
    refs: Mutex<HashMap<String, SyncedConfigRef>>,
}

/// Read-only Config object of one activation. Properties materialize stable
/// references on first access; fields absent from the current values read as
/// `None` but can still be subscribed before they appear.
pub struct SyncedConfig {
    activation_id: usize,
    state: Arc<ActivationState>,
}

impl Clone for SyncedConfig {
    fn clone(&self) -> Self {
        Self {
            activation_id: self.activation_id,
            state: Arc::clone(&self.state),
        }
    }
}

impl SyncedConfig {
    pub fn activation_id(&self) -> usize {
        self.activation_id
    }

    /// Read or create one field reference.
    pub fn get(&self, field: &str) -> SyncedConfigRef {
        if let Some(reference) = self
            .state
            .refs
            .lock()
            .expect("synced config refs poisoned")
            .get(field)
            .cloned()
        {
            return reference;
        }
        let value = self
            .state
            .values
            .lock()
            .expect("synced config values poisoned")
            .get(field)
            .cloned();
        let reference = SyncedConfigRef::new(value);
        self.state
            .refs
            .lock()
            .expect("synced config refs poisoned")
            .insert(field.to_string(), reference.clone());
        reference
    }

    pub fn has(&self, field: &str) -> bool {
        self.state
            .values
            .lock()
            .expect("synced config values poisoned")
            .contains_key(field)
    }

    pub fn own_keys(&self) -> Vec<String> {
        self.state
            .values
            .lock()
            .expect("synced config values poisoned")
            .keys()
            .cloned()
            .collect()
    }

    fn write(&self, values: SyncedConfigValues) {
        let previous = {
            let mut current = self
                .state
                .values
                .lock()
                .expect("synced config values poisoned");
            let previous = std::mem::replace(&mut *current, values.clone());
            previous
        };
        let mut fields = previous
            .keys()
            .chain(values.keys())
            .cloned()
            .collect::<Vec<_>>();
        fields.sort();
        fields.dedup();
        let mut changed = Vec::new();
        for field in fields {
            let old = previous.get(&field);
            let new = values.get(&field);
            if old == new {
                continue;
            }
            if let Some(reference) = self
                .state
                .refs
                .lock()
                .expect("synced config refs poisoned")
                .get(&field)
                .cloned()
            {
                changed.push((reference, new.cloned()));
            }
        }
        // First publish every changed field, then notify. Cross-field readers
        // therefore never observe a half-written synced update.
        for (reference, value) in &changed {
            reference.set(value.clone());
        }
        for (reference, _) in changed {
            reference.notify();
        }
    }
}

struct EntryState {
    values: SyncedConfigValues,
    current: Option<(usize, Weak<ActivationState>)>,
    next_activation: usize,
}

/// Latest synced values of one package and the Config object of its current activation.
pub struct SyncedConfigEntry {
    state: Mutex<EntryState>,
}

impl SyncedConfigEntry {
    /// Construct with Host-validated values. serde values are immutable in
    /// Rust, so deep-freezing is structural rather than a runtime operation.
    pub fn new(values: SyncedConfigValues) -> Self {
        Self {
            state: Mutex::new(EntryState {
                values,
                current: None,
                next_activation: 0,
            }),
        }
    }

    /// Whether no field currently has a value.
    pub fn empty(&self) -> bool {
        self.state
            .lock()
            .expect("synced config entry poisoned")
            .values
            .is_empty()
    }

    /// Start an activation: a new Config object holding the latest values;
    /// the previous activation stops receiving writes.
    pub fn activate(&self) -> SyncedConfig {
        let mut state = self.state.lock().expect("synced config entry poisoned");
        let activation_id = state.next_activation;
        state.next_activation += 1;
        let activation = Arc::new(ActivationState {
            values: Mutex::new(state.values.clone()),
            refs: Mutex::new(HashMap::new()),
        });
        state.current = Some((activation_id, Arc::downgrade(&activation)));
        SyncedConfig {
            activation_id,
            state: activation,
        }
    }

    /// The current activation's Config object while it is strongly held.
    pub fn config(&self) -> Option<SyncedConfig> {
        let state = self.state.lock().expect("synced config entry poisoned");
        let (activation_id, weak) = state.current.as_ref()?;
        Some(SyncedConfig {
            activation_id: *activation_id,
            state: weak.upgrade()?,
        })
    }

    /// End an activation. When `config` is omitted or names the current
    /// activation, later values wait for the next activation.
    pub fn release(&self, config: Option<&SyncedConfig>) {
        let mut state = self.state.lock().expect("synced config entry poisoned");
        let matches = match (state.current.as_ref(), config) {
            (Some((current, _)), Some(config)) => *current == config.activation_id,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if matches {
            state.current = None;
        }
    }

    /// Replace the complete values and publish changed fields to the current
    /// activation, if one is running.
    pub fn update(&self, values: SyncedConfigValues) {
        let current = {
            let mut state = self.state.lock().expect("synced config entry poisoned");
            state.values = values.clone();
            state.current.as_ref().and_then(|(_, weak)| weak.upgrade())
        };
        if let Some(activation) = current {
            let config = SyncedConfig {
                activation_id: 0,
                state: activation,
            };
            config.write(values);
        }
    }
}

/// Build the object a plugin activation receives as its `apply` config,
/// holding fixed values.
pub fn synced_config(values: SyncedConfigValues) -> SyncedConfig {
    SyncedConfigEntry::new(values).activate()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex as StdMutex;

    #[test]
    fn activation_refs_are_stable_and_update_before_notify() {
        let entry = SyncedConfigEntry::new(HashMap::from([("a".into(), json!(1))]));
        let config = entry.activate();
        let a = config.get("a");
        assert!(std::ptr::eq(
            Arc::as_ptr(&a.state),
            Arc::as_ptr(&config.get("a").state)
        ));
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let calls_listener = Arc::clone(&calls);
        let subscription = a.subscribe(Arc::new(move || {
            calls_listener.lock().unwrap().push("hit");
        }));
        entry.update(HashMap::from([
            ("a".into(), json!(2)),
            ("b".into(), json!(3)),
        ]));
        assert_eq!(a.get(), Some(json!(2)));
        assert_eq!(calls.lock().unwrap().len(), 1);
        drop(subscription);
        entry.release(Some(&config));
        entry.update(HashMap::from([("a".into(), json!(4))]));
        assert_eq!(a.get(), Some(json!(2)));
    }
}
