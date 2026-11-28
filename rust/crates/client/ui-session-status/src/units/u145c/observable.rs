use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::{Rc, Weak};

/// Bare observable contract used by the object layer. Unlike a GUI entity it
/// has no thread or executor requirement; the original browser sources are
/// single-threaded, so this implementation deliberately uses `Rc`/`RefCell`.
pub trait Observable<T> {
    fn snapshot(&self) -> T;
    fn subscribe(&self, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()>;
}

/// Listener bag that removes dead weak references as part of notification.
pub fn notify_listeners(listeners: &RefCell<Vec<Weak<dyn Fn()>>>, failure_context: &'static str) {
    let mut retained = Vec::new();
    let callbacks = listeners.borrow().clone();
    for weak in callbacks {
        if let Some(listener) = weak.upgrade() {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
            if let Err(payload) = result {
                let message = payload
                    .downcast_ref::<&str>()
                    .map(|value| (*value).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_owned());
                dsh_prelude::tracing::error!(%message, "{failure_context}: listener failed");
            }
            retained.push(Rc::downgrade(&listener));
        }
    }
    *listeners.borrow_mut() = retained;
}

type ListenerSet = Rc<RefCell<Vec<Weak<dyn Fn()>>>>;

/// Identity-stable synchronous snapshot store. The snapshot reference is
/// replaced only by an explicit commit and subscribers are notified after that
/// commit, matching the client/store engine's `flush: 'sync'` behavior.
pub struct SnapshotStore<T> {
    value: Rc<RefCell<T>>,
    listeners: ListenerSet,
    notify: bool,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            value: Rc::clone(&self.value),
            listeners: Rc::clone(&self.listeners),
            notify: self.notify,
        }
    }
}

impl<T> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            value: Rc::new(RefCell::new(value)),
            listeners: Rc::new(RefCell::new(Vec::new())),
            notify: true,
        }
    }

    pub fn set(&self, value: T) {
        *self.value.borrow_mut() = value;
        if self.notify {
            notify_listeners(&self.listeners, "[snapshot-store]");
        }
    }

    pub fn update(&self, update: impl FnOnce(&mut T)) {
        update(&mut self.value.borrow_mut());
        if self.notify {
            notify_listeners(&self.listeners, "[snapshot-store]");
        }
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
        self.listeners.borrow_mut().push(Rc::downgrade(&listener));
        let listeners = Rc::clone(&self.listeners);
        let target = Rc::downgrade(&listener);
        Box::new(move || {
            listeners.borrow_mut().retain(|candidate| {
                match (candidate.upgrade(), target.upgrade()) {
                    (Some(candidate), Some(target)) => !Rc::ptr_eq(&candidate, &target),
                    _ => false,
                }
            });
        })
    }
}

/// Remove an exact `Rc` callback from a weak-listener vector.
pub fn unsubscribe(listeners: &ListenerSet, listener: &Rc<dyn Fn()>) {
    listeners.borrow_mut().retain(|candidate| {
        candidate
            .upgrade()
            .is_some_and(|candidate| !Rc::ptr_eq(&candidate, listener))
    });
}

/// A small owned listener set for value types that cannot use SnapshotStore
/// because subscribers need to observe derived publication rather than every
/// internal write.
#[derive(Default)]
pub struct Listeners {
    values: ListenerSet,
}

impl Clone for Listeners {
    fn clone(&self) -> Self {
        Self {
            values: Rc::clone(&self.values),
        }
    }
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
        notify_listeners(&self.values, context);
    }

    pub fn is_empty(&self) -> bool {
        self.values
            .borrow()
            .iter()
            .all(|listener| listener.upgrade().is_none())
    }
}

/// Deduplicating listener-key helper retained for adapters that expose several
/// views over one source.
#[derive(Default)]
pub struct KeyedListeners<K> {
    listeners: RefCell<Vec<(K, Weak<dyn Fn()>)>>,
}

impl<K: Copy + Eq + std::hash::Hash> KeyedListeners<K> {
    pub fn subscribe(&self, key: K, listener: Rc<dyn Fn()>) -> Box<dyn FnOnce()>
    where
        K: 'static,
    {
        self.listeners
            .borrow_mut()
            .push((key, Rc::downgrade(&listener)));
        Box::new(move || {})
    }

    pub fn keys(&self) -> HashSet<K> {
        self.listeners
            .borrow()
            .iter()
            .filter(|(_, listener)| listener.upgrade().is_some())
            .map(|(key, _)| *key)
            .collect()
    }
}
