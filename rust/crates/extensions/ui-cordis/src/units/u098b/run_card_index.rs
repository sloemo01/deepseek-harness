//! Session-local ownership index for Package business views on `cordis_run` cards.
//!
//! Mirrors `packages/extensions/ui-cordis/src/client/run-card-index.ts`: one
//! successful tool result competes to host a Package business view per
//! `pluginId.packageId` key, and only a greater log sequence can replace the
//! incumbent. The page-lifetime registry gives all cards of one session the
//! same store.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Stable keyed-slot identity of one Package-owned business view,
/// formatted as `{pluginId}.{packageId}`.
pub type CordisToolViewKey = String;

/// One successful tool result competing to host a Package business view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CordisRunCardPointer {
    pub key: CordisToolViewKey,
    pub call_id: String,
    pub seq: u64,
    pub plugin_run_id: String,
}

type Listener = Rc<RefCell<dyn FnMut()>>;

/// Per-session observable index consumed by every mounted Run card.
pub struct CordisRunCardStore {
    pointers: HashMap<CordisToolViewKey, CordisRunCardPointer>,
    listeners: HashMap<usize, Listener>,
    next_listener: usize,
}

impl CordisRunCardStore {
    fn new() -> Self {
        Self {
            pointers: HashMap::new(),
            listeners: HashMap::new(),
            next_listener: 0,
        }
    }

    /// Frozen read of the current owners, mirroring the oracle's cached snapshot.
    pub fn snapshot(&self) -> HashMap<CordisToolViewKey, CordisRunCardPointer> {
        self.pointers.clone()
    }

    pub fn get(&self, key: &str) -> Option<&CordisRunCardPointer> {
        self.pointers.get(key)
    }

    /// Subscribe to ownership changes; returns a token for [`Self::unsubscribe`].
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

    /// Publish one successful Run result; only a greater log sequence can
    /// replace the incumbent. An equal sequence is a replay and is ignored.
    pub fn observe(&mut self, pointer: CordisRunCardPointer) {
        if let Some(current) = self.pointers.get(&pointer.key) {
            if current.seq >= pointer.seq {
                return;
            }
        }
        self.pointers.insert(pointer.key.clone(), pointer);
        // Copy before notifying, mirroring the oracle's `[...listeners]`.
        let listeners: Vec<Listener> = self.listeners.values().map(Rc::clone).collect();
        for listener in listeners {
            (listener.borrow_mut())();
        }
    }
}

/// Page-lifetime registry that gives all cards of one session the same store.
#[derive(Default)]
pub struct CordisRunCardRegistry {
    sessions: HashMap<String, Rc<RefCell<CordisRunCardStore>>>,
}

impl CordisRunCardRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the persistent page-local store for a session, creating it on
    /// first use.
    pub fn for_session(&mut self, session_id: &str) -> Rc<RefCell<CordisRunCardStore>> {
        self.sessions
            .entry(session_id.to_owned())
            .or_insert_with(|| Rc::new(RefCell::new(CordisRunCardStore::new())))
            .clone()
    }
}

/// Build the Package business-view key shared by registrations and Run cards.
pub fn cordis_tool_view_key(plugin_id: &str, package_id: &str) -> CordisToolViewKey {
    format!("{plugin_id}.{package_id}")
}
