//! Single-threaded observable cell: the deliberately different companion to
//! the canonical [`crate::units::u139b`] snapshot engine.
//!
//! The canonical engine ports zustand/immer semantics with thread-safe,
//! JSON-serializable state (`T: Clone + Serialize + DeserializeOwned + Send +
//! Sync`). Native UI-thread feature state violates those bounds by design:
//! GPUI controllers intern shared immutable payloads in `Rc` and keep
//! non-serializable view facts that are never persisted. Feature crates must
//! not re-implement ad-hoc cells to escape the engine's bounds, so this
//! primitive owns that narrow contract here, beside the engine:
//!
//! - one single-threaded `Rc<RefCell<..>>` cell, neither `Send` nor `Sync`;
//! - the snapshot keeps reference identity until `set` replaces it, matching
//!   the web client's `useSyncExternalStore` contract;
//! - replacement notifies subscribers synchronously in subscription order.
//!
//! Anything needing persistence, cross-thread access, or engine actions uses
//! the canonical store instead.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

type Listener = Rc<dyn Fn()>;

struct Cell<T> {
    value: T,
    listeners: BTreeMap<u64, Listener>,
    next_id: u64,
}

/// Bare observable source with stable snapshot identity between changes.
pub struct SnapshotStore<T> {
    cell: Rc<RefCell<Cell<T>>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            cell: Rc::clone(&self.cell),
        }
    }
}

impl<T: Clone + 'static> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            cell: Rc::new(RefCell::new(Cell {
                value,
                listeners: BTreeMap::new(),
                next_id: 0,
            })),
        }
    }

    /// The current snapshot; identical references until the next `set`.
    pub fn get(&self) -> T {
        self.cell.borrow().value.clone()
    }

    /// Replace the snapshot and notify every subscriber in subscription order.
    pub fn set(&self, value: T) {
        let listeners: Vec<Listener> = {
            let mut cell = self.cell.borrow_mut();
            cell.value = value;
            cell.listeners.values().cloned().collect()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Subscribe to replacements; the returned closure unsubscribes when dropped.
    pub fn subscribe(&self, listener: Listener) -> impl FnOnce() + use<T> {
        let id = {
            let mut cell = self.cell.borrow_mut();
            let id = cell.next_id;
            cell.next_id += 1;
            cell.listeners.insert(id, listener);
            id
        };
        let cell = Rc::clone(&self.cell);
        move || {
            cell.borrow_mut().listeners.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell as StdCell;

    #[test]
    fn snapshot_identity_holds_until_set() {
        let store = SnapshotStore::new(Rc::new(vec![1, 2, 3]));
        let first = store.get();
        let again = store.get();
        assert!(Rc::ptr_eq(&first, &again));
        store.set(Rc::new(vec![4]));
        let replaced = store.get();
        assert!(!Rc::ptr_eq(&first, &replaced));
    }

    #[test]
    fn subscribers_fire_in_order_and_unsubscribe() {
        let store = SnapshotStore::new(0u32);
        let log = Rc::new(RefCell::new(Vec::new()));
        let first = {
            let log = Rc::clone(&log);
            store.subscribe(Rc::new(move || log.borrow_mut().push(1u32)))
        };
        let second = {
            let log = Rc::clone(&log);
            store.subscribe(Rc::new(move || log.borrow_mut().push(2u32)))
        };
        let _keep_second = second;
        store.set(1);
        first();
        store.set(2);
        assert_eq!(*log.borrow(), vec![1, 2, 2]);
    }

    #[test]
    fn reentrant_listener_read_does_not_deadlock() {
        let store = SnapshotStore::new(0u32);
        let observed = Rc::new(StdCell::new(0u32));
        let listener_store = store.clone();
        let observed_sink = Rc::clone(&observed);
        let _unsubscribe = store.subscribe(Rc::new(move || {
            observed_sink.set(listener_store.get());
        }));
        store.set(7);
        assert_eq!(observed.get(), 7);
    }
}
