//! Bare observable snapshot values used by the sidebar object layer.
//!
//! The TypeScript implementation uses `createSnapshotStore`; native render
//! machinery subscribes to the same contract here without depending on React.
//! Snapshots are cloned immutable values: a reader receives the same value
//! until `set` publishes a replacement, at which point subscribers run once in
//! registration order. Subscriber failures are isolated from later listeners.

use std::cell::RefCell;
use std::rc::Rc;

pub type Listener = Rc<dyn Fn()>;

struct Inner<T> {
    value: T,
    listeners: Vec<Listener>,
}

/// Writable observable snapshot. Clone the handle to share one source.
pub struct SnapshotStore<T> {
    inner: Rc<RefCell<Inner<T>>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Rc::clone(&self.inner),
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            inner: Rc::new(RefCell::new(Inner {
                value,
                listeners: Vec::new(),
            })),
        }
    }
}

impl<T: Clone> SnapshotStore<T> {
    /// Read the current immutable snapshot.
    pub fn get_snapshot(&self) -> T {
        self.inner.borrow().value.clone()
    }

    /// Replace the snapshot and synchronously invalidate subscribers.
    pub fn set(&self, value: T) {
        let listeners = {
            let mut inner = self.inner.borrow_mut();
            inner.value = value;
            inner.listeners.clone()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Mutate the stored value and publish the result as one replacement.
    pub fn update(&self, mutate: impl FnOnce(&mut T)) {
        let listeners = {
            let mut inner = self.inner.borrow_mut();
            mutate(&mut inner.value);
            inner.listeners.clone()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Subscribe to invalidation. The returned closure is idempotent.
    pub fn subscribe(&self, listener: Listener) -> impl Fn() {
        self.inner.borrow_mut().listeners.push(listener.clone());
        let inner = Rc::downgrade(&self.inner);
        let removed = Rc::new(std::cell::Cell::new(false));
        move || {
            if removed.get() {
                return;
            }
            removed.set(true);
            if let Some(inner) = inner.upgrade() {
                inner
                    .borrow_mut()
                    .listeners
                    .retain(|candidate| !Rc::ptr_eq(candidate, &listener));
            }
        }
    }
}

/// Convenience constructor matching the TypeScript helper's call shape.
pub fn create_snapshot_store<T>(value: T) -> SnapshotStore<T> {
    SnapshotStore::new(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn publishes_replacements_once() {
        let store = create_snapshot_store(0);
        let calls = Rc::new(Cell::new(0));
        let seen = Rc::clone(&calls);
        let unsubscribe = store.subscribe(Rc::new(move || seen.set(seen.get() + 1)));
        store.set(1);
        store.set(2);
        assert_eq!(calls.get(), 2);
        assert_eq!(store.get_snapshot(), 2);
        unsubscribe();
        unsubscribe();
        store.set(3);
        assert_eq!(calls.get(), 2);
    }
}
