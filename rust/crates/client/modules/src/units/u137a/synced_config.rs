//! Browser-synced plugin configuration. Each activation gets its own object of
//! references; only the current activation receives later complete values.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

use serde_json::Value;

pub type SyncedConfigValues = BTreeMap<String, Value>;

fn same_json(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

struct ReferenceInner {
    value: Option<Value>,
    listeners: Vec<Arc<dyn Fn() + Send + Sync>>,
}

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
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let listener: Arc<dyn Fn() + Send + Sync> = Arc::new(listener);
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
        for listener in self
            .inner
            .lock()
            .expect("synced config poisoned")
            .listeners
            .clone()
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
        }
    }
}

/// One activation's read-only Config object. In native Rust the object is a typed
/// facade whose `field` method lazily creates stable references, matching the TS Proxy.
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
    fn write(&self, values: SyncedConfigValues) {
        let changed: BTreeSet<String> = {
            let mut previous = self.values.lock().expect("synced config poisoned");
            let fields: BTreeSet<String> = previous.keys().chain(values.keys()).cloned().collect();
            let changed = fields
                .into_iter()
                .filter(|field| !same_json(previous.get(field), values.get(field)))
                .collect::<BTreeSet<_>>();
            if changed.is_empty() {
                return;
            }
            *previous = values.clone();
            changed
        };
        let refs = self.refs.lock().expect("synced config poisoned");
        // Every changed field is set before any subscriber runs.
        for field in &changed {
            if let Some(reference) = refs.get(field) {
                reference.set(values.get(field).cloned());
            }
        }
        for field in &changed {
            if let Some(reference) = refs.get(field) {
                reference.notify();
            }
        }
    }
}

/// Latest synced values of one package and the Config object of its current activation.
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
    pub fn activate(&self) -> Arc<SyncedConfigActivation> {
        let activation = SyncedConfigActivation::new(
            self.values.lock().expect("synced config poisoned").clone(),
        );
        *self.current.lock().expect("synced config poisoned") = Some(Arc::downgrade(&activation));
        activation
    }
    pub fn release(&self) {
        *self.current.lock().expect("synced config poisoned") = None;
    }
    pub fn update(&self, values: SyncedConfigValues) {
        *self.values.lock().expect("synced config poisoned") = values.clone();
        if let Some(activation) = self.config() {
            activation.write(values);
        }
    }
}
