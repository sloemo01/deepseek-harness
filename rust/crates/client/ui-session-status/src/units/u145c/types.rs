use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Opaque session identity used by the session controller and durable log.
pub type SessionId = String;

/// Host-confirmed reading state for one session. Turn numbers refer to the
/// session log, not to a connection generation, so they survive reconnects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionReadState {
    pub session_id: SessionId,
    /// Latest turn that ended while this host served the session; zero when none did.
    pub completed_turn: u64,
    /// Whether the latest completion ended with an execution error.
    pub failed: bool,
    /// Latest completion acknowledged by a visible client or explicit read mark.
    pub read_turn: u64,
    /// User-owned unread reminder; automatic acknowledgements never clear it.
    pub manual_unread: bool,
}

impl Default for SessionReadState {
    fn default() -> Self {
        Self {
            session_id: String::new(),
            completed_turn: 0,
            failed: false,
            read_turn: 0,
            manual_unread: false,
        }
    }
}

/// Host-owned fields without the map key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionReadRecord {
    pub completed_turn: u64,
    pub failed: bool,
    pub read_turn: u64,
    pub manual_unread: bool,
}

impl SessionReadRecord {
    pub fn view(self, session_id: impl Into<SessionId>) -> SessionReadState {
        SessionReadState {
            session_id: session_id.into(),
            completed_turn: self.completed_turn,
            failed: self.failed,
            read_turn: self.read_turn,
            manual_unread: self.manual_unread,
        }
    }
}

/// Explicit marks replace the manual reminder; automatic acknowledgements only
/// advance the read position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionReadAction {
    Unread,
    Read { through_turn: u64 },
    Acknowledge { through_turn: u64 },
}

/// Reconnect baseline followed by complete replacement records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionReadFrame {
    Baseline { items: Vec<SessionReadState> },
    Changed { state: SessionReadState },
}

pub type SessionReadMap = HashMap<SessionId, SessionReadState>;
