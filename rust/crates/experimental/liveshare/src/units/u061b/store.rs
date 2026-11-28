//! Small observable snapshot store matching `dsh-client-store` semantics.
use std::{
    collections::HashMap,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};
struct Shared<T> {
    value: RwLock<T>,
    listeners: RwLock<HashMap<u64, Arc<dyn Fn() + Send + Sync>>>,
    next: AtomicU64,
}
pub struct SnapshotStore<T> {
    shared: Arc<Shared<T>>,
}
impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}
impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            shared: Arc::new(Shared {
                value: RwLock::new(value),
                listeners: RwLock::new(HashMap::new()),
                next: AtomicU64::new(1),
            }),
        }
    }
    pub fn get_snapshot(&self) -> T
    where
        T: Clone,
    {
        self.shared
            .value
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
    pub fn set(&self, next: T) {
        let listeners = {
            *self.shared.value.write().unwrap_or_else(|p| p.into_inner()) = next;
            self.shared
                .listeners
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .values()
                .cloned()
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener()
        }
    }
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> StoreSubscription<T> {
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        self.shared
            .listeners
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, listener);
        StoreSubscription {
            shared: self.shared.clone(),
            id,
        }
    }
}
pub struct StoreSubscription<T> {
    shared: Arc<Shared<T>>,
    id: u64,
}
impl<T> Drop for StoreSubscription<T> {
    fn drop(&mut self) {
        self.shared
            .listeners
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.id);
    }
}
