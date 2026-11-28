//! Browser-preference snapshot store for the creation cost notice.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::{Rc, Weak},
};

use dsh_prelude::{anyhow::Result, serde_json, tracing};

use super::INFO_DISMISSED_KEY;

pub type Observer = Rc<dyn Fn()>;

/// Key-value backing store supplied by the native shell. Storage failure only
/// disables persistence; the in-memory preference remains usable.
pub trait PreferenceStorage {
    fn read(&self, key: &str) -> Result<Option<String>>;
    fn write(&self, key: &str, contents: &str) -> Result<()>;
}

pub struct CreationInfoSubscription(Option<Box<dyn FnOnce()>>);

impl Drop for CreationInfoSubscription {
    fn drop(&mut self) {
        if let Some(dispose) = self.0.take() {
            dispose();
        }
    }
}

struct Inner {
    state: Cell<bool>,
    listeners: RefCell<BTreeMap<u64, Observer>>,
    next_listener: Cell<u64>,
    storage: Option<Rc<dyn PreferenceStorage>>,
}

/// Shared plugin-lifetime notice preference. Clones observe and mutate the
/// same snapshot, as every card did through the browser registration closure.
pub struct CreationInfoStore(Rc<Inner>);

impl Clone for CreationInfoStore {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl CreationInfoStore {
    pub fn snapshot(&self) -> bool {
        self.0.state.get()
    }

    pub fn set(&self, next: bool) {
        if self.snapshot() == next {
            return;
        }
        self.0.state.set(next);
        if let Some(storage) = &self.0.storage {
            let contents = if next { "true" } else { "false" };
            if let Err(error) = storage.write(INFO_DISMISSED_KEY, contents) {
                tracing::warn!(%error, "creation notice persistence failed");
            }
        }
        let listeners: Vec<_> = self.0.listeners.borrow().values().cloned().collect();
        for listener in listeners {
            if catch_unwind(AssertUnwindSafe(|| listener())).is_err() {
                tracing::warn!("creation notice subscriber panicked");
            }
        }
    }

    pub fn subscribe(&self, observer: Observer) -> CreationInfoSubscription {
        let id = self.0.next_listener.get();
        self.0.next_listener.set(id + 1);
        self.0.listeners.borrow_mut().insert(id, observer);
        let inner: Weak<Inner> = Rc::downgrade(&self.0);
        CreationInfoSubscription(Some(Box::new(move || {
            if let Some(inner) = inner.upgrade() {
                inner.listeners.borrow_mut().remove(&id);
            }
        })))
    }
}

/// Rehydrate the browser-local boolean under the source persistence key. A
/// missing, unreadable, or malformed value leaves the first notice visible.
pub fn create_creation_info_store(storage: Option<Rc<dyn PreferenceStorage>>) -> CreationInfoStore {
    let mut initial = false;
    if let Some(storage) = &storage {
        match storage.read(INFO_DISMISSED_KEY) {
            Ok(Some(raw)) => match serde_json::from_str::<serde_json::Value>(&raw) {
                // The source store trusts its whole JSON value after parsing.
                // Preserve JavaScript truthiness even for externally corrupted
                // values rather than imposing a bool schema it never had.
                Ok(value) => {
                    initial = match value {
                        serde_json::Value::Null => false,
                        serde_json::Value::Bool(value) => value,
                        serde_json::Value::Number(value) => {
                            value.as_f64().is_some_and(|value| value != 0.0)
                        }
                        serde_json::Value::String(value) => !value.is_empty(),
                        serde_json::Value::Array(_) | serde_json::Value::Object(_) => true,
                    }
                }
                Err(error) => tracing::warn!(%error, "creation notice rehydration failed"),
            },
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "creation notice rehydration failed"),
        }
    }
    CreationInfoStore(Rc::new(Inner {
        state: Cell::new(initial),
        listeners: RefCell::new(BTreeMap::new()),
        next_listener: Cell::new(0),
        storage,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Memory(RefCell<BTreeMap<String, String>>);

    impl PreferenceStorage for Memory {
        fn read(&self, key: &str) -> Result<Option<String>> {
            Ok(self.0.borrow().get(key).cloned())
        }

        fn write(&self, key: &str, contents: &str) -> Result<()> {
            self.0.borrow_mut().insert(key.into(), contents.into());
            Ok(())
        }
    }

    #[test]
    fn acknowledgement_is_shared_persistent_and_synchronously_observed() {
        let memory = Rc::new(Memory::default());
        let first = create_creation_info_store(Some(memory.clone()));
        assert!(!first.snapshot());
        let calls = Rc::new(Cell::new(0));
        let observer = calls.clone();
        let subscription = first.subscribe(Rc::new(move || observer.set(observer.get() + 1)));
        first.set(true);
        assert_eq!(calls.get(), 1);
        assert_eq!(
            memory.read(INFO_DISMISSED_KEY).unwrap().as_deref(),
            Some("true")
        );
        assert!(create_creation_info_store(Some(memory)).snapshot());
        first.set(true);
        assert_eq!(calls.get(), 1);
        drop(subscription);
        first.set(false);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn malformed_or_unavailable_storage_only_disables_persistence() {
        let memory = Rc::new(Memory::default());
        memory
            .0
            .borrow_mut()
            .insert(INFO_DISMISSED_KEY.into(), "not json".into());
        let store = create_creation_info_store(Some(memory));
        assert!(!store.snapshot());
        store.set(true);
        assert!(store.snapshot());
    }

    #[test]
    fn rehydrated_json_uses_javascript_truthiness_without_validation() {
        for (raw, expected) in [
            ("true", true),
            ("false", false),
            ("1", true),
            ("0", false),
            ("\"x\"", true),
            ("\"\"", false),
            ("null", false),
            ("[]", true),
        ] {
            let memory = Rc::new(Memory::default());
            memory
                .0
                .borrow_mut()
                .insert(INFO_DISMISSED_KEY.into(), raw.into());
            assert_eq!(
                create_creation_info_store(Some(memory)).snapshot(),
                expected
            );
        }
    }
}
