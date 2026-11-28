//! The Host definition registry as this page last read it.
//!
//! Mirrors `packages/extensions/ui-cordis/src/client/inventory.ts`. Rows are
//! re-read rather than patched because the wire announcements carry no labels;
//! reads are single-flight, and a reset both discards the in-flight answer and
//! frees the slot for a fresh one.
//!
//! The TypeScript original interleaves promise continuations; this port is
//! executor-neutral. The integration layer owns the async port call: it asks
//! [`CordisInventory::begin_refresh`] whether a read may start, drives the RPC,
//! and completes the state machine through [`CordisInventory::settle_read`] or
//! [`CordisInventory::fail_read`] with the issued generation. All ordering,
//! generation-invalidation, removed-set accrual and error-retention semantics
//! are identical to the oracle.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::rc::Rc;

use crate::units::u098a::InventoryRow;

/// Fallback failure text when the read error carries no message, verbatim
/// from the oracle's `error instanceof Error ? ... :` branch.
pub const READ_FAILED_FALLBACK: &str = "reading the cordis inventory failed";

type Listener = Rc<RefCell<dyn FnMut()>>;

/// What the panel reads: the rows, and whether the first read has happened.
#[derive(Debug, Clone, PartialEq)]
pub struct CordisInventorySnapshot {
    pub rows: Vec<InventoryRow>,
    /// Plugins explicitly removed through this page, retained for historical cards.
    pub removed: BTreeSet<String>,
    /// False until a read settles: the panel shows a loading line rather than
    /// an empty state, so "nothing defined yet" is never claimed before it is known.
    pub read: bool,
    /// Last read failure, so the panel can say why it is empty.
    pub error: Option<String>,
}

impl Default for CordisInventorySnapshot {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            removed: BTreeSet::new(),
            read: false,
            error: None,
        }
    }
}

/// Inventory source: an observable of the rows plus the read state machine.
pub struct CordisInventory {
    snapshot: CordisInventorySnapshot,
    listeners: HashMap<usize, Listener>,
    next_listener: usize,
    in_flight: bool,
    /// Bumped by reset; a read whose generation is stale publishes nothing.
    generation: u64,
}

impl Default for CordisInventory {
    fn default() -> Self {
        Self::new()
    }
}

impl CordisInventory {
    pub fn new() -> Self {
        Self {
            snapshot: CordisInventorySnapshot::default(),
            listeners: HashMap::new(),
            next_listener: 0,
            in_flight: false,
            generation: 0,
        }
    }

    pub fn snapshot(&self) -> &CordisInventorySnapshot {
        &self.snapshot
    }

    /// Subscribe to publishes; returns a token usable with [`Self::unsubscribe`].
    pub fn subscribe(&mut self, listener: impl FnMut() + 'static) -> usize {
        let token = self.next_listener;
        self.next_listener += 1;
        self.listeners
            .insert(token, Rc::new(RefCell::new(listener)));
        token
    }

    pub fn unsubscribe(&mut self, token: usize) {
        self.listeners.remove(&token);
    }

    fn publish(&mut self, next: CordisInventorySnapshot) {
        self.snapshot = next;
        // Copy before notifying, mirroring the oracle's `[...listeners]`
        // iteration over a frozen listener set.
        let listeners: Vec<Listener> = self.listeners.values().map(Rc::clone).collect();
        for listener in listeners {
            (listener.borrow_mut())();
        }
    }

    /// Mirror of `refresh()`'s single-flight guard: returns the issued
    /// generation when a read must be started through the port, or `None`
    /// when one is already in flight. The caller completes the read with
    /// [`Self::settle_read`] or [`Self::fail_read`] passing this generation.
    pub fn begin_refresh(&mut self) -> Option<u64> {
        if self.in_flight {
            return None;
        }
        self.in_flight = true;
        Some(self.generation)
    }

    /// Complete a successful read. A generation stale across a reset publishes
    /// nothing and does not free the slot, exactly like the oracle's guards.
    pub fn settle_read(&mut self, generation: u64, rows: Vec<InventoryRow>) {
        if generation != self.generation {
            return;
        }
        self.in_flight = false;
        let mut removed = self.snapshot.removed.clone();
        let live: BTreeSet<&str> = rows.iter().map(|row| row.plugin_id.as_str()).collect();
        for previous in &self.snapshot.rows {
            if !live.contains(previous.plugin_id.as_str()) {
                removed.insert(previous.plugin_id.clone());
            }
        }
        self.publish(CordisInventorySnapshot {
            rows,
            removed,
            read: true,
            error: None,
        });
    }

    /// Complete a failed read. Whatever was shown is kept and the failure is
    /// published as `error`: dropping the rows would turn a transient wire
    /// failure into "nothing is defined".
    ///
    /// `error_message` is `None` when the failure was not an `Error` object in
    /// oracle terms, which publishes the [`READ_FAILED_FALLBACK`] text.
    pub fn fail_read(&mut self, generation: u64, error_message: Option<String>) {
        if generation != self.generation {
            return;
        }
        self.in_flight = false;
        let message = error_message.unwrap_or_else(|| READ_FAILED_FALLBACK.to_owned());
        self.publish(CordisInventorySnapshot {
            rows: self.snapshot.rows.clone(),
            removed: self.snapshot.removed.clone(),
            read: self.snapshot.read,
            error: Some(message),
        });
    }

    /// Record an explicit remove and drop the live row immediately.
    pub fn retire(&mut self, plugin_id: &str) {
        let mut removed = self.snapshot.removed.clone();
        removed.insert(plugin_id.to_owned());
        let rows: Vec<InventoryRow> = self
            .snapshot
            .rows
            .iter()
            .filter(|row| row.plugin_id != plugin_id)
            .cloned()
            .collect();
        self.publish(CordisInventorySnapshot {
            rows,
            removed,
            read: self.snapshot.read,
            error: self.snapshot.error.clone(),
        });
    }

    /// Drop what was read; the next refresh starts from nothing (a reconnect
    /// may be a new host). The generation bump discards any in-flight answer.
    pub fn reset(&mut self) {
        self.generation += 1;
        self.in_flight = false;
        self.publish(CordisInventorySnapshot {
            rows: Vec::new(),
            removed: self.snapshot.removed.clone(),
            read: false,
            error: None,
        });
    }
}
