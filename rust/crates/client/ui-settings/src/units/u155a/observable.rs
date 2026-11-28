use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

pub type Listener = Rc<dyn Fn()>;

/// Releases one registration on drop.
#[must_use = "dropping this handle immediately disposes the registration"]
pub struct Subscription(Option<Box<dyn FnOnce()>>);

impl Subscription {
    /// Wrap a one-shot unsubscribe function.
    pub fn new(unsubscribe: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(unsubscribe)))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.0.take() {
            unsubscribe();
        }
    }
}

struct Observers {
    next_id: Cell<u64>,
    listeners: RefCell<BTreeMap<u64, Listener>>,
}

pub(crate) struct SnapshotStore<T> {
    value: RefCell<Rc<T>>,
    observers: Rc<Observers>,
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: RefCell::new(Rc::new(value)),
            observers: Rc::new(Observers {
                next_id: Cell::new(0),
                listeners: RefCell::new(BTreeMap::new()),
            }),
        }
    }

    pub fn read(&self) -> Rc<T> {
        self.value.borrow().clone()
    }

    pub fn subscribe(&self, listener: Listener) -> Subscription {
        let id = self.observers.next_id.get();
        self.observers.next_id.set(id + 1);
        self.observers.listeners.borrow_mut().insert(id, listener);
        let observers = Rc::downgrade(&self.observers);
        Subscription::new(move || {
            if let Some(observers) = observers.upgrade() {
                observers.listeners.borrow_mut().remove(&id);
            }
        })
    }

    pub fn publish(&self, value: T) {
        self.value.replace(Rc::new(value));
        let ids: Vec<_> = self.observers.listeners.borrow().keys().copied().collect();
        for id in ids {
            let listener = self.observers.listeners.borrow().get(&id).cloned();
            if let Some(listener) = listener
                && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener())).is_err()
            {
                dsh_prelude::tracing::error!("settings snapshot listener panicked");
            }
        }
    }
}
