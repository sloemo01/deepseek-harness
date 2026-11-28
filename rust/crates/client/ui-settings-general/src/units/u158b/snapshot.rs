//! Minimal observable snapshot facade for desktop carrier state.
//!
//! `dsh-client-store` is the canonical engine, but the package-root bridge
//! types owned by `u158a` intentionally do not require serde bounds. The two
//! carrier sources need a bare observable over those exact types, so this
//! narrow implementation provides the same synchronous get/set/subscribe
//! contract without persistence or action machinery.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Removes one subscription when invoked.
pub type SnapshotUnsubscribe = Box<dyn FnOnce() + Send>;
/// Listener invoked after a snapshot replacement.
pub type SnapshotListener = Arc<dyn Fn() + Send + Sync>;

struct Inner<T> {
    state: RwLock<T>,
    listeners: Arc<Mutex<HashMap<usize, SnapshotListener>>>,
    next_listener: AtomicUsize,
}

/// Cloneable bare snapshot source. Clones share one state identity, matching
/// the stable object identity required by the web renderer's hook binding.
pub struct SnapshotStore<T> {
    inner: Arc<Inner<T>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(initial: T) -> Self {
        Self {
            inner: Arc::new(Inner {
                state: RwLock::new(initial),
                listeners: Arc::new(Mutex::new(HashMap::new())),
                next_listener: AtomicUsize::new(1),
            }),
        }
    }

    pub fn subscribe(&self, listener: SnapshotListener) -> SnapshotUnsubscribe {
        let id = self.inner.next_listener.fetch_add(1, Ordering::Relaxed);
        self.inner
            .listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .insert(id, listener);
        let listeners = Arc::clone(&self.inner.listeners);
        Box::new(move || {
            listeners
                .lock()
                .expect("snapshot listeners poisoned")
                .remove(&id);
        })
    }

    fn notify(&self) {
        let listeners: Vec<SnapshotListener> = self
            .inner
            .listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in listeners {
            listener();
        }
    }
}

impl<T: Clone> SnapshotStore<T> {
    pub fn get(&self) -> T {
        self.inner
            .state
            .read()
            .expect("snapshot state poisoned")
            .clone()
    }

    pub fn set(&self, next: T) {
        {
            let mut state = self.inner.state.write().expect("snapshot state poisoned");
            *state = next;
        }
        self.notify();
    }

    pub fn update(&self, mutator: impl FnOnce(&mut T)) {
        {
            let mut state = self.inner.state.write().expect("snapshot state poisoned");
            mutator(&mut state);
        }
        self.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn subscribers_observe_writes_and_unsubscribe() {
        let store = SnapshotStore::new(0usize);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let off = store.subscribe(Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        }));
        store.set(1);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        off();
        store.set(2);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(store.get(), 2);
    }
}
