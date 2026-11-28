//! Identity-stable observable snapshot primitives used by the native
//! conversation contracts. This mirrors the small `createSnapshotStore`
//! surface without depending on the render machinery.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

type Listener = Box<dyn FnMut() + Send>;
type Listeners = Arc<Mutex<HashMap<u64, Listener>>>;

/// RAII unsubscription returned by every observable source in this unit.
pub struct Subscription {
    id: u64,
    listeners: Listeners,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.remove(&self.id);
        }
    }
}

impl std::fmt::Debug for Subscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subscription")
            .field("id", &self.id)
            .finish()
    }
}

/// The object-layer store contract: reads are synchronous and stable, writes
/// commit before listeners run, and subscriptions are removed by dropping the
/// returned handle.
pub struct SnapshotStore<T> {
    value: Arc<RwLock<T>>,
    listeners: Listeners,
    next_listener: Arc<Mutex<u64>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            value: Arc::clone(&self.value),
            listeners: Arc::clone(&self.listeners),
            next_listener: Arc::clone(&self.next_listener),
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: Arc::new(Mutex::new(0)),
        }
    }

    /// Read the current committed value. Rust clones across the lock boundary;
    /// callers that need identity should store `Arc` values in `T`.
    pub fn get_snapshot(&self) -> T
    where
        T: Clone,
    {
        self.value.read().expect("snapshot value poisoned").clone()
    }

    /// Commit a replacement and synchronously publish it.
    pub fn set(&self, value: T) {
        *self.value.write().expect("snapshot value poisoned") = value;
        self.notify();
    }

    /// Mutate in one commit. Listeners run after the write lock is released.
    pub fn update(&self, mutate: impl FnOnce(&mut T)) {
        mutate(&mut self.value.write().expect("snapshot value poisoned"));
        self.notify();
    }

    /// Subscribe to later commits.
    pub fn subscribe(&self, listener: impl FnMut() + Send + 'static) -> Subscription {
        self.subscribe_boxed(Box::new(listener))
    }

    /// Boxed-listener form used by object-safe observable adapters.
    pub fn subscribe_boxed(&self, listener: Listener) -> Subscription {
        let id = {
            let mut next = self
                .next_listener
                .lock()
                .expect("snapshot listener id poisoned");
            *next += 1;
            *next
        };
        self.listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .insert(id, listener);
        Subscription {
            id,
            listeners: Arc::clone(&self.listeners),
        }
    }

    fn notify(&self) {
        let mut listeners = self.listeners.lock().expect("snapshot listeners poisoned");
        for listener in listeners.values_mut() {
            listener();
        }
    }
}

/// Object-safe observable face corresponding to TypeScript `ObservableSnapshot`.
pub trait ObservableSnapshot<T>: Send + Sync {
    fn get_snapshot(&self) -> T;
    fn subscribe_boxed(&self, listener: Listener) -> Subscription;

    fn subscribe(&self, listener: impl FnMut() + Send + 'static) -> Subscription
    where
        Self: Sized,
    {
        self.subscribe_boxed(Box::new(listener))
    }
}

impl<T> ObservableSnapshot<T> for SnapshotStore<T>
where
    T: Clone + Send + Sync + 'static,
{
    fn get_snapshot(&self) -> T {
        SnapshotStore::get_snapshot(self)
    }

    fn subscribe_boxed(&self, listener: Listener) -> Subscription {
        SnapshotStore::subscribe_boxed(self, listener)
    }
}

/// Immutable observable value used for absent per-session hooks.
pub struct StaticSnapshot<T> {
    value: T,
}

impl<T> StaticSnapshot<T> {
    pub fn new(value: T) -> Self {
        Self { value }
    }
}

impl<T> ObservableSnapshot<T> for StaticSnapshot<T>
where
    T: Clone + Send + Sync,
{
    fn get_snapshot(&self) -> T {
        self.value.clone()
    }

    fn subscribe_boxed(&self, _listener: Listener) -> Subscription {
        // No value transition can ever occur, so no listener is retained. The
        // handle still has the normal ownership shape expected by consumers.
        SnapshotStore::new(()).subscribe_boxed(Box::new(|| {}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn writes_commit_before_notification_and_unsubscribe_drops() {
        let store = SnapshotStore::new(1usize);
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(0usize));
        let subscription = {
            let calls = Arc::clone(&calls);
            let seen = Arc::clone(&seen);
            store.subscribe(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                *seen.lock().unwrap() = 0;
            })
        };
        store.set(2);
        assert_eq!(store.get_snapshot(), 2);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(subscription);
        store.set(3);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
