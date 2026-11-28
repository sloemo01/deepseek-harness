//! Adapters from the resident client Session Controller to workspace navigation's
//! narrow backend and snapshot facades.

use std::sync::Arc;

use dsh_api_session_controller::units::u003::{
    ClientSessions, SessionCreateError, SessionForkError, SessionOrigin,
};
use dsh_prelude::async_trait;

use super::model::{
    SessionListState as WorkspaceSessionListState, SessionProjectionValues,
    SessionSummary as WorkspaceSessionSummary, SnapshotPhase, SubagentCatalogEntry,
};
use super::navigation::{
    CreateSessionRequest, RemoteFailure, SessionBackend, WorkspaceNavigationError,
};

/// Workspace navigation Session backend backed by the real client catalog and
/// reference allocator.
#[derive(Clone)]
pub struct ControllerSessionBackend {
    sessions: Arc<ClientSessions>,
}

impl ControllerSessionBackend {
    pub fn new(sessions: Arc<ClientSessions>) -> Self {
        Self { sessions }
    }

    pub fn sessions(&self) -> &Arc<ClientSessions> {
        &self.sessions
    }
}

fn navigation_failure(
    error: dsh_api_session_controller::units::u003::RemoteFailure,
) -> RemoteFailure {
    RemoteFailure {
        code: error.code,
        message: error.message,
        details: error.details,
    }
}

fn create_error(error: SessionCreateError) -> WorkspaceNavigationError {
    WorkspaceNavigationError::SessionCreate(navigation_failure(error.rpc_error))
}

fn fork_error(error: SessionForkError) -> WorkspaceNavigationError {
    WorkspaceNavigationError::SessionCreate(navigation_failure(error.rpc_error))
}

#[async_trait]
impl SessionBackend for ControllerSessionBackend {
    async fn create(
        &self,
        request: CreateSessionRequest,
    ) -> Result<String, WorkspaceNavigationError> {
        let id = self
            .sessions
            .create(
                dsh_api_session_controller::units::u003::SessionCreateRequest {
                    workspace_id: Some(request.workspace_id.into()),
                    cwd: None,
                    session_id: request.session_id.map(Into::into),
                    agent_preset: request.agent_preset,
                },
            )
            .await
            .map_err(create_error)?;
        Ok(id.to_string())
    }

    async fn refresh_projections(&self, session_id: &str) -> Result<(), WorkspaceNavigationError> {
        self.sessions.refresh_projections(session_id.into()).await;
        Ok(())
    }

    async fn fork(
        &self,
        session_id: &str,
        increase_title: bool,
        allow_migration: Option<bool>,
    ) -> Result<String, WorkspaceNavigationError> {
        let id = self
            .sessions
            .fork(
                session_id.into(),
                None,
                increase_title,
                allow_migration,
                None,
            )
            .await
            .map_err(fork_error)?;
        Ok(id.to_string())
    }
}

/// Project one Controller catalog row into the presentation-side row shape.
/// Non-string projection members are omitted exactly as documented by the
/// workspace model, while every string value passes through unchanged.
pub fn workspace_session_summary(
    row: &dsh_api_session_controller::units::u003::ClientSessionSummary,
) -> WorkspaceSessionSummary {
    WorkspaceSessionSummary {
        id: row.id.to_string(),
        title: row.title.clone(),
        blank: row.blank,
        origin: match row.origin {
            Some(SessionOrigin::Subagent) => "subagent".to_owned(),
            None => String::new(),
        },
        running: row.running,
        updated_at: row.updated_at.max(0) as u64,
        cwd: row.cwd.clone(),
        retained_by: row.retained_by.clone(),
        projection_values: row
            .projection_values
            .as_ref()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| value.as_str().map(|value| (key.clone(), value.to_owned())))
            .collect(),
    }
}

/// Project the Controller catalog into workspace navigation's narrow snapshot.
pub fn workspace_session_list_state(
    state: &dsh_api_session_controller::units::u003::SessionListState,
) -> WorkspaceSessionListState {
    WorkspaceSessionListState {
        ids: state.ids.iter().map(ToString::to_string).collect(),
        by_id: state
            .by_id
            .iter()
            .map(|(id, row)| (id.to_string(), workspace_session_summary(row)))
            .collect(),
        projections_by_session: state
            .projections_by_session
            .iter()
            .map(|(id, projection)| {
                let subagent_catalog = projection
                    .values
                    .get("subagentCatalog")
                    .and_then(dsh_prelude::serde_json::Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        entry
                            .get("id")
                            .and_then(dsh_prelude::serde_json::Value::as_str)
                            .map(|id| SubagentCatalogEntry { id: id.to_owned() })
                    })
                    .collect();
                (id.to_string(), SessionProjectionValues { subagent_catalog })
            })
            .collect(),
        phase: match state.phase {
            dsh_api_session_controller::units::u003::SessionListPhase::Pending => {
                SnapshotPhase::Connecting
            }
            dsh_api_session_controller::units::u003::SessionListPhase::Ready => {
                SnapshotPhase::Ready
            }
        },
    }
}

/// Read the current Controller catalog as a workspace snapshot.
pub fn workspace_session_list_snapshot(sessions: &ClientSessions) -> WorkspaceSessionListState {
    workspace_session_list_state(&sessions.list_snapshot())
}
