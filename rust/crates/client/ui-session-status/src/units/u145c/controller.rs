//! Adapter from core live-Session observation to the host reading-state service.

use std::sync::Arc;

use dsh_core_session::units::u023a::LiveSession;
use dsh_prelude::serde_json::Value;

use super::service::SessionStatusService;

/// Live `turn/end` forwarder owned by the host integration. Observation starts
/// at attachment time only, so restored or replayed history is not republished;
/// dropping the connector unregisters the exact observer registration.
pub struct CoreSessionStatusConnector {
    session: LiveSession,
    observer_id: u64,
}

impl CoreSessionStatusConnector {
    pub fn attach(service: SessionStatusService, session: LiveSession) -> Self {
        let session_id = session.id().to_string();
        let observer_id = session.observe(Arc::new(move |event| {
            if event.kind != "turn/end" {
                return;
            }
            let Some(turn) = event.data.get("turn").and_then(Value::as_u64) else {
                return;
            };
            let failed = event
                .data
                .get("reason")
                .and_then(|reason| reason.get("kind"))
                .and_then(Value::as_str)
                == Some("error");
            service.complete_turn(session_id.clone(), turn, failed);
        }));
        Self {
            session,
            observer_id,
        }
    }
}

impl Drop for CoreSessionStatusConnector {
    fn drop(&mut self) {
        self.session.unobserve(self.observer_id);
    }
}
