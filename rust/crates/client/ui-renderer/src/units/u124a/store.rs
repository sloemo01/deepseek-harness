use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Bare observable snapshot source used by renderer bindings.
pub trait Observable<T> {
    fn snapshot(&self) -> T;
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()>;
}

/// Synchronous, identity-stable snapshot store. Publication happens only at
/// the commit point in `set`; listener failure does not block later listeners.
pub struct SnapshotStore<T> {
    value: Rc<RefCell<T>>,
    listeners: Rc<RefCell<Vec<Weak<dyn Fn()>>>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            value: Rc::clone(&self.value),
            listeners: Rc::clone(&self.listeners),
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Rc::new(RefCell::new(value)),
            listeners: Rc::new(RefCell::new(Vec::new())),
        }
    }

    pub fn set(&self, value: T) {
        *self.value.borrow_mut() = value;
        self.notify();
    }

    pub fn replace(&self, update: impl FnOnce(&T) -> T) {
        let next = update(&self.value.borrow());
        self.set(next);
    }

    pub fn with_snapshot<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        read(&self.value.borrow())
    }

    fn notify(&self) {
        let mut retained = Vec::new();
        for weak in self.listeners.borrow().iter() {
            if let Some(listener) = weak.upgrade() {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener())).is_err() {
                    eprintln!("[ui-renderer] snapshot listener panicked");
                }
                retained.push(Rc::downgrade(&listener));
            }
        }
        *self.listeners.borrow_mut() = retained;
    }
}

impl<T: Clone> Observable<T> for SnapshotStore<T> {
    fn snapshot(&self) -> T {
        self.value.borrow().clone()
    }

    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
        self.listeners.borrow_mut().push(Rc::downgrade(&listener));
        let listeners = Rc::clone(&self.listeners);
        let target = Rc::downgrade(&listener);
        Box::new(move || {
            listeners
                .borrow_mut()
                .retain(|weak| match (weak.upgrade(), target.upgrade()) {
                    (Some(candidate), Some(target)) => !Rc::ptr_eq(&candidate, &target),
                    _ => false,
                });
        })
    }
}
