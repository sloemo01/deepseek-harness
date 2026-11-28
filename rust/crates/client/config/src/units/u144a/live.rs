use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
};

use dsh_prelude::{serde_json::Value, tracing};

use super::{ActivationId, ConfigSnapshot, SyncedConfigValues};

type Listeners = BTreeMap<u64, Rc<dyn Fn()>>;

#[derive(Default)]
pub struct ConfigField {
    value: RefCell<Option<Rc<Value>>>,
    listeners: Rc<RefCell<Listeners>>,
    next: Cell<u64>,
}

impl ConfigField {
    pub fn get(&self) -> Option<Rc<Value>> {
        self.value.borrow().clone()
    }

    pub fn get_snapshot(&self) -> Option<Rc<Value>> {
        self.get()
    }

    pub fn subscribe(&self, notify: impl Fn() + 'static) -> FieldSubscription {
        let id = self.next.get();
        self.next.set(id + 1);
        self.listeners.borrow_mut().insert(id, Rc::new(notify));
        FieldSubscription {
            id,
            listeners: Rc::downgrade(&self.listeners),
        }
    }

    fn notify(&self) {
        let ids: Vec<_> = self.listeners.borrow().keys().copied().collect();
        for id in ids {
            let callback = self.listeners.borrow().get(&id).cloned();
            if let Some(callback) = callback
                && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback())).is_err()
            {
                tracing::error!("synced configuration observer panicked");
            }
        }
    }
}

pub struct FieldSubscription {
    id: u64,
    listeners: Weak<RefCell<Listeners>>,
}

impl Drop for FieldSubscription {
    fn drop(&mut self) {
        if let Some(listeners) = self.listeners.upgrade() {
            listeners.borrow_mut().remove(&self.id);
        }
    }
}

pub struct LiveConfig {
    snapshot: RefCell<Rc<ConfigSnapshot>>,
    fields: RefCell<BTreeMap<String, Rc<ConfigField>>>,
}

impl LiveConfig {
    pub fn snapshot(&self) -> Rc<ConfigSnapshot> {
        self.snapshot.borrow().clone()
    }

    pub fn field(&self, name: &str) -> Rc<ConfigField> {
        self.fields
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| {
                Rc::new(ConfigField {
                    value: RefCell::new(self.snapshot.borrow().get(name).cloned().map(Rc::new)),
                    ..ConfigField::default()
                })
            })
            .clone()
    }

    fn update(&self, values: &SyncedConfigValues) {
        let prior = self.snapshot();
        if prior.values == *values {
            return;
        }
        self.snapshot.replace(Rc::new(ConfigSnapshot {
            activation: prior.activation,
            values: values.clone(),
        }));
        let changed: Vec<_> = self
            .fields
            .borrow()
            .iter()
            .filter(|(name, _)| prior.get(name) != values.get(*name))
            .map(|(name, field)| {
                field.value.replace(values.get(name).cloned().map(Rc::new));
                field.clone()
            })
            .collect();
        for field in changed {
            field.notify();
        }
    }
}

#[derive(Default)]
pub struct ConfigEntry {
    values: SyncedConfigValues,
    current: Option<Rc<LiveConfig>>,
}

impl ConfigEntry {
    pub fn new(values: SyncedConfigValues) -> Self {
        Self {
            values,
            current: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn current(&self) -> Option<Rc<LiveConfig>> {
        self.current.clone()
    }

    pub fn activate(&mut self, activation: ActivationId) -> Rc<LiveConfig> {
        let current = Rc::new(LiveConfig {
            snapshot: RefCell::new(Rc::new(ConfigSnapshot {
                activation,
                values: self.values.clone(),
            })),
            fields: RefCell::default(),
        });
        self.current = Some(current.clone());
        current
    }

    pub fn release(&mut self, activation: Option<&LiveConfig>) {
        if activation.is_none_or(|activation| {
            self.current
                .as_deref()
                .is_some_and(|current| std::ptr::eq(current, activation))
        }) {
            self.current = None;
        }
    }

    pub fn update(&mut self, values: SyncedConfigValues) {
        self.values = values;
        if let Some(current) = &self.current {
            current.update(&self.values);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_publish_atomically_and_unchanged_values_keep_their_identity() {
        let mut entry = ConfigEntry::default();
        let config = entry.activate(ActivationId::new(1));
        let first = config.field("a");
        let second = config.field("b");
        let calls = Rc::new(Cell::new(0));
        let subscription = first.subscribe({
            let (second, calls) = (second.clone(), calls.clone());
            move || {
                assert_eq!(second.get().as_deref(), Some(&Value::Bool(true)));
                calls.set(calls.get() + 1);
            }
        });
        let values = BTreeMap::from([("a".into(), Value::Null), ("b".into(), Value::Bool(true))]);
        entry.update(values.clone());
        let value = first.get().unwrap();
        assert_eq!(*value, Value::Null);
        assert_eq!(calls.get(), 1);
        entry.update(values);
        assert!(Rc::ptr_eq(&first.get().unwrap(), &value));
        assert!(Rc::ptr_eq(&first, &config.field("a")));
        assert_eq!(calls.get(), 1);
        drop(subscription);
        entry.update(BTreeMap::new());
        assert!(first.get().is_none());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn stale_release_cannot_end_the_replacement_and_old_fields_stop_updating() {
        let mut entry = ConfigEntry::default();
        let old = entry.activate(ActivationId::new(1));
        let current = entry.activate(ActivationId::new(2));
        entry.release(Some(&old));
        entry.update(BTreeMap::from([("a".into(), Value::Null)]));
        assert!(old.field("a").get().is_none());
        assert_eq!(current.field("a").get().as_deref(), Some(&Value::Null));
        entry.release(Some(&current));
        entry.update(BTreeMap::new());
        assert!(entry.current().is_none());
        assert_eq!(current.field("a").get().as_deref(), Some(&Value::Null));
        assert!(
            entry
                .activate(ActivationId::new(3))
                .field("a")
                .get()
                .is_none()
        );
    }
}
