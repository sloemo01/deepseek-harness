//! Workspace archive, directory, selection-restoration, and navigation policy.
//!
//! Controller references and RPC calls stay behind narrow traits. This module
//! owns the externally visible ordering, supersession, reusable-blank, archive,
//! pin-order, draft-routing, and startup-restoration decisions from
//! `client/navigation.ts` without depending on a JavaScript service container.

use std::collections::HashMap;

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u163a::model::{
    SessionId, SessionListState, WorkspaceId, WorkspaceSnapshot, WorkspaceView,
};
use crate::units::u163a::recent_views::RecentSessionViews;
use crate::units::u163a::stores::{SessionOrderSource, pin_order_accounts, pin_order_source};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct MainSelection {
    pub session_id: Option<SessionId>,
    /// Durable direct-parent subagent address. Kept as its wire string because
    /// selection restoration must never interpret it.
    pub subagent_address: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StartSessionOptions {
    pub agent_preset: Option<String>,
    pub prompt: Option<String>,
    pub clear_previous_draft: Option<bool>,
    /// `keep`, `replace`, or host-defined extension values. Draft ownership is
    /// in conversation UI; navigation passes it through uninterpreted.
    pub when_draft_exists: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SessionTarget {
    Session(SessionId),
    Subagent(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionReference {
    pub session_id: SessionId,
    pub subagent_address: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CreateSessionRequest {
    pub workspace_id: WorkspaceId,
    pub session_id: Option<SessionId>,
    pub agent_preset: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    pub details: dsh_prelude::serde_json::Value,
}

#[derive(Debug)]
pub enum WorkspaceNavigationError {
    UnknownWorkspace(WorkspaceId),
    SessionCreate(RemoteFailure),
    DirectoryBrowse(RemoteFailure),
    Operation(String),
}
impl std::fmt::Display for WorkspaceNavigationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownWorkspace(id) => {
                write!(f, "uiWorkspace.connectWorkspace: unknown workspace {id}")
            }
            Self::SessionCreate(failure) => write!(
                f,
                "session create refused: {}: {}",
                failure.code, failure.message
            ),
            Self::DirectoryBrowse(failure) => write!(
                f,
                "directory browse failed: {}: {}",
                failure.code, failure.message
            ),
            Self::Operation(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for WorkspaceNavigationError {}

#[async_trait]
pub trait WorkspaceBackend: Send + Sync {
    async fn archive_session(
        &self,
        session_id: &str,
        stop_activity: bool,
    ) -> Result<(), WorkspaceNavigationError>;
    async fn unarchive_session(&self, session_id: &str) -> Result<(), WorkspaceNavigationError>;
    async fn pin_session(&self, session_id: &str) -> Result<(), WorkspaceNavigationError>;
    async fn unpin_session(&self, session_id: &str) -> Result<(), WorkspaceNavigationError>;
    async fn initialize_default(&self) -> Result<Option<WorkspaceView>, WorkspaceNavigationError>;
}

#[async_trait]
pub trait SessionBackend: Send + Sync {
    async fn create(
        &self,
        request: CreateSessionRequest,
    ) -> Result<SessionId, WorkspaceNavigationError>;
    async fn refresh_projections(&self, session_id: &str) -> Result<(), WorkspaceNavigationError>;
    async fn fork(
        &self,
        session_id: &str,
        increase_title: bool,
        allow_migration: Option<bool>,
    ) -> Result<SessionId, WorkspaceNavigationError>;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DirectoryEntry {
    pub name: String,
    pub path: String,
    pub directory: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DirectoryListing {
    pub path: String,
    pub entries: Vec<DirectoryEntry>,
    pub ancestors: Vec<String>,
}

#[async_trait]
pub trait DirectoryBackend: Send + Sync {
    async fn pick(&self) -> Result<Option<String>, WorkspaceNavigationError>;
    async fn list(&self, path: Option<&str>) -> Result<DirectoryListing, WorkspaceNavigationError>;
    async fn create_directory(
        &self,
        path: &str,
        name: &str,
    ) -> Result<String, WorkspaceNavigationError>;
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RestorationPhase {
    #[default]
    Waiting,
    Connecting,
    Done,
}

#[derive(Clone, Debug)]
pub enum RowToast {
    DefaultWorkspaceFailed,
    CreateFailed { message: String },
}

/// Navigation policy state. Snapshot subscriptions in the integration layer
/// call `restore_once` when both controller snapshots become ready.
pub struct UiWorkspaceNavigator<B: SessionBackend> {
    sessions: B,
    selection: MainSelection,
    main_reference: Option<SessionReference>,
    recent_views: RecentSessionViews,
    connecting_presets: HashMap<WorkspaceId, Option<String>>,
    restoration_phase: RestorationPhase,
}

impl<B: SessionBackend> UiWorkspaceNavigator<B> {
    pub fn new(sessions: B) -> Self {
        Self {
            sessions,
            selection: MainSelection::default(),
            main_reference: None,
            recent_views: RecentSessionViews::new(),
            connecting_presets: HashMap::new(),
            restoration_phase: RestorationPhase::Waiting,
        }
    }

    pub fn selection(&self) -> &MainSelection {
        &self.selection
    }
    pub fn restoration_phase(&self) -> RestorationPhase {
        self.restoration_phase
    }
    pub fn main_reference(&self) -> Option<&SessionReference> {
        self.main_reference.as_ref()
    }
    pub fn recent_views(&self) -> &RecentSessionViews {
        &self.recent_views
    }

    /// Synchronously select a target. Reference acquisition/release is handled
    /// by the integration session controller; this method owns ordering: recent
    /// view admission happens before the old reference is dropped.
    pub fn replace_main(&mut self, target: SessionTarget, panel_reveal: bool) -> SessionReference {
        let (session_id, explicit_address) = match target {
            SessionTarget::Session(id) => (id, None),
            SessionTarget::Subagent(address) => {
                // Durable addresses use the leaf id for the top-level reference;
                // the uninterpreted address is retained for restoration.
                let leaf = address.rsplit('/').next().unwrap_or(&address).to_owned();
                (leaf, Some(address))
            }
        };
        let reference = SessionReference {
            session_id: session_id.clone(),
            subagent_address: explicit_address,
        };
        self.selection = MainSelection {
            session_id: Some(session_id.clone()),
            subagent_address: reference.subagent_address.clone(),
        };
        self.recent_views.show(Some(session_id));
        self.main_reference = Some(reference.clone());
        if panel_reveal {
            // Panel clearing is an integration effect; keeping this decision in
            // the return value's caller-visible state is deliberate.
        }
        reference
    }

    pub fn clear_main(&mut self) {
        self.main_reference = None;
        self.selection = MainSelection::default();
        self.recent_views.show(None);
    }

    /// Name the first reusable blank member: listed in the Workspace, matching
    /// its path, not archived, and listing no conflicting preset.
    pub fn reusable_blank(
        workspace: &WorkspaceView,
        list: &SessionListState,
        archived: &[SessionId],
        agent_preset: Option<&str>,
    ) -> Option<SessionId> {
        list.ids
            .iter()
            .find(|id| {
                let Some(summary) = list.by_id.get(*id) else {
                    return false;
                };
                let listed = summary.projection_values.get("agentPreset");
                summary.blank
                    && summary.cwd.as_deref() == Some(workspace.path.as_str())
                    && workspace.session_ids.iter().any(|member| member == *id)
                    && !archived.iter().any(|archived| archived == *id)
                    && (agent_preset.is_none()
                        || listed.is_none_or(|preset| Some(preset.as_str()) == agent_preset))
            })
            .cloned()
    }

    /// Resolve a blank or create request exactly once for a Workspace/preset.
    /// Concurrent identity is represented by `connecting_presets`; the async
    /// integration layer joins the future it stores beside this policy state.
    pub fn create_request(
        &mut self,
        workspace: &WorkspaceView,
        list: &SessionListState,
        archived: &[SessionId],
        agent_preset: Option<String>,
    ) -> CreateSessionRequest {
        self.connecting_presets
            .insert(workspace.workspace_id.clone(), agent_preset.clone());
        CreateSessionRequest {
            workspace_id: workspace.workspace_id.clone(),
            session_id: Self::reusable_blank(workspace, list, archived, agent_preset.as_deref()),
            agent_preset,
        }
    }

    pub async fn create_named(
        &self,
        request: CreateSessionRequest,
    ) -> Result<SessionId, WorkspaceNavigationError> {
        let named = request.session_id.clone();
        let created = self.sessions.create(request).await?;
        if let Some(named) = named.filter(|named| named != &created) {
            // A stale cached blank can hide a Host refusal; refresh projections
            // but do not fail navigation on this cleanup read.
            let _ = self.sessions.refresh_projections(&named).await;
        }
        Ok(created)
    }

    /// Reopen a saved blank under its recorded preset, falling back to the Host
    /// default when that preset no longer activates.
    pub async fn restore_blank(
        &self,
        workspace_id: &str,
        session_id: &str,
        recorded_preset: Option<String>,
    ) -> Result<SessionId, WorkspaceNavigationError> {
        self.sessions.refresh_projections(session_id).await?;
        let request = CreateSessionRequest {
            workspace_id: workspace_id.into(),
            session_id: Some(session_id.into()),
            agent_preset: None,
        };
        let Some(recorded) = recorded_preset else {
            return self.create_named(request).await;
        };
        match self
            .create_named(CreateSessionRequest {
                agent_preset: Some(recorded),
                ..request.clone()
            })
            .await
        {
            Ok(id) => Ok(id),
            Err(WorkspaceNavigationError::SessionCreate(ref failure))
                if failure.code == "agent-preset/not-found"
                    || failure.code == "agent-preset/invalid" =>
            {
                self.create_named(request).await
            }
            Err(error) => Err(error),
        }
    }

    /// Selection restoration decision for one ready pair of snapshots.
    pub fn restoration_plan(
        &self,
        workspaces: &WorkspaceSnapshot,
        sessions: &SessionListState,
    ) -> RestorationPlan {
        if let Some(address) = &self.selection.subagent_address {
            return RestorationPlan::RestoreSubagent(address.clone());
        }
        let summary = self
            .selection
            .session_id
            .as_ref()
            .and_then(|id| sessions.by_id.get(id));
        let workspace = summary.and_then(|summary| {
            workspaces
                .items
                .iter()
                .find(|item| item.session_ids.contains(&summary.id))
        });
        if let Some(summary) = summary {
            if !summary.blank || workspace.is_none() {
                return RestorationPlan::RestoreSession(summary.id.clone());
            }
        }
        let blank = match (summary, workspace) {
            (Some(summary), Some(workspace))
                if summary.cwd.as_deref() == Some(workspace.path.as_str())
                    && !workspaces.archived_session_ids.contains(&summary.id) =>
            {
                Some((workspace.workspace_id.clone(), summary.id.clone()))
            }
            _ => None,
        };
        let target_workspace = workspace
            .map(|w| w.workspace_id.clone())
            .or_else(|| recent_workspace(&workspaces.items, sessions));
        let initialize_default =
            target_workspace.is_none() && workspaces.items.is_empty() && sessions.ids.is_empty();
        RestorationPlan::ConnectWorkspace {
            blank,
            target_workspace,
            initialize_default,
        }
    }

    pub fn archived_current_cleared(&mut self, workspaces: &WorkspaceSnapshot) -> bool {
        let Some(current) = self.main_reference.as_ref().map(|r| r.session_id.clone()) else {
            return false;
        };
        if !workspaces.archived_session_ids.contains(&current) {
            return false;
        }
        self.clear_main();
        true
    }

    pub fn fork_request(
        &self,
        session_id: &str,
        allow_migration: Option<bool>,
    ) -> (String, bool, Option<bool>) {
        (session_id.to_owned(), true, allow_migration)
    }

    pub fn draft_requires_workspace(options: Option<&StartSessionOptions>) -> bool {
        let Some(options) = options else {
            return false;
        };
        options.prompt.is_some()
            || matches!(options.when_draft_exists.as_deref(), Some("replace"))
            || (options.when_draft_exists.is_none() && options.clear_previous_draft == Some(true))
    }

    /// Complete Host-pin ordering mutation: pin first, then read memberships
    /// current at completion and write every affected account.
    pub fn pin_order_mutation(
        workspaces: &WorkspaceSnapshot,
        sessions: &SessionListState,
        session_id: &str,
    ) -> (Vec<String>, SessionOrderSource) {
        let row_state = crate::units::u163a::tree::SessionRowState {
            pinned_session_ids: workspaces.pinned_session_ids.clone(),
            archived_session_ids: workspaces.archived_session_ids.clone(),
            archived_filter: crate::units::u163a::tree::ArchivedFilter::Default,
        };
        (
            pin_order_accounts(&workspaces.items, session_id),
            pin_order_source(&workspaces.items, sessions, row_state),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RestorationPlan {
    RestoreSubagent(String),
    RestoreSession(SessionId),
    ConnectWorkspace {
        blank: Option<(WorkspaceId, SessionId)>,
        target_workspace: Option<WorkspaceId>,
        initialize_default: bool,
    },
}

/// Stable tie-breaking follows Host Workspace order; a Workspace without known
/// Sessions ranks by its creation timestamp.
pub fn recent_workspace(
    workspaces: &[WorkspaceView],
    sessions: &SessionListState,
) -> Option<WorkspaceId> {
    let mut selected = None;
    let mut selected_time = i64::MIN;
    for workspace in workspaces {
        let mut latest = workspace
            .session_ids
            .iter()
            .filter_map(|id| sessions.by_id.get(id).map(|s| s.updated_at as i64))
            .max();
        if latest.is_none() {
            latest = dsh_prelude::chrono::DateTime::parse_from_rfc3339(&workspace.created_at)
                .ok()
                .map(|time| time.timestamp_millis());
        }
        let latest = latest.unwrap_or(i64::MIN);
        if selected.is_none() || latest > selected_time {
            selected = Some(workspace.workspace_id.clone());
            selected_time = latest;
        }
    }
    selected
}

/// The words a failed Session creation is reported in: stable Host refusal code
/// plus message, otherwise the operation error's own message.
pub fn creation_failure_message(error: &WorkspaceNavigationError) -> String {
    match error {
        WorkspaceNavigationError::SessionCreate(failure) => {
            format!("{}: {}", failure.code, failure.message)
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u163a::model::SessionSummary;

    #[test]
    fn reusable_blank_requires_membership_path_archive_and_preset_compatibility() {
        let workspace = WorkspaceView {
            workspace_id: "w".into(),
            path: "/repo".into(),
            title: "repo".into(),
            created_at: String::new(),
            session_ids: vec!["blank".into()],
        };
        let mut list = SessionListState::default();
        list.ids.push("blank".into());
        list.by_id.insert(
            "blank".into(),
            SessionSummary {
                id: "blank".into(),
                blank: true,
                cwd: Some("/repo".into()),
                ..Default::default()
            },
        );
        assert_eq!(
            UiWorkspaceNavigator::<NoSessions>::reusable_blank(&workspace, &list, &[], None)
                .as_deref(),
            Some("blank")
        );
        assert!(
            UiWorkspaceNavigator::<NoSessions>::reusable_blank(
                &workspace,
                &list,
                &["blank".into()],
                None
            )
            .is_none()
        );
    }

    struct NoSessions;
    #[async_trait]
    impl SessionBackend for NoSessions {
        async fn create(
            &self,
            _: CreateSessionRequest,
        ) -> Result<SessionId, WorkspaceNavigationError> {
            unreachable!()
        }
        async fn refresh_projections(&self, _: &str) -> Result<(), WorkspaceNavigationError> {
            unreachable!()
        }
        async fn fork(
            &self,
            _: &str,
            _: bool,
            _: Option<bool>,
        ) -> Result<SessionId, WorkspaceNavigationError> {
            unreachable!()
        }
    }
}
