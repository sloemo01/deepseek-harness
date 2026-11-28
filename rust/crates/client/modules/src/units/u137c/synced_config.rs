//! Browser-synced plugin configuration.
//!
//! The JavaScript contract exposes a read-only Proxy whose properties lazily
//! become references. Rust has no dynamic property proxy, so the same object is
//! represented by `SyncedConfigActivation::field()` plus enumeration methods;
//! value ordering, replacement, activation isolation, and subscriber semantics
//! match the source exactly.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

use serde_json::Value;

use super::manifest::SyncedConfigValues;
use super::notify::notify_subscribers;

type Listener = Arc<dyn Fn() + Send + Sync>;

struct ReferenceInner {
    value: Option<Value>,
    listeners: Vec<Listener>,
}

/// Rust values are immutable by construction once shared through `Arc`; this
/// deep clone marks the point at which the source recursively freezes values.
pub fn freeze(value: &Value) -> Value {
    value.clone()
}

/// One live synced Config field reference.
#[derive(Clone)]
pub struct SyncedConfigRef {
    inner: Arc<Mutex<ReferenceInner>>,
}

impl SyncedConfigRef {
    pub fn get(&self) -> Option<Value> {
        self.inner
            .lock()
            .expect("synced config poisoned")
            .value
            .clone()
    }

    pub fn get_snapshot(&self) -> Option<Value> {
        self.get()
    }

    /// Observe changes. The disposer removes exactly this registration.
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let listener: Listener = Arc::new(listener);
        self.inner
            .lock()
            .expect("synced config poisoned")
            .listeners
            .push(Arc::clone(&listener));
        let inner = Arc::downgrade(&self.inner);
        move || {
            if let Some(inner) = inner.upgrade() {
                inner
                    .lock()
                    .expect("synced config poisoned")
                    .listeners
                    .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
            }
        }
    }

    fn set(&self, value: Option<Value>) {
        self.inner.lock().expect("synced config poisoned").value = value;
    }

    fn notify(&self) {
        notify_subscribers(
            &self
                .inner
                .lock()
                .expect("synced config poisoned")
                .listeners
                .clone(),
            "synced configuration",
        );
    }
}

/// Read-only Config object of one plugin activation.
pub struct SyncedConfigActivation {
    values: Mutex<SyncedConfigValues>,
    refs: Mutex<BTreeMap<String, SyncedConfigRef>>,
}

impl SyncedConfigActivation {
    fn new(values: SyncedConfigValues) -> Arc<Self> {
        Arc::new(Self {
            values: Mutex::new(values),
            refs: Mutex::new(BTreeMap::new()),
        })
    }

    /// Return the stable reference for one field, creating it on first access.
    pub fn field(&self, field: &str) -> SyncedConfigRef {
        let mut refs = self.refs.lock().expect("synced config poisoned");
        refs.entry(field.to_owned())
            .or_insert_with(|| {
                let value = self
                    .values
                    .lock()
                    .expect("synced config poisoned")
                    .get(field)
                    .cloned();
                SyncedConfigRef {
                    inner: Arc::new(Mutex::new(ReferenceInner {
                        value,
                        listeners: Vec::new(),
                    })),
                }
            })
            .clone()
    }

    pub fn keys(&self) -> Vec<String> {
        self.values
            .lock()
            .expect("synced config poisoned")
            .keys()
            .cloned()
            .collect()
    }

    pub fn contains(&self, field: &str) -> bool {
        self.values
            .lock()
            .expect("synced config poisoned")
            .contains_key(field)
    }

    pub fn values(&self) -> SyncedConfigValues {
        self.values.lock().expect("synced config poisoned").clone()
    }

    /// Set every changed field before notifying any changed field's subscribers.
    fn write(&self, values: SyncedConfigValues) {
        let changed: BTreeSet<String> = {
            let mut previous = self.values.lock().expect("synced config poisoned");
            let fields = previous
                .keys()
                .chain(values.keys())
                .cloned()
                .collect::<BTreeSet<_>>();
            let changed = fields
                .into_iter()
                .filter(|field| previous.get(field) != values.get(field))
                .collect::<BTreeSet<_>>();
            if changed.is_empty() {
                return;
            }
            *previous = values.clone();
            changed
        };
        let refs_to_notify = {
            let refs = self.refs.lock().expect("synced config poisoned");
            for field in &changed {
                if let Some(reference) = refs.get(field) {
                    reference.set(values.get(field).cloned());
                }
            }
            changed
                .iter()
                .filter_map(|field| refs.get(field).cloned())
                .collect::<Vec<_>>()
        };
        for reference in refs_to_notify {
            reference.notify();
        }
    }
}

/// Latest synced values of one package and the Config object of its current activation.
pub type SyncedConfigReference = SyncedConfigRef;

pub struct SyncedConfigEntry {
    values: Mutex<SyncedConfigValues>,
    current: Mutex<Option<Weak<SyncedConfigActivation>>>,
}

impl SyncedConfigEntry {
    pub fn new(values: SyncedConfigValues) -> Self {
        Self {
            values: Mutex::new(values),
            current: Mutex::new(None),
        }
    }

    pub fn empty(&self) -> bool {
        self.values
            .lock()
            .expect("synced config poisoned")
            .is_empty()
    }

    pub fn values(&self) -> SyncedConfigValues {
        self.values.lock().expect("synced config poisoned").clone()
    }

    pub fn config(&self) -> Option<Arc<SyncedConfigActivation>> {
        self.current
            .lock()
            .expect("synced config poisoned")
            .as_ref()
            .and_then(Weak::upgrade)
    }

    /// Start an activation. The previous activation stops receiving writes.
    pub fn activate(&self) -> Arc<SyncedConfigActivation> {
        let activation = SyncedConfigActivation::new(
            self.values.lock().expect("synced config poisoned").clone(),
        );
        *self.current.lock().expect("synced config poisoned") = Some(Arc::downgrade(&activation));
        activation
    }

    /// End the current activation, or the supplied activation only.
    pub fn release(&self, config: Option<&Arc<SyncedConfigActivation>>) {
        let mut current = self.current.lock().expect("synced config poisoned");
        let clear = match config {
            None => true,
            Some(expected) => current
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|active| Arc::ptr_eq(expected, &active)),
        };
        if clear {
            *current = None;
        }
    }

    pub fn release_current(&self) {
        *self.current.lock().expect("synced config poisoned") = None;
    }

    pub fn update(&self, values: SyncedConfigValues) {
        *self.values.lock().expect("synced config poisoned") = values.clone();
        if let Some(activation) = self.config() {
            activation.write(values);
        }
    }
}
