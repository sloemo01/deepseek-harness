//! Adapter from the real client Session catalog to the narrow file-path facade.

use std::sync::Arc;

use dsh_api_session_controller::units::u003::{ClientSessions, SessionId};

use super::file_path::SessionDirectoryFacade;

/// Live session-directory lookup backed by the Controller catalog. The cwd is
/// read at gesture time from the current list snapshot, never cached by this
/// adapter.
#[derive(Clone)]
pub struct ControllerSessionDirectory {
    sessions: Arc<ClientSessions>,
}

impl ControllerSessionDirectory {
    pub fn new(sessions: Arc<ClientSessions>) -> Self {
        Self { sessions }
    }
}

impl SessionDirectoryFacade for ControllerSessionDirectory {
    fn session_directory(&self, session_id: &str) -> Option<String> {
        self.sessions
            .list_snapshot()
            .by_id
            .get(&SessionId::new(session_id))
            .and_then(|summary| summary.cwd.clone())
    }
}
