//! Adapter from the real client Session catalog to viewer membership checks.

use std::sync::Arc;

use dsh_api_session_controller::units::u003::ClientSessions;

use super::viewer_session::{SessionListSnapshot, SessionListSource};

/// Viewer Session-list membership source backed directly by `ctx.sessions`.
/// Snapshots and invalidation share the catalog's exact ordering/lifecycle;
/// this adapter only narrows rows to membership ids.
pub struct ControllerSessionListSource {
    sessions: Arc<ClientSessions>,
}

impl ControllerSessionListSource {
    pub fn new(sessions: Arc<ClientSessions>) -> Self {
        Self { sessions }
    }
}

impl SessionListSource for ControllerSessionListSource {
    fn snapshot(&self) -> SessionListSnapshot {
        SessionListSnapshot {
            by_id: self
                .sessions
                .list_snapshot()
                .ids
                .iter()
                .map(ToString::to_string)
                .collect(),
        }
    }

    fn subscribe(
        &self,
        listener: Arc<dyn Fn() + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send + Sync> {
        let unsubscribe = self.sessions.subscribe_list(listener);
        Box::new(move || unsubscribe())
    }
}
