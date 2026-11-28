//! Synchronous snapshot store facade (`createSnapshotStore`) used by the menu registrations.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Registration cleanup. Calling it unsubscribes; dropping it without calling does nothing.
pub type Disposer = Box<dyn FnOnce()>;

type Listener = Rc<dyn Fn()>;

struct Inner<T> {
    state: RefCell<Rc<T>>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next: Cell<u64>,
}

/// Observable value with stable snapshot identity between changes.
pub struct SnapshotStore<T> {
    inner: Rc<Inner<T>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<T: 'static> SnapshotStore<T> {
    pub fn new(init: T) -> Self {
        Self {
            inner: Rc::new(Inner {
                state: RefCell::new(Rc::new(init)),
                listeners: RefCell::new(Vec::new()),
                next: Cell::new(0),
            }),
        }
    }

    /// The current snapshot; the returned `Rc` is unchanged until the next `set`.
    pub fn snapshot(&self) -> Rc<T> {
        self.inner.state.borrow().clone()
    }

    /// Replace the snapshot and synchronously notify subscribers in subscription order.
    pub fn set(&self, next: T) {
        *self.inner.state.borrow_mut() = Rc::new(next);
        let listeners: Vec<Listener> = self
            .inner
            .listeners
            .borrow()
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect();
        for listener in listeners {
            listener();
        }
    }

    pub fn subscribe(&self, listener: Listener) -> Disposer {
        let id = self.inner.next.get();
        self.inner.next.set(id + 1);
        self.inner.listeners.borrow_mut().push((id, listener));
        let weak = Rc::downgrade(&self.inner);
        Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner
                    .listeners
                    .borrow_mut()
                    .retain(|(stored, _)| *stored != id);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_keep_identity_until_set_and_notify_synchronously() {
        let store = SnapshotStore::new(false);
        let first = store.snapshot();
        assert!(Rc::ptr_eq(&first, &store.snapshot()));
        let notifications = Rc::new(Cell::new(0));
        let listener = notifications.clone();
        let _subscription = store.subscribe(Rc::new(move || {
            listener.set(listener.get() + 1);
        }));
        store.set(true);
        assert!(*store.snapshot());
        assert_eq!(notifications.get(), 1);
        assert!(!Rc::ptr_eq(&first, &store.snapshot()));
    }
}
