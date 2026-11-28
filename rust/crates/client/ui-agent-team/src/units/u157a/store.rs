//! Snapshot-store facade and the per-Session shared-task fold store.
//!
//! This is the native counterpart of the subset of `dsh-client-store` used by
//! `team-board-store.ts` and `mount.ts`: snapshots are reference-stable until
//! `set`, listeners flush synchronously in subscription order, and dropping the
//! returned subscription disposer unregisters the listener.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Disposer returned by every registration.
pub type Subscription = Box<dyn FnOnce()>;
type Listener = Rc<dyn Fn()>;

struct Inner<T> {
    state: RefCell<Rc<T>>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next: Cell<u64>,
}

/// Observable single-value store shared by controllers and views.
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

    /// The current snapshot (`getSnapshot`; same `Rc` until a write).
    pub fn snapshot(&self) -> Rc<T> {
        self.inner.state.borrow().clone()
    }

    /// Replace the snapshot and synchronously notify listeners.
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

    /// Patch a clone of the current snapshot.
    pub fn update(&self, patch: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        let mut next = (*self.snapshot()).clone();
        patch(&mut next);
        self.set(next);
    }

    /// Listen for changes.
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        let id = self.inner.next.get();
        self.inner.next.set(id + 1);
        self.inner.listeners.borrow_mut().push((id, listener));
        let weak = Rc::downgrade(&self.inner);
        Box::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner
                    .listeners
                    .borrow_mut()
                    .retain(|(other, _)| *other != id);
            }
        })
    }
}

/// The fold of one Session's shared tasks list (`TeamBoardState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TeamBoardState {
    /// Whether the list shows every task instead of holding back tasks past its limit.
    pub unfolded: bool,
}

/// Declared exclusive store, one instance per retained Session scope.
#[derive(Clone)]
pub struct TeamBoardStore {
    state: SnapshotStore<TeamBoardState>,
}

impl Default for TeamBoardStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TeamBoardStore {
    /// `defineStore({ init: () => ({ unfolded: false }) })`.
    pub fn new() -> Self {
        Self {
            state: SnapshotStore::new(TeamBoardState { unfolded: false }),
        }
    }

    pub fn snapshot(&self) -> TeamBoardState {
        *self.state.snapshot()
    }

    /// `actions.unfoldedSet(unfolded)`.
    pub fn unfolded_set(&self, unfolded: bool) {
        self.state.update(|draft| draft.unfolded = unfolded);
    }

    pub fn subscribe(&self, listener: Listener) -> Subscription {
        self.state.subscribe(listener)
    }

    pub fn observable(&self) -> SnapshotStore<TeamBoardState> {
        self.state.clone()
    }
}

/// Observable disable-confirmation request created once in the shell overlay scope.
pub type TeamDisableRequestStore = SnapshotStore<Option<super::types::TeamDisableRequest>>;

/// `createSnapshotStore<TeamDisableRequest | null>(null)`.
pub fn create_disable_request_store() -> TeamDisableRequestStore {
    SnapshotStore::new(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn fold_store_writes_through_declared_action() {
        let store = TeamBoardStore::new();
        assert!(!store.snapshot().unfolded);
        store.unfolded_set(true);
        assert!(store.snapshot().unfolded);
    }

    #[test]
    fn snapshots_are_stable_and_subscribers_flush_in_order() {
        let store = SnapshotStore::new(0);
        let first = store.snapshot();
        assert!(Rc::ptr_eq(&first, &store.snapshot()));
        let calls = Rc::new(RefCell::new(Vec::new()));
        let c = calls.clone();
        let _keep = store.subscribe(Rc::new(move || c.borrow_mut().push(1)));
        let c = calls.clone();
        let dispose = store.subscribe(Rc::new(move || c.borrow_mut().push(2)));
        store.set(1);
        dispose();
        store.set(2);
        assert_eq!(*calls.borrow(), vec![1, 2, 1]);
    }
}
