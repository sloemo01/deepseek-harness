//! Session-scoped fold state store for the subagents section.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

/// The fold of one Session's subagents list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubagentsSectionState {
    /// Whether the list shows every row instead of holding back rows past its limit.
    pub unfolded: bool,
}

/// Store declaration returned by `createSubagentsSectionStore`. Registration
/// scope ownership is explicit: every call to [`SubagentsSectionStoreHandle::create`]
/// creates an independent Session-scoped live store with the same declaration.
#[derive(Clone, Default)]
pub struct SubagentsSectionStoreHandle;

/// Construct the subagents section store declaration (`defineStore`).
pub fn create_subagents_section_store() -> SubagentsSectionStoreHandle {
    SubagentsSectionStoreHandle
}

impl SubagentsSectionStoreHandle {
    pub fn initial_state(&self) -> SubagentsSectionState {
        SubagentsSectionState { unfolded: false }
    }

    /// Create one exclusive live store for a retained Session scope.
    pub fn create(&self) -> SubagentsSectionStore {
        SubagentsSectionStore {
            state: Arc::new(RwLock::new(self.initial_state())),
            listeners: Arc::new(Mutex::new(HashMap::new())),
            next_listener: AtomicUsize::new(0),
        }
    }
}

type Listeners = Mutex<HashMap<usize, Arc<dyn Fn() + Send + Sync>>>;

/// Live store instance. Reads are immutable snapshots; writes go through the
/// complete declared action set, mirroring `props.actions.unfoldedSet`.
pub struct SubagentsSectionStore {
    state: Arc<RwLock<SubagentsSectionState>>,
    listeners: Arc<Listeners>,
    next_listener: AtomicUsize,
}

impl SubagentsSectionStore {
    pub fn snapshot(&self) -> SubagentsSectionState {
        *self.state.read().expect("subagents store poisoned")
    }

    /// `actions.unfoldedSet(unfolded)`.
    pub fn unfolded_set(&self, unfolded: bool) {
        {
            let mut state = self.state.write().expect("subagents store poisoned");
            state.unfolded = unfolded;
        }
        self.notify();
    }

    /// Dynamic action invocation used by the native slot bridge. Unknown action
    /// names fail loudly as registration/version mismatches.
    pub fn invoke(&self, action: &str, unfolded: bool) -> Result<(), String> {
        match action {
            "unfoldedSet" => {
                self.unfolded_set(unfolded);
                Ok(())
            }
            _ => Err(format!("unknown store action: {action}")),
        }
    }

    pub fn subscribe(
        &self,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> impl Fn() + Send + Sync {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .expect("subagents store listeners poisoned")
            .insert(id, Arc::new(listener));
        let listeners = self.listeners.clone();
        move || {
            listeners
                .lock()
                .expect("subagents store listeners poisoned")
                .remove(&id);
        }
    }

    fn notify(&self) {
        let callbacks: Vec<Arc<dyn Fn() + Send + Sync>> = self
            .listeners
            .lock()
            .expect("subagents store listeners poisoned")
            .values()
            .cloned()
            .collect();
        for listener in callbacks {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn declaration_creates_independent_folded_stores() {
        let handle = create_subagents_section_store();
        let one = handle.create();
        let two = handle.create();
        assert_eq!(one.snapshot(), SubagentsSectionState { unfolded: false });
        assert_eq!(two.snapshot(), SubagentsSectionState { unfolded: false });
        one.unfolded_set(true);
        assert!(one.snapshot().unfolded);
        assert!(!two.snapshot().unfolded);
    }

    #[test]
    fn action_write_notifies_and_unsubscribes() {
        let store = create_subagents_section_store().create();
        let notifications = Arc::new(AtomicUsize::new(0));
        let count = notifications.clone();
        let unsubscribe = store.subscribe(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        store.invoke("unfoldedSet", true).expect("known action");
        assert_eq!(notifications.load(Ordering::Relaxed), 1);
        unsubscribe();
        store.unfolded_set(false);
        assert_eq!(notifications.load(Ordering::Relaxed), 1);
        assert!(store.invoke("other", true).is_err());
    }
}
