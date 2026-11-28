//! Local snapshot-store facade.
//!
//! CROSS-LANE FACADE: the oracle reads `createSnapshotStore` from
//! `@deepseek-ai/dsh-client-store`, whose Rust port (`crates/client/store`,
//! unit u139b) is owned by another lane and still a placeholder. This is the
//! narrow slice this unit needs: a single-threaded observable cell whose
//! snapshot keeps identity until `set` replaces it, matching the web client's
//! uSES contract. Integrators should re-point these uses at the real store
//! crate once it lands; nothing here widens beyond that contract.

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
