//! Minimal observable snapshot store matching the client-store contract used by terminal models.

use dsh_prelude::tokio::sync::Notify;
use std::sync::{Arc, Mutex};

/// Observable immutable state. Listeners can wait for changes; snapshots are always cloned at the boundary.
pub struct SnapshotStore<T> {
    value: Mutex<T>,
    changed: Notify,
}

impl<T: Clone> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Mutex::new(value),
            changed: Notify::new(),
        }
    }

    pub fn get_snapshot(&self) -> T {
        self.value.lock().expect("snapshot store poisoned").clone()
    }

    pub fn set(&self, value: T) {
        *self.value.lock().expect("snapshot store poisoned") = value;
        self.changed.notify_waiters();
    }

    pub async fn wait_changed(&self) {
        self.changed.notified().await;
    }
}

impl<T: Clone> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self::new(self.get_snapshot())
    }
}

pub type SharedSnapshotStore<T> = Arc<SnapshotStore<T>>;
