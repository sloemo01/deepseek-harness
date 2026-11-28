//! Small synchronous snapshot primitive used by the Inspector's native models.
//!
//! This is intentionally narrower than `dsh-client-store`: model rows contain
//! non-serializable native object handles and subscriptions must stay synchronous,
//! exactly as the browser object's bare `ObservableSnapshot` contract requires.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

type Listeners = Arc<Mutex<HashMap<usize, Arc<dyn Fn() + Send + Sync>>>>;

fn notify(listeners: &Listeners) {
    let callbacks: Vec<Arc<dyn Fn() + Send + Sync>> = listeners
        .lock()
        .expect("snapshot listeners poisoned")
        .values()
        .cloned()
        .collect();
    for callback in callbacks {
        callback();
    }
}

/// Identity-stable observable value with synchronous invalidation.
pub struct ObservableValue<T> {
    value: Arc<RwLock<T>>,
    listeners: Listeners,
    next: Arc<AtomicUsize>,
}

impl<T> Clone for ObservableValue<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            listeners: self.listeners.clone(),
            next: self.next.clone(),
        }
    }
}

impl<T> ObservableValue<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next: Arc::new(AtomicUsize::new(1)),
        }
    }
}

impl<T: Clone> ObservableValue<T> {
    pub fn get(&self) -> T {
        self.value.read().expect("snapshot value poisoned").clone()
    }

    pub fn set(&self, next: T) {
        *self.value.write().expect("snapshot value poisoned") = next;
        notify(&self.listeners);
    }

    pub fn update(&self, mutator: impl FnOnce(&mut T)) {
        mutator(&mut self.value.write().expect("snapshot value poisoned"));
        notify(&self.listeners);
    }

    /// Subscribe to invalidation. Dropping the returned guard unsubscribes.
    pub fn subscribe(&self, listener: impl Fn() + Send + Sync + 'static) -> ObservableSubscription {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .insert(id, Arc::new(listener));
        ObservableSubscription {
            id,
            listeners: self.listeners.clone(),
        }
    }
}

/// RAII subscription disposer. This matches the browser disposer contract while
/// making accidental loss of the disposer explicit in Rust ownership.
pub struct ObservableSubscription {
    id: usize,
    listeners: Listeners,
}

impl Drop for ObservableSubscription {
    fn drop(&mut self) {
        self.listeners
            .lock()
            .expect("snapshot listeners poisoned")
            .remove(&self.id);
    }
}

impl std::fmt::Debug for ObservableSubscription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObservableSubscription")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn invalidates_synchronously_and_disposes() {
        let value = ObservableValue::new(1);
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let subscription = value.subscribe(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        value.set(2);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(subscription);
        value.set(3);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(value.get(), 3);
    }
}
