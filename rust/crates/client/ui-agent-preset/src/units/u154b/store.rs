//! Snapshot store facade (`dsh-client-store` `createSnapshotStore`, sync flush).
//!
//! `snapshot()` returns the same `Rc` until the next `set`, so consumers can
//! compare identities exactly like `getSnapshot()` references; every `set`
//! notifies subscribers synchronously in subscription order.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Disposer returned by every registration; dropping it does NOT unsubscribe.
pub type Subscription = Box<dyn FnOnce()>;

type Listener = Rc<dyn Fn()>;

struct Inner<T> {
    state: RefCell<Rc<T>>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next: Cell<u64>,
}

/// Observable single-value store shared by a controller and its views.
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
    /// A store opened on `init`.
    pub fn new(init: T) -> Self {
        Self {
            inner: Rc::new(Inner {
                state: RefCell::new(Rc::new(init)),
                listeners: RefCell::new(Vec::new()),
                next: Cell::new(0),
            }),
        }
    }

    /// The current snapshot.
    pub fn snapshot(&self) -> Rc<T> {
        self.inner.state.borrow().clone()
    }

    /// Replace the snapshot and notify.
    pub fn set(&self, next: T) {
        *self.inner.state.borrow_mut() = Rc::new(next);
        let listeners: Vec<Listener> = self
            .inner
            .listeners
            .borrow()
            .iter()
            .map(|(_, l)| l.clone())
            .collect();
        for listener in listeners {
            listener();
        }
    }

    /// Patch a clone of the current snapshot (`{ ...snapshot, ...patch }`).
    pub fn update(&self, patch: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        let mut next = (*self.snapshot()).clone();
        patch(&mut next);
        self.set(next);
    }

    /// Listen for changes.
    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        let id = self.inner.next.get();
        self.inner.next.set(id + 1);
        self.inner.listeners.borrow_mut().push((id, listener));
        let weak = Rc::downgrade(&self.inner);
        Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.listeners.borrow_mut().retain(|(i, _)| *i != id);
            }
        })
    }
}

/// A live value with change notification (config forms, Developer tools).
pub trait Observable<T> {
    /// Current value.
    fn get(&self) -> T;
    /// Listen for changes.
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription;
}

impl<T: Clone + 'static> Observable<T> for SnapshotStore<T> {
    fn get(&self) -> T {
        (*self.snapshot()).clone()
    }
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Subscription {
        SnapshotStore::subscribe(self, listener)
    }
}

/// One-shot completion several waiters can await (`Promise.withResolvers<void>`).
pub(crate) mod completion {
    use dsh_ui_prelude::futures::channel::oneshot;
    use dsh_ui_prelude::futures::future::{FutureExt, Shared};

    /// Awaitable side, cloneable.
    pub type Waiter = Shared<oneshot::Receiver<()>>;

    /// Create a resolver and its waiter.
    pub fn new() -> (oneshot::Sender<()>, Waiter) {
        let (tx, rx) = oneshot::channel();
        (tx, rx.shared())
    }
}
