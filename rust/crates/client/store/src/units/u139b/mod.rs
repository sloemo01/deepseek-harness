//! Observable client snapshots and scoped viewing-state persistence.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::{Rc, Weak},
};

use dsh_prelude::{
    anyhow::Result,
    serde::{Serialize, de::DeserializeOwned},
    serde_json, tracing,
};

pub type Observer = Rc<dyn Fn()>;

pub trait ObservableSnapshot<T> {
    fn snapshot(&self) -> Rc<T>;
    fn subscribe(&self, observer: Observer) -> Subscription;
}

pub struct Subscription(Option<Box<dyn FnOnce()>>);

impl Subscription {
    pub fn new(dispose: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(dispose)))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(dispose) = self.0.take() {
            dispose();
        }
    }
}

pub trait Persistence {
    fn read(&self, key: &str) -> Result<Option<String>>;
    fn write(&self, key: &str, contents: &str) -> Result<()>;
    fn remove(&self, key: &str) -> Result<()>;
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flush {
    #[default]
    Sync,
    Frame,
}

struct Persistent<T> {
    backend: Rc<dyn Persistence>,
    key: String,
    encode: fn(&T) -> serde_json::Result<String>,
}

struct Inner<T> {
    state: RefCell<Rc<T>>,
    listeners: RefCell<BTreeMap<u64, Observer>>,
    next_listener: Cell<u64>,
    flush: Flush,
    pending: Cell<bool>,
    persist: Option<Persistent<T>>,
}

pub struct SnapshotStore<T>(Rc<Inner<T>>);

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: 'static> ObservableSnapshot<T> for SnapshotStore<T> {
    fn snapshot(&self) -> Rc<T> {
        self.0.state.borrow().clone()
    }

    fn subscribe(&self, observer: Observer) -> Subscription {
        let id = self.0.next_listener.get();
        self.0.next_listener.set(id + 1);
        self.0.listeners.borrow_mut().insert(id, observer);
        let inner: Weak<Inner<T>> = Rc::downgrade(&self.0);
        Subscription::new(move || {
            if let Some(inner) = inner.upgrade() {
                inner.listeners.borrow_mut().remove(&id);
            }
        })
    }
}

impl<T: 'static> SnapshotStore<T> {
    pub fn new(initial: T, flush: Flush) -> Self {
        Self::build(initial, flush, None)
    }

    fn build(initial: T, flush: Flush, persist: Option<Persistent<T>>) -> Self {
        Self(Rc::new(Inner {
            state: RefCell::new(Rc::new(initial)),
            listeners: RefCell::new(BTreeMap::new()),
            next_listener: Cell::new(0),
            flush,
            pending: Cell::new(false),
            persist,
        }))
    }

    pub fn set(&self, next: T) {
        let next = Rc::new(next);
        self.0.state.replace(next.clone());
        if let Some(persist) = &self.0.persist
            && let Err(error) = (persist.encode)(&next)
                .map_err(Into::into)
                .and_then(|data| persist.backend.write(&persist.key, &data))
        {
            tracing::warn!(%error, "snapshot store persistence failed");
        }
        match self.0.flush {
            Flush::Sync => self.notify(),
            Flush::Frame => self.0.pending.set(true),
        }
    }

    pub fn update(&self, mutate: impl FnOnce(&mut T))
    where
        T: Clone + PartialEq,
    {
        let current = self.snapshot();
        let mut draft = (*current).clone();
        mutate(&mut draft);
        if *current != draft {
            self.set(draft);
        }
    }

    /// Publish pending invalidation once. The frame owner calls this on its next frame.
    pub fn flush_frame(&self) -> bool {
        if !self.0.pending.replace(false) {
            return false;
        }
        self.notify();
        true
    }

    pub fn clear_persisted(&self) {
        if let Some(persist) = &self.0.persist
            && let Err(error) = persist.backend.remove(&persist.key)
        {
            tracing::warn!(%error, "snapshot store persistence removal failed");
        }
    }

    fn notify(&self) {
        let listeners: Vec<_> = self.0.listeners.borrow().values().cloned().collect();
        for listener in listeners {
            if catch_unwind(AssertUnwindSafe(|| listener())).is_err() {
                tracing::warn!("snapshot store subscriber panicked");
            }
        }
    }
}

impl<T: Serialize + DeserializeOwned + 'static> SnapshotStore<T> {
    pub fn persisted(
        initial: T,
        flush: Flush,
        backend: Rc<dyn Persistence>,
        name: &str,
        scope: Option<&str>,
    ) -> Self {
        let key = scope.map_or_else(|| name.into(), |scope| format!("{name}.{scope}"));
        let initial = match backend.read(&key).and_then(|raw| {
            raw.map(|raw| serde_json::from_str(&raw))
                .transpose()
                .map_err(Into::into)
        }) {
            Ok(value) => value.unwrap_or(initial),
            Err(error) => {
                tracing::warn!(%error, "snapshot store rehydration failed");
                initial
            }
        };
        Self::build(
            initial,
            flush,
            Some(Persistent {
                backend,
                key,
                encode: serde_json::to_string,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Memory(RefCell<BTreeMap<String, String>>);

    impl Persistence for Memory {
        fn read(&self, key: &str) -> Result<Option<String>> {
            Ok(self.0.borrow().get(key).cloned())
        }
        fn write(&self, key: &str, json: &str) -> Result<()> {
            self.0.borrow_mut().insert(key.into(), json.into());
            Ok(())
        }
        fn remove(&self, key: &str) -> Result<()> {
            self.0.borrow_mut().remove(key);
            Ok(())
        }
    }

    #[test]
    fn frame_updates_publish_fresh_values_and_coalesce_invalidations() {
        let store = SnapshotStore::new(vec![0], Flush::Frame);
        let calls = Rc::new(Cell::new(0));
        let observer = calls.clone();
        let subscription = store.subscribe(Rc::new(move || observer.set(observer.get() + 1)));
        let initial = store.snapshot();
        store.update(|_| {});
        assert!(Rc::ptr_eq(&initial, &store.snapshot()));
        store.set(vec![1]);
        store.update(|v| v.push(2));
        assert_eq!(*store.snapshot(), [1, 2]);
        assert_eq!(calls.get(), 0);
        assert!(store.flush_frame());
        assert!(!store.flush_frame());
        assert_eq!(calls.get(), 1);
        drop(subscription);
        store.set(vec![3]);
        store.flush_frame();
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn scalar_persistence_is_scoped_and_only_cleared_explicitly() {
        let backend = Rc::new(Memory::default());
        let create = |scope| {
            SnapshotStore::persisted(String::new(), Flush::Sync, backend.clone(), "draft", scope)
        };
        let first = create(Some("first"));
        first.set("text".into());
        drop(first);
        assert_eq!(backend.read("draft.first").unwrap().unwrap(), "\"text\"");
        assert_eq!(*create(Some("first")).snapshot(), "text");
        assert!(create(Some("second")).snapshot().is_empty());
        create(Some("first")).clear_persisted();
        assert!(create(Some("first")).snapshot().is_empty());
    }
}
