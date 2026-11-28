use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Bare observable source contract mirrored from the client object layer.
/// Sources are single-threaded and identity-stable.
pub trait Observable<T> {
    fn snapshot(&self) -> T;
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()>;
}

pub type ListenerList = Rc<RefCell<Vec<Weak<dyn Fn()>>>>;

/// Owned listener bag. Throwing/panicking listeners are reported and do not
/// prevent later listeners, matching notifySubscribers in the browser stack.
#[derive(Clone, Default)]
pub struct Listeners {
    values: ListenerList,
}

impl Listeners {
    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
        self.values.borrow_mut().push(Rc::downgrade(&listener));
        let values = Rc::clone(&self.values);
        let target = Rc::downgrade(&listener);
        Box::new(move || {
            values
                .borrow_mut()
                .retain(|candidate| match (candidate.upgrade(), target.upgrade()) {
                    (Some(candidate), Some(target)) => !Rc::ptr_eq(&candidate, &target),
                    _ => false,
                });
        })
    }

    pub fn notify(&self, context: &'static str) {
        let callbacks = self.values.borrow().clone();
        let mut retained = Vec::new();
        for weak in callbacks {
            if let Some(listener) = weak.upgrade() {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener())).is_err() {
                    eprintln!("{context}: listener panicked");
                }
                retained.push(Rc::downgrade(&listener));
            }
        }
        *self.values.borrow_mut() = retained;
    }
}

/// Identity-stable synchronous snapshot store. `set` is the only commit point;
/// notification always follows replacement.
pub struct SnapshotStore<T> {
    value: Rc<RefCell<T>>,
    listeners: Listeners,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            value: Rc::clone(&self.value),
            listeners: self.listeners.clone(),
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Rc::new(RefCell::new(value)),
            listeners: Listeners::default(),
        }
    }

    pub fn set(&self, value: T) {
        *self.value.borrow_mut() = value;
        self.listeners.notify("[ui-session] snapshot");
    }

    pub fn replace_with(&self, update: impl FnOnce(&T) -> T) {
        let next = update(&self.value.borrow());
        self.set(next);
    }

    pub fn with_snapshot<R>(&self, read: impl FnOnce(&T) -> R) -> R {
        read(&self.value.borrow())
    }
}

impl<T: Clone> Observable<T> for SnapshotStore<T> {
    fn snapshot(&self) -> T {
        self.value.borrow().clone()
    }

    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()> {
        self.listeners.subscribe(listener)
    }
}
