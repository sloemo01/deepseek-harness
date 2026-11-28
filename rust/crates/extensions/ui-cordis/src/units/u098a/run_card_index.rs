//! Session-local ownership index for Package business views on `cordis_run` cards.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use serde::{Deserialize, Serialize};

use super::events::{
    CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId, SessionId,
};

/// Stable keyed-slot identity of one Package-owned business view.
pub type CordisToolViewKey = String;

/// One successful tool result competing to host a Package business view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRunCardPointer {
    pub key: CordisToolViewKey,
    pub call_id: String,
    pub seq: u64,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct StoreState {
    pointers: HashMap<CordisToolViewKey, CordisRunCardPointer>,
    listeners: Vec<(usize, Listener)>,
    next_listener: usize,
}

/// Per-session observable index consumed by every mounted Run card.
#[derive(Clone, Default)]
pub struct CordisRunCardStore {
    state: Arc<Mutex<StoreState>>,
}

impl CordisRunCardStore {
    pub fn snapshot(&self) -> HashMap<CordisToolViewKey, CordisRunCardPointer> {
        self.state
            .lock()
            .expect("run-card store poisoned")
            .pointers
            .clone()
    }

    /// Subscribe to ownership changes. Dropping the returned guard unsubscribes.
    pub fn subscribe(&self, listener: Listener) -> RunCardSubscription {
        let mut state = self.state.lock().expect("run-card store poisoned");
        let id = state.next_listener;
        state.next_listener += 1;
        state.listeners.push((id, listener));
        RunCardSubscription {
            state: Arc::downgrade(&self.state),
            id,
        }
    }

    /// Publish one successful Run result; only a greater log sequence can replace it.
    pub fn observe(&self, pointer: CordisRunCardPointer) {
        let listeners = {
            let mut state = self.state.lock().expect("run-card store poisoned");
            let current = state.pointers.get(&pointer.key);
            if current.is_some_and(|current| current.seq >= pointer.seq) {
                return;
            }
            state.pointers.insert(pointer.key.clone(), pointer);
            state
                .listeners
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }
}

/// Ownership of one store subscription.
pub struct RunCardSubscription {
    state: Weak<Mutex<StoreState>>,
    id: usize,
}

impl Drop for RunCardSubscription {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .expect("run-card store poisoned")
                .listeners
                .retain(|(id, _)| *id != self.id);
        }
    }
}

/// Page-lifetime registry that gives all cards of one session the same Store.
#[derive(Default)]
pub struct CordisRunCardRegistry {
    sessions: Mutex<HashMap<SessionId, CordisRunCardStore>>,
}

impl CordisRunCardRegistry {
    /// Return the persistent page-local Store for a session.
    pub fn for_session(&self, session_id: &SessionId) -> CordisRunCardStore {
        self.sessions
            .lock()
            .expect("run-card registry poisoned")
            .entry(session_id.clone())
            .or_default()
            .clone()
    }
}

/// Build the Package business-view key shared by registrations and Run cards.
pub fn cordis_tool_view_key(
    plugin_id: &CordisDynamicPluginId,
    package_id: &CordisDynamicPackageId,
) -> CordisToolViewKey {
    format!("{plugin_id}.{package_id}")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn keeps_the_greatest_session_log_sequence() {
        let registry = CordisRunCardRegistry::default();
        let store = registry.for_session(&SessionId::new("session-1"));
        let changed = Arc::new(AtomicUsize::new(0));
        let count = changed.clone();
        let _subscription = store.subscribe(Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        let key = cordis_tool_view_key(&"clock-1".into(), &"pkg-1".into());
        store.observe(CordisRunCardPointer {
            key: key.clone(),
            call_id: "new".to_owned(),
            seq: 20,
            plugin_run_id: "run-1".into(),
        });
        store.observe(CordisRunCardPointer {
            key: key.clone(),
            call_id: "old".to_owned(),
            seq: 10,
            plugin_run_id: "run-0".into(),
        });
        assert_eq!(
            store
                .snapshot()
                .get(&key)
                .map(|pointer| pointer.call_id.as_str()),
            Some("new")
        );
        assert_eq!(changed.load(Ordering::SeqCst), 1);
    }
}
