//! Adapters from the live core Agent/Session objects to this package's
//! narrow facades.
//!
//! These types deliberately add no policy: every read reaches the live
//! session snapshot at call time, every write goes through
//! `LiveSession::append` validation, and liveness/user-message injection use
//! the exact live agent methods whose TypeScript equivalents the oracle
//! invokes.

use std::sync::Arc;

use dsh_core_agent::Agent;
use dsh_core_session::units::u023a::{LiveSession, SessionEventInput};
use dsh_prelude::serde_json::Value;

use super::error::HarnessError;
use super::facades::{AgentFacade, SessionEventSnapshot, SessionFacade};

fn plain_session_error(error: impl std::fmt::Display) -> HarnessError {
    HarnessError::plain(error.to_string())
}

/// Live-session implementation of [`SessionFacade`].
#[derive(Clone)]
pub struct LiveWorkingDirectorySession {
    session: LiveSession,
}

impl LiveWorkingDirectorySession {
    /// Adapt one exact live session object.
    pub fn new(session: LiveSession) -> Self {
        Self { session }
    }

    /// The live session behind this facade.
    pub fn live_session(&self) -> LiveSession {
        self.session.clone()
    }

    /// Erase the adapter for service consumers.
    pub fn into_facade(self) -> Arc<dyn SessionFacade> {
        Arc::new(self)
    }
}

impl SessionFacade for LiveWorkingDirectorySession {
    fn id(&self) -> String {
        self.session.id().to_string()
    }

    fn header_cwd(&self) -> Option<String> {
        self.session.header().cwd
    }

    fn snapshot_events(&self) -> Vec<SessionEventSnapshot> {
        self.session
            .events()
            .into_iter()
            .map(|event| SessionEventSnapshot {
                type_: event.kind,
                data: event.data,
            })
            .collect()
    }

    fn append(&self, event_type: &str, data: Value) -> Result<(), HarnessError> {
        self.session
            .append(SessionEventInput {
                kind: event_type.to_owned(),
                data,
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .map(|_| ())
            .map_err(plain_session_error)
    }
}

/// Live-agent implementation of [`AgentFacade`].
#[derive(Clone)]
pub struct LiveWorkingDirectoryAgent {
    agent: Arc<Agent>,
    session: Arc<LiveWorkingDirectorySession>,
}

impl LiveWorkingDirectoryAgent {
    /// Adapt one exact live agent object. The session facade is derived from
    /// `agent.session()` rather than supplied independently, preserving the
    /// oracle's ownership edge.
    pub fn new(agent: Arc<Agent>) -> Self {
        let session = Arc::new(LiveWorkingDirectorySession::new(agent.session()));
        Self { agent, session }
    }

    /// The exact live agent behind this facade.
    pub fn agent(&self) -> Arc<Agent> {
        self.agent.clone()
    }

    /// Erase the adapter for service consumers.
    pub fn into_facade(self) -> Arc<dyn AgentFacade> {
        Arc::new(self)
    }
}

impl From<Arc<Agent>> for LiveWorkingDirectoryAgent {
    fn from(agent: Arc<Agent>) -> Self {
        Self::new(agent)
    }
}

impl AgentFacade for LiveWorkingDirectoryAgent {
    fn session(&self) -> Arc<dyn SessionFacade> {
        self.session.clone()
    }

    fn assert_active(&self) -> Result<(), HarnessError> {
        self.agent.assert_active().map_err(plain_session_error)
    }

    fn inject_user_message(&self, text: &str, source_kind: &str) -> Result<(), HarnessError> {
        self.agent
            .inject_user_message(text, source_kind)
            .map_err(plain_session_error)
    }
}

#[cfg(test)]
mod tests {
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::AgentError;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_prelude::serde_json::json;

    use super::*;

    fn live_agent(id: &str) -> Arc<Agent> {
        let mut header = SessionHeader::new(SessionId::from(id), 0);
        header.cwd = Some("/tmp".into());
        let session = LiveSession::new(header, Vec::new()).expect("session");
        Agent::compose(session, AgentOptions::default()).expect("agent")
    }

    #[test]
    fn session_adapter_reads_header_events_and_appends_through_validation() {
        let agent = live_agent("wd-session");
        let facade = LiveWorkingDirectoryAgent::new(agent.clone());
        let session = facade.session();

        assert_eq!(session.id(), "wd-session");
        assert_eq!(session.header_cwd().as_deref(), Some("/tmp"));
        session
            .append("workspace-root/change", json!({ "cwd": "/tmp/project" }))
            .expect("append");
        let events = session.snapshot_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].type_, "workspace-root/change");
        assert_eq!(events[0].data, json!({ "cwd": "/tmp/project" }));
    }

    #[test]
    fn agent_adapter_injects_oracle_message_shape_and_tracks_disposal() {
        let agent = live_agent("wd-agent");
        let facade = LiveWorkingDirectoryAgent::new(agent.clone());

        facade.assert_active().expect("active");
        facade
            .inject_user_message("directory changed", "working-directory")
            .expect("inject");
        let pending = agent.inbox_state().next_step;
        assert_eq!(pending.len(), 1);
        assert_eq!(
            pending[0].as_value().pointer("/source/kind"),
            Some(&Value::String("working-directory".into()))
        );

        agent.dispose();
        let error = facade.assert_active().expect_err("disposed");
        assert_eq!(error.message, AgentError::InactiveContext.to_string());
    }
}
