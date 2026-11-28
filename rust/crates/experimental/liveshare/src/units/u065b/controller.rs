//! Host-side LiveShare lookup adapters over the core live-Session store.

use dsh_core_session::SessionId;
use dsh_core_session::units::u023a::SessionStore;
use dsh_prelude::serde_json::Value;

use super::tunnel_supervision::{SessionHandle, SessionLookup, SessionTitleLookup};

/// Live-Session lookup used by tunnel title reconciliation. Cold Sessions are
/// absent, exactly like an object-registry `sessions.get(id)` miss.
#[derive(Clone)]
pub struct CoreSessionLookup {
    sessions: SessionStore,
}

impl CoreSessionLookup {
    pub fn new(sessions: SessionStore) -> Self {
        Self { sessions }
    }
}

impl SessionLookup for CoreSessionLookup {
    fn get(&self, session_id: &str) -> Option<SessionHandle> {
        self.sessions
            .get(&SessionId::from(session_id.to_owned()))
            .map(|session| SessionHandle {
                id: session.id().to_string(),
            })
    }
}

/// Last-wins `session/title` lookup over exactly the live object returned by
/// the core store; no cold log is opened for title reconciliation.
#[derive(Clone)]
pub struct CoreSessionTitleLookup {
    sessions: SessionStore,
}

impl CoreSessionTitleLookup {
    pub fn new(sessions: SessionStore) -> Self {
        Self { sessions }
    }
}

impl SessionTitleLookup for CoreSessionTitleLookup {
    fn title(&self, session: &SessionHandle) -> Option<String> {
        let session = self.sessions.get(&SessionId::from(session.id.clone()))?;
        session.events().iter().rev().find_map(|event| {
            if event.kind != "session/title" {
                return None;
            }
            event
                .data
                .get("title")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
    }
}
