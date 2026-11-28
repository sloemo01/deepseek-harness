//! Browser workspace/session navigation projection and action controller.
//!
//! This module is the WASM-compatible navigation-management lane. The object
//! layer owns backend state; this controller owns interaction state, continuous
//! sidebar projection, search generation invalidation, optimistic reordering,
//! deletion/rename requests, and the serializable view rows consumed by browser
//! renderers.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::future::Future;
use std::pin::Pin;

use dsh_prelude::serde::{Deserialize, Serialize};

pub type WorkspaceId = String;
pub type SessionId = String;

/// Oracle Host searches return at most twenty rows. Retain that bound at the
/// client projection boundary even when an adapter is defective.
pub const SESSION_SEARCH_RESULT_LIMIT: usize = 20;
const MAX_PROJECTION_INVALIDATIONS: usize = 256;
const MAX_NAVIGATION_DIAGNOSTICS: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: WorkspaceId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Accounted Sessions in the Host Workspace's manual order. This
    /// membership list is authoritative; Session `workspace_id` is retained
    /// only as a compatibility hint for adapters that predate workspace
    /// membership frames.
    #[serde(default)]
    pub session_ids: Vec<SessionId>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionRecord {
    pub id: SessionId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub activity_at: i64,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_of: Option<SessionId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionRow {
    pub id: SessionId,
    pub title: String,
    pub archived: bool,
    pub pinned: bool,
    pub unread: bool,
    pub running: bool,
    pub can_reorder: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkspaceRow {
    pub id: WorkspaceId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub expanded: bool,
    pub position: usize,
    pub sessions: Vec<SessionRow>,
    pub archived_sessions: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SidebarProjection {
    pub revision: u64,
    pub rows: Vec<WorkspaceRow>,
    pub ungrouped: Vec<SessionRow>,
    pub total_sessions: usize,
    pub visible_sessions: usize,
    pub query: String,
    pub searching: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SidebarBaseline {
    #[serde(default)]
    pub workspaces: Vec<WorkspaceRecord>,
    #[serde(default)]
    pub workspace_order: Vec<WorkspaceId>,
    #[serde(default)]
    pub sessions: Vec<SessionRecord>,
    /// Complete archived set from the Workspace follow baseline.
    #[serde(default)]
    pub archived_session_ids: Vec<SessionId>,
    /// Complete pin set from the Workspace follow baseline, most recently
    /// pinned first.
    #[serde(default)]
    pub pinned_session_ids: Vec<SessionId>,
}

/// Complete remote workspace/order/session frame. Frames carry no wall-clock
/// equality semantics; unchanged frames do not invalidate the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub enum NavigationStreamEvent {
    Baseline(SidebarBaseline),
    WorkspaceUpserted(WorkspaceRecord),
    WorkspaceRemoved { workspace_id: WorkspaceId },
    WorkspaceOrder(Vec<WorkspaceId>),
    ArchivedSessions(Vec<SessionId>),
    PinnedSessions(Vec<SessionId>),
    SessionUpserted(SessionRecord),
    SessionRemoved { session_id: SessionId },
    SessionsRemoved { session_ids: Vec<SessionId> },
}

/// Why a projection revision was produced. Diagnostics use this to distinguish
/// stream echoes, direct user mutations, and search refreshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum ProjectionInvalidation {
    Baseline,
    WorkspaceStream,
    SessionStream,
    ControlStream,
    OptimisticEcho,
    Search,
    Dialog,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSearchHit {
    pub session_id: SessionId,
    /// Host content excerpt. The oracle wire field is `snippet`; the older
    /// migration name `excerpt` remains as a populated compatibility alias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default)]
    pub rank: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SearchState {
    pub query: String,
    pub generation: u64,
    pub searching: bool,
    #[serde(default)]
    pub hits: Vec<SessionSearchHit>,
    #[serde(default)]
    pub has_more: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum RenameTarget {
    Workspace { workspace_id: WorkspaceId },
    Session { session_id: SessionId },
}

impl RenameTarget {
    pub fn id(&self) -> &str {
        match self {
            Self::Workspace { workspace_id } => workspace_id,
            Self::Session { session_id } => session_id,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RenameValidation {
    pub blocked: bool,
    pub trimmed: String,
    pub duplicate: bool,
}

/// Serializable accessible rename dialog contract. The browser adapter binds
/// these ids verbatim to label/input/description/error elements.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct RenameDialogState {
    pub target: RenameTarget,
    pub title: String,
    pub draft: String,
    pub validation: RenameValidation,
    pub busy: bool,
    pub error: Option<String>,
    pub dialog_id: String,
    pub label_id: String,
    pub input_id: String,
    pub description_id: String,
    pub error_id: String,
}

impl RenameDialogState {
    fn new(target: RenameTarget, title: String) -> Self {
        let target_id = target
            .id()
            .replace(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-'), "-");
        Self {
            target,
            title: title.clone(),
            draft: title,
            validation: RenameValidation::default(),
            busy: false,
            error: None,
            dialog_id: format!("dsh-rename-dialog-{target_id}"),
            label_id: format!("dsh-rename-label-{target_id}"),
            input_id: format!("dsh-rename-input-{target_id}"),
            description_id: format!("dsh-rename-description-{target_id}"),
            error_id: format!("dsh-rename-error-{target_id}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NavigationAction {
    OpenSession {
        session_id: SessionId,
    },
    ForkSession {
        session_id: SessionId,
        at_seq: Option<i64>,
    },
    OpenSessionPath {
        session_id: SessionId,
    },
    NewSession {
        workspace_id: Option<WorkspaceId>,
    },
    SetWorkspaceExpanded {
        workspace_id: WorkspaceId,
        expanded: bool,
    },
    SearchChanged(String),
    ClearSearch,
    DeleteWorkspace {
        workspace_id: WorkspaceId,
    },
    InsertWorkspaceBefore {
        workspace_id: WorkspaceId,
        before_workspace_id: Option<WorkspaceId>,
    },
    InsertSessionBefore {
        workspace_id: WorkspaceId,
        session_id: SessionId,
        before_session_id: Option<SessionId>,
    },
    ArchiveSession {
        session_id: SessionId,
        stop_activity: bool,
    },
    UnarchiveSession {
        session_id: SessionId,
    },
    PinSession {
        session_id: SessionId,
    },
    UnpinSession {
        session_id: SessionId,
    },
    OpenRename(RenameTarget),
    RenameDraftChanged(String),
    SubmitRename,
    CancelRename,
}

/// Effect performed by a backend adapter. The controller never owns network or
/// filesystem operations; it emits complete requests so WASM adapters can bind
/// `ClientSessions`, `ClientWorkspaces`, and the host shell without dynamic plugins.
#[derive(Clone, Debug, PartialEq)]
pub enum NavigationEffect {
    OpenSession {
        session_id: SessionId,
    },
    ForkSession {
        session_id: SessionId,
        at_seq: Option<i64>,
        increase_title: bool,
    },
    OpenPath {
        session_id: SessionId,
        path: String,
    },
    NewSession {
        workspace_id: Option<WorkspaceId>,
    },
    SearchSessions {
        query: String,
        generation: u64,
    },
    CancelSearch {
        generation: u64,
    },
    DeleteWorkspace {
        workspace_id: WorkspaceId,
        member_session_ids: Vec<SessionId>,
    },
    ReorderWorkspace {
        workspace_id: WorkspaceId,
        before_workspace_id: Option<WorkspaceId>,
    },
    ReorderSession {
        workspace_id: WorkspaceId,
        session_id: SessionId,
        before_session_id: Option<SessionId>,
    },
    ArchiveSession {
        session_id: SessionId,
        stop_activity: bool,
    },
    UnarchiveSession {
        session_id: SessionId,
    },
    PinSession {
        session_id: SessionId,
    },
    UnpinSession {
        session_id: SessionId,
    },
    RenameWorkspace {
        workspace_id: WorkspaceId,
        title: String,
    },
    RenameSession {
        session_id: SessionId,
        title: String,
    },
}

/// Future type used by WASM navigation adapters. It intentionally does not
/// require `Send`; browser hosts commonly execute plugin work on one thread.
pub type NavigationFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

fn unsupported_navigation_operation(name: &'static str) -> String {
    format!("navigation backend does not implement {name}")
}

/// Backend capability seam consumed by [`execute_navigation_effect`]. API
/// object-layer adapters implement the operations they support; unsupported
/// operations fail loudly rather than silently dropping user actions.
pub trait BrowserNavigationBackend {
    fn search_sessions(
        &self,
        _query: String,
        _generation: u64,
    ) -> NavigationFuture<'_, Result<Vec<SessionSearchHit>, String>> {
        Box::pin(async { Err(unsupported_navigation_operation("session search")) })
    }

    fn open_session(&self, _session_id: SessionId) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("open session")) })
    }

    fn fork_session(
        &self,
        _session_id: SessionId,
        _at_seq: Option<i64>,
        _increase_title: bool,
    ) -> NavigationFuture<'_, Result<SessionId, String>> {
        Box::pin(async { Err(unsupported_navigation_operation("fork session")) })
    }

    fn open_path(
        &self,
        _session_id: SessionId,
        _path: String,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("open path")) })
    }

    fn new_session(
        &self,
        _workspace_id: Option<WorkspaceId>,
    ) -> NavigationFuture<'_, Result<SessionId, String>> {
        Box::pin(async { Err(unsupported_navigation_operation("new session")) })
    }

    fn delete_workspace(
        &self,
        _workspace_id: WorkspaceId,
        _member_session_ids: Vec<SessionId>,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("delete workspace")) })
    }

    fn reorder_workspace(
        &self,
        _workspace_id: WorkspaceId,
        _before_workspace_id: Option<WorkspaceId>,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("reorder workspace")) })
    }

    fn reorder_session(
        &self,
        _workspace_id: WorkspaceId,
        _session_id: SessionId,
        _before_session_id: Option<SessionId>,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("reorder session")) })
    }

    fn archive_session(
        &self,
        _session_id: SessionId,
        _stop_activity: bool,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("archive session")) })
    }

    fn unarchive_session(
        &self,
        _session_id: SessionId,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("unarchive session")) })
    }

    fn pin_session(&self, _session_id: SessionId) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("pin session")) })
    }

    fn unpin_session(&self, _session_id: SessionId) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("unpin session")) })
    }

    fn rename_workspace(
        &self,
        _workspace_id: WorkspaceId,
        _title: String,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("rename workspace")) })
    }

    fn rename_session(
        &self,
        _session_id: SessionId,
        _title: String,
    ) -> NavigationFuture<'_, Result<(), String>> {
        Box::pin(async { Err(unsupported_navigation_operation("rename session")) })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NavigationEffectOutcome {
    Completed,
    SearchResults {
        generation: u64,
        hits: Vec<SessionSearchHit>,
    },
    SessionCreated {
        session_id: SessionId,
    },
    SessionForked {
        session_id: SessionId,
    },
}

/// Execute one controller effect against the object-layer backend. Search and
/// cancellation keep generation identity at the effect boundary so callers can
/// feed [`NavigationController::apply_search_results`] without reconstructing
/// race metadata.
pub async fn execute_navigation_effect<B>(
    backend: &B,
    effect: &NavigationEffect,
) -> Result<NavigationEffectOutcome, String>
where
    B: BrowserNavigationBackend + ?Sized,
{
    match effect {
        NavigationEffect::OpenSession { session_id } => {
            backend.open_session(session_id.clone()).await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::ForkSession {
            session_id,
            at_seq,
            increase_title,
        } => backend
            .fork_session(session_id.clone(), *at_seq, *increase_title)
            .await
            .map(|session_id| NavigationEffectOutcome::SessionForked { session_id }),
        NavigationEffect::OpenPath { session_id, path } => {
            backend.open_path(session_id.clone(), path.clone()).await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::NewSession { workspace_id } => backend
            .new_session(workspace_id.clone())
            .await
            .map(|session_id| NavigationEffectOutcome::SessionCreated { session_id }),
        NavigationEffect::SearchSessions { query, generation } => backend
            .search_sessions(query.clone(), *generation)
            .await
            .map(|hits| NavigationEffectOutcome::SearchResults {
                generation: *generation,
                hits,
            }),
        NavigationEffect::CancelSearch { .. } => Ok(NavigationEffectOutcome::Completed),
        NavigationEffect::DeleteWorkspace {
            workspace_id,
            member_session_ids,
        } => {
            backend
                .delete_workspace(workspace_id.clone(), member_session_ids.clone())
                .await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::ReorderWorkspace {
            workspace_id,
            before_workspace_id,
        } => {
            backend
                .reorder_workspace(workspace_id.clone(), before_workspace_id.clone())
                .await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::ReorderSession {
            workspace_id,
            session_id,
            before_session_id,
        } => {
            backend
                .reorder_session(
                    workspace_id.clone(),
                    session_id.clone(),
                    before_session_id.clone(),
                )
                .await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::ArchiveSession {
            session_id,
            stop_activity,
        } => {
            backend
                .archive_session(session_id.clone(), *stop_activity)
                .await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::UnarchiveSession { session_id } => {
            backend.unarchive_session(session_id.clone()).await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::PinSession { session_id } => {
            backend.pin_session(session_id.clone()).await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::UnpinSession { session_id } => {
            backend.unpin_session(session_id.clone()).await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::RenameWorkspace {
            workspace_id,
            title,
        } => {
            backend
                .rename_workspace(workspace_id.clone(), title.clone())
                .await?;
            Ok(NavigationEffectOutcome::Completed)
        }
        NavigationEffect::RenameSession { session_id, title } => {
            backend
                .rename_session(session_id.clone(), title.clone())
                .await?;
            Ok(NavigationEffectOutcome::Completed)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NavigationActionResult {
    RenameSucceeded {
        target: RenameTarget,
    },
    RenameFailed {
        target: RenameTarget,
        message: String,
    },
    DeleteFailed {
        workspace_id: WorkspaceId,
        message: String,
    },
    ReorderRejected {
        workspace_id: WorkspaceId,
        order: Vec<WorkspaceId>,
    },
}

pub struct NavigationController {
    workspaces: BTreeMap<WorkspaceId, WorkspaceRecord>,
    workspace_order: Vec<WorkspaceId>,
    sessions: BTreeMap<SessionId, SessionRecord>,
    session_order: Vec<SessionId>,
    archived_session_ids: BTreeSet<SessionId>,
    pinned_session_ids: Vec<SessionId>,
    expanded: BTreeSet<WorkspaceId>,
    search: SearchState,
    rename_dialog: Option<RenameDialogState>,
    revision: u64,
    invalidations: Vec<ProjectionInvalidation>,
    diagnostics: Vec<String>,
}

impl Default for NavigationController {
    fn default() -> Self {
        Self {
            workspaces: BTreeMap::new(),
            workspace_order: Vec::new(),
            sessions: BTreeMap::new(),
            session_order: Vec::new(),
            archived_session_ids: BTreeSet::new(),
            pinned_session_ids: Vec::new(),
            expanded: BTreeSet::new(),
            search: SearchState::default(),
            rename_dialog: None,
            revision: 0,
            invalidations: Vec::new(),
            diagnostics: Vec::new(),
        }
    }
}

fn reconcile_order(order: &[String], existing: &BTreeMap<String, WorkspaceRecord>) -> Vec<String> {
    let existing_ids: HashSet<_> = existing.keys().cloned().collect();
    let mut seen = HashSet::new();
    let mut next: Vec<String> = order
        .iter()
        .filter(|id| existing_ids.contains(*id) && seen.insert((*id).clone()))
        .cloned()
        .collect();
    for id in existing.keys() {
        if seen.insert(id.clone()) {
            next.push(id.clone());
        }
    }
    next
}

fn sort_sessions<'a>(
    sessions: impl IntoIterator<Item = &'a SessionRecord>,
    order: &[SessionId],
    pinned_order: &[SessionId],
) -> Vec<&'a SessionRecord> {
    let position = |id: &str| order.iter().position(|row| row == id).unwrap_or(usize::MAX);
    let pin_position = |id: &str| {
        pinned_order
            .iter()
            .position(|row| row == id)
            .unwrap_or(usize::MAX)
    };
    let mut rows: Vec<_> = sessions.into_iter().collect();
    rows.sort_by(|left, right| {
        right
            .pinned
            .cmp(&left.pinned)
            .then_with(|| pin_position(&left.id).cmp(&pin_position(&right.id)))
            .then_with(|| position(&left.id).cmp(&position(&right.id)))
            .then_with(|| right.activity_at.cmp(&left.activity_at))
            .then_with(|| left.created_at.cmp(&right.created_at))
            .then_with(|| left.id.cmp(&right.id))
    });
    rows
}

impl NavigationController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub fn search_state(&self) -> &SearchState {
        &self.search
    }

    pub fn rename_dialog(&self) -> Option<&RenameDialogState> {
        self.rename_dialog.as_ref()
    }

    fn invalidate(&mut self, cause: ProjectionInvalidation) {
        self.revision += 1;
        // Invalidation causes are diagnostic ring-buffer entries, not an
        // unbounded session-history copy.
        if self.invalidations.len() >= MAX_PROJECTION_INVALIDATIONS {
            self.invalidations.remove(0);
        }
        self.invalidations.push(cause);
    }

    fn diagnostic(&mut self, message: String) {
        if self.diagnostics.len() >= MAX_NAVIGATION_DIAGNOSTICS {
            self.diagnostics.remove(0);
        }
        self.diagnostics.push(message);
    }

    /// Replace baseline state. Duplicate committed frames are ignored so the
    /// sidebar does not flicker or invalidate subscribers on unary/stream races.
    pub fn replace_baseline(&mut self, baseline: SidebarBaseline) -> bool {
        let workspaces: BTreeMap<_, _> = baseline
            .workspaces
            .into_iter()
            .map(|workspace| (workspace.id.clone(), workspace))
            .collect();
        let order = reconcile_order(&baseline.workspace_order, &workspaces);
        let sessions: BTreeMap<_, _> = baseline
            .sessions
            .into_iter()
            .map(|session| (session.id.clone(), session))
            .collect();
        let session_order: Vec<_> = sessions.keys().cloned().collect();
        let mut archived: BTreeSet<_> = baseline.archived_session_ids.into_iter().collect();
        let mut pinned = baseline.pinned_session_ids;
        // Compatibility adapters may still carry archive/pin bits on Session
        // rows. Merge those hints without weakening a complete explicit set.
        for session in sessions.values() {
            if session.archived {
                archived.insert(session.id.clone());
            }
            if session.pinned && !pinned.iter().any(|id| id == &session.id) {
                pinned.push(session.id.clone());
            }
        }
        let pinned_set: BTreeSet<_> = pinned.iter().cloned().collect();
        if self.workspaces == workspaces
            && self.workspace_order == order
            && self.sessions == sessions
            && self.session_order == session_order
            && self.archived_session_ids == archived
            && self.pinned_session_ids == pinned
        {
            return false;
        }
        self.workspaces = workspaces;
        self.workspace_order = order;
        self.sessions = sessions;
        self.session_order = session_order;
        self.archived_session_ids = archived;
        self.pinned_session_ids = pinned;
        for session in self.sessions.values_mut() {
            session.archived = self.archived_session_ids.contains(&session.id);
            session.pinned = pinned_set.contains(&session.id);
        }
        self.invalidate(ProjectionInvalidation::Baseline);
        true
    }

    /// Apply a continuous workspace/session/control-stream event. Removal
    /// tombstones win over stale optimistic echoes because removal updates the
    /// same authoritative controller state before later frames reconcile it.
    pub fn apply_stream_event(&mut self, event: NavigationStreamEvent) -> bool {
        let (changed, cause) = match event {
            NavigationStreamEvent::Baseline(baseline) => return self.replace_baseline(baseline),
            NavigationStreamEvent::WorkspaceUpserted(workspace) => {
                let id = workspace.id.clone();
                let changed = self.workspaces.get(&id) != Some(&workspace);
                if changed {
                    self.workspaces.insert(id.clone(), workspace);
                    self.workspace_order = reconcile_order(&self.workspace_order, &self.workspaces);
                }
                (changed, ProjectionInvalidation::WorkspaceStream)
            }
            NavigationStreamEvent::WorkspaceRemoved { workspace_id } => {
                let changed = self.workspaces.remove(&workspace_id).is_some()
                    || self.workspace_order.iter().any(|id| id == &workspace_id);
                self.workspace_order.retain(|id| id != &workspace_id);
                for session in self.sessions.values_mut() {
                    if session.workspace_id.as_deref() == Some(&workspace_id) {
                        session.workspace_id = None;
                    }
                }
                self.expanded.remove(&workspace_id);
                (changed, ProjectionInvalidation::WorkspaceStream)
            }
            NavigationStreamEvent::WorkspaceOrder(order) => {
                let order = reconcile_order(&order, &self.workspaces);
                let changed = order != self.workspace_order;
                if changed {
                    self.workspace_order = order;
                }
                (changed, ProjectionInvalidation::WorkspaceStream)
            }
            NavigationStreamEvent::ArchivedSessions(session_ids) => {
                let next: BTreeSet<_> = session_ids.into_iter().collect();
                let changed = next != self.archived_session_ids;
                if changed {
                    self.archived_session_ids = next;
                    for session in self.sessions.values_mut() {
                        session.archived = self.archived_session_ids.contains(&session.id);
                    }
                }
                (changed, ProjectionInvalidation::WorkspaceStream)
            }
            NavigationStreamEvent::PinnedSessions(session_ids) => {
                let changed = session_ids != self.pinned_session_ids;
                if changed {
                    self.pinned_session_ids = session_ids;
                    let pinned: BTreeSet<_> = self.pinned_session_ids.iter().cloned().collect();
                    for session in self.sessions.values_mut() {
                        session.pinned = pinned.contains(&session.id);
                    }
                }
                (changed, ProjectionInvalidation::WorkspaceStream)
            }
            NavigationStreamEvent::SessionUpserted(session) => {
                let id = session.id.clone();
                let mut session = session;
                session.archived = self.archived_session_ids.contains(&id)
                    || (session.archived && !self.archived_session_ids.is_empty());
                session.pinned = self.pinned_session_ids.iter().any(|pinned| pinned == &id)
                    || (session.pinned && !self.pinned_session_ids.is_empty());
                if session.archived {
                    self.archived_session_ids.insert(id.clone());
                }
                if session.pinned && !self.pinned_session_ids.iter().any(|pinned| pinned == &id) {
                    self.pinned_session_ids.push(id.clone());
                }
                let changed = self.sessions.get(&id) != Some(&session);
                if changed {
                    if !self.session_order.iter().any(|row| row == &id) {
                        self.session_order.push(id.clone());
                    }
                    self.sessions.insert(id, session);
                }
                (changed, ProjectionInvalidation::SessionStream)
            }
            NavigationStreamEvent::SessionRemoved { session_id } => {
                let changed = self.sessions.remove(&session_id).is_some()
                    || self.session_order.iter().any(|row| row == &session_id);
                self.session_order.retain(|row| row != &session_id);
                self.search.hits.retain(|hit| hit.session_id != session_id);
                (changed, ProjectionInvalidation::SessionStream)
            }
            NavigationStreamEvent::SessionsRemoved { session_ids } => {
                let ids: HashSet<_> = session_ids.iter().collect();
                let before = self.sessions.len();
                self.sessions.retain(|id, _| !ids.contains(id));
                let order_before = self.session_order.len();
                self.session_order.retain(|id| !ids.contains(id));
                let hits_before = self.search.hits.len();
                self.search
                    .hits
                    .retain(|hit| !ids.contains(&hit.session_id));
                (
                    before != self.sessions.len()
                        || order_before != self.session_order.len()
                        || hits_before != self.search.hits.len(),
                    ProjectionInvalidation::SessionStream,
                )
            }
        };
        if changed {
            self.invalidate(cause);
        }
        changed
    }

    fn validate_rename(&self, target: &RenameTarget, draft: &str, busy: bool) -> RenameValidation {
        let trimmed = draft.trim().to_owned();
        let (stored_title, duplicate) = match target {
            RenameTarget::Workspace { workspace_id } => {
                let stored = self
                    .workspaces
                    .get(workspace_id)
                    .map(|workspace| workspace.title.as_str())
                    .unwrap_or_default();
                let duplicate = self
                    .workspaces
                    .values()
                    .any(|workspace| workspace.id != *workspace_id && workspace.title == trimmed);
                (stored, duplicate)
            }
            RenameTarget::Session { session_id } => {
                let stored = self
                    .sessions
                    .get(session_id)
                    .map(|session| session.title.as_str())
                    .unwrap_or_default();
                (stored, false)
            }
        };
        // Workspace rename follows the oracle's no-op/duplicate/empty guard.
        // Session rename has no client-side conflict rule and an unchanged
        // title is not blocked; an initially unnamed Session still requires a
        // non-empty draft.
        let unchanged_blocked =
            matches!(target, RenameTarget::Workspace { .. }) && trimmed == stored_title;
        RenameValidation {
            blocked: busy || trimmed.is_empty() || unchanged_blocked || duplicate,
            trimmed,
            duplicate,
        }
    }

    fn open_rename(&mut self, target: RenameTarget) -> bool {
        let title = match &target {
            RenameTarget::Workspace { workspace_id } => self
                .workspaces
                .get(workspace_id)
                .map(|workspace| workspace.title.clone()),
            RenameTarget::Session { session_id } => self
                .sessions
                .get(session_id)
                .map(|session| session.title.clone()),
        };
        let Some(title) = title else {
            self.diagnostic(format!("rename target missing: {}", target.id()));
            return false;
        };
        let mut dialog = RenameDialogState::new(target, title);
        dialog.validation = self.validate_rename(&dialog.target, &dialog.draft, dialog.busy);
        self.rename_dialog = Some(dialog);
        self.invalidate(ProjectionInvalidation::Dialog);
        true
    }

    /// Dispatch one user action. Pure state changes happen synchronously;
    /// backend operations are returned as effects. Invalid operations produce
    /// diagnostics, never silent loss.
    pub fn dispatch(&mut self, action: NavigationAction) -> Vec<NavigationEffect> {
        match action {
            NavigationAction::OpenSession { session_id } => {
                vec![NavigationEffect::OpenSession { session_id }]
            }
            NavigationAction::ForkSession { session_id, at_seq } => {
                vec![NavigationEffect::ForkSession {
                    session_id,
                    at_seq,
                    increase_title: true,
                }]
            }
            NavigationAction::OpenSessionPath { session_id } => {
                let path = self
                    .sessions
                    .get(&session_id)
                    .and_then(|session| session.cwd.clone());
                match path {
                    Some(path) => vec![NavigationEffect::OpenPath { session_id, path }],
                    None => {
                        self.diagnostic(format!("session path unavailable: {session_id}"));
                        Vec::new()
                    }
                }
            }
            NavigationAction::NewSession { workspace_id } => {
                vec![NavigationEffect::NewSession { workspace_id }]
            }
            NavigationAction::SetWorkspaceExpanded {
                workspace_id,
                expanded,
            } => {
                if expanded {
                    self.expanded.insert(workspace_id);
                } else {
                    self.expanded.remove(&workspace_id);
                }
                self.invalidate(ProjectionInvalidation::ControlStream);
                Vec::new()
            }
            NavigationAction::SearchChanged(query) => self.begin_search(query),
            NavigationAction::ClearSearch => self.clear_search(),
            NavigationAction::DeleteWorkspace { workspace_id } => {
                if !self.workspaces.contains_key(&workspace_id) {
                    self.diagnostic(format!("workspace delete target missing: {workspace_id}"));
                    return Vec::new();
                }
                let workspace_member_ids = self
                    .workspaces
                    .get(&workspace_id)
                    .map(|workspace| workspace.session_ids.clone())
                    .unwrap_or_default();
                let member_session_ids = if workspace_member_ids.is_empty() {
                    self.sessions
                        .values()
                        .filter(|session| session.workspace_id.as_deref() == Some(&workspace_id))
                        .map(|session| session.id.clone())
                        .collect()
                } else {
                    workspace_member_ids
                };
                vec![NavigationEffect::DeleteWorkspace {
                    workspace_id,
                    member_session_ids,
                }]
            }
            NavigationAction::InsertWorkspaceBefore {
                workspace_id,
                before_workspace_id,
            } => {
                if workspace_id == before_workspace_id.clone().unwrap_or_default() {
                    return Vec::new();
                }
                if !self.workspaces.contains_key(&workspace_id) {
                    self.diagnostic(format!("workspace reorder target missing: {workspace_id}"));
                    return Vec::new();
                }
                self.workspace_order.retain(|id| id != &workspace_id);
                let position = before_workspace_id
                    .as_ref()
                    .and_then(|before| self.workspace_order.iter().position(|id| id == before))
                    .unwrap_or(self.workspace_order.len());
                self.workspace_order.insert(position, workspace_id.clone());
                self.invalidate(ProjectionInvalidation::OptimisticEcho);
                vec![NavigationEffect::ReorderWorkspace {
                    workspace_id,
                    before_workspace_id,
                }]
            }
            NavigationAction::InsertSessionBefore {
                workspace_id,
                session_id,
                before_session_id,
            } => {
                if session_id == before_session_id.clone().unwrap_or_default() {
                    return Vec::new();
                }
                if !self.sessions.contains_key(&session_id) {
                    self.diagnostic(format!("session reorder target missing: {session_id}"));
                    return Vec::new();
                }
                let Some(workspace) = self.workspaces.get_mut(&workspace_id) else {
                    self.diagnostic(format!("session reorder workspace missing: {workspace_id}"));
                    return Vec::new();
                };
                if !workspace.session_ids.iter().any(|id| id == &session_id) {
                    self.diagnostic(format!(
                        "session {session_id} is not accounted to workspace {workspace_id}"
                    ));
                    return Vec::new();
                }
                workspace.session_ids.retain(|id| id != &session_id);
                let position = before_session_id
                    .as_ref()
                    .and_then(|before| workspace.session_ids.iter().position(|id| id == before))
                    .unwrap_or(workspace.session_ids.len());
                workspace.session_ids.insert(position, session_id.clone());
                self.invalidate(ProjectionInvalidation::OptimisticEcho);
                vec![NavigationEffect::ReorderSession {
                    workspace_id,
                    session_id,
                    before_session_id,
                }]
            }
            NavigationAction::ArchiveSession {
                session_id,
                stop_activity,
            } => vec![NavigationEffect::ArchiveSession {
                session_id,
                stop_activity,
            }],
            NavigationAction::UnarchiveSession { session_id } => {
                vec![NavigationEffect::UnarchiveSession { session_id }]
            }
            NavigationAction::PinSession { session_id } => {
                vec![NavigationEffect::PinSession { session_id }]
            }
            NavigationAction::UnpinSession { session_id } => {
                vec![NavigationEffect::UnpinSession { session_id }]
            }
            NavigationAction::OpenRename(target) => {
                self.open_rename(target);
                Vec::new()
            }
            NavigationAction::RenameDraftChanged(draft) => {
                let state = self.rename_dialog.as_mut().map(|dialog| {
                    dialog.draft = draft;
                    dialog.error = None;
                    (dialog.target.clone(), dialog.draft.clone(), dialog.busy)
                });
                if let Some((target, draft, busy)) = state {
                    let validation = self.validate_rename(&target, &draft, busy);
                    if let Some(dialog) = &mut self.rename_dialog {
                        dialog.validation = validation;
                    }
                    self.invalidate(ProjectionInvalidation::Dialog);
                }
                Vec::new()
            }
            NavigationAction::SubmitRename => {
                let submission = self.rename_dialog.as_mut().and_then(|dialog| {
                    if dialog.validation.blocked {
                        None
                    } else {
                        dialog.busy = true;
                        Some((dialog.target.clone(), dialog.validation.trimmed.clone()))
                    }
                });
                let Some((target, title)) = submission else {
                    return Vec::new();
                };
                self.invalidate(ProjectionInvalidation::Dialog);
                match target {
                    RenameTarget::Workspace { workspace_id } => {
                        vec![NavigationEffect::RenameWorkspace {
                            workspace_id,
                            title,
                        }]
                    }
                    RenameTarget::Session { session_id } => {
                        vec![NavigationEffect::RenameSession { session_id, title }]
                    }
                }
            }
            NavigationAction::CancelRename => {
                if self.rename_dialog.take().is_some() {
                    self.invalidate(ProjectionInvalidation::Dialog);
                }
                Vec::new()
            }
        }
    }

    fn begin_search(&mut self, query: String) -> Vec<NavigationEffect> {
        let trimmed = query.trim().to_owned();
        self.search.generation += 1;
        self.search.query = trimmed.clone();
        self.search.error = None;
        self.search.hits.clear();
        self.search.searching = !trimmed.is_empty();
        self.invalidate(ProjectionInvalidation::Search);
        if trimmed.is_empty() {
            vec![NavigationEffect::CancelSearch {
                generation: self.search.generation,
            }]
        } else {
            vec![NavigationEffect::SearchSessions {
                query: trimmed,
                generation: self.search.generation,
            }]
        }
    }

    fn clear_search(&mut self) -> Vec<NavigationEffect> {
        self.begin_search(String::new())
    }

    /// Apply host search results only for the live generation. Stale responses
    /// are invalidation-neutral, matching the oracle race rule.
    pub fn apply_search_results(&mut self, generation: u64, hits: Vec<SessionSearchHit>) -> bool {
        if generation != self.search.generation || self.search.query.is_empty() {
            return false;
        }
        self.search.hits = hits.into_iter().take(SESSION_SEARCH_RESULT_LIMIT).collect();
        self.search.has_more = self.search.hits.len() == SESSION_SEARCH_RESULT_LIMIT;
        self.search.searching = false;
        self.search.error = None;
        self.invalidate(ProjectionInvalidation::Search);
        true
    }

    pub fn apply_search_error(&mut self, generation: u64, message: String) -> bool {
        if generation != self.search.generation {
            return false;
        }
        self.search.searching = false;
        self.search.error = Some(message);
        self.invalidate(ProjectionInvalidation::Search);
        true
    }

    /// Settle a backend effect. Success for rename consumes the dialog; failure
    /// keeps it open with an actionable error. Reorder rejection replaces the
    /// optimistic order with committed backend order.
    pub fn apply_action_result(&mut self, result: NavigationActionResult) -> bool {
        match result {
            NavigationActionResult::RenameSucceeded { target } => {
                if self
                    .rename_dialog
                    .as_ref()
                    .is_some_and(|dialog| dialog.target == target)
                {
                    self.rename_dialog = None;
                    self.invalidate(ProjectionInvalidation::Dialog);
                    true
                } else {
                    false
                }
            }
            NavigationActionResult::RenameFailed { target, message } => {
                let state = self.rename_dialog.as_mut().and_then(|dialog| {
                    if dialog.target == target {
                        dialog.busy = false;
                        dialog.error = Some(message);
                        Some((dialog.target.clone(), dialog.draft.clone(), dialog.busy))
                    } else {
                        None
                    }
                });
                if let Some((target, draft, busy)) = state {
                    let validation = self.validate_rename(&target, &draft, busy);
                    if let Some(dialog) = &mut self.rename_dialog {
                        dialog.validation = validation;
                    }
                    self.invalidate(ProjectionInvalidation::Dialog);
                    return true;
                }
                false
            }
            NavigationActionResult::DeleteFailed {
                workspace_id,
                message,
            } => {
                self.diagnostic(format!(
                    "workspace delete failed for {workspace_id}: {message}"
                ));
                true
            }
            NavigationActionResult::ReorderRejected {
                workspace_id,
                order,
            } => {
                if !self.workspaces.contains_key(&workspace_id) {
                    return false;
                }
                self.workspace_order = reconcile_order(&order, &self.workspaces);
                self.invalidate(ProjectionInvalidation::WorkspaceStream);
                true
            }
        }
    }

    fn session_row(session: &SessionRecord) -> SessionRow {
        SessionRow {
            id: session.id.clone(),
            title: session.title.clone(),
            archived: session.archived,
            pinned: session.pinned,
            unread: session.unread,
            running: session.running,
            can_reorder: !session.archived,
            cwd: session.cwd.clone(),
        }
    }

    /// Produce the current continuous sidebar projection. During active search,
    /// remote hit order is authoritative and hits not yet present as Session
    /// records remain visible with their returned titles.
    pub fn projection(&self) -> SidebarProjection {
        let search_active = !self.search.query.is_empty();
        let hit_order: Vec<_> = self
            .search
            .hits
            .iter()
            .map(|hit| hit.session_id.clone())
            .collect();
        let visible_sessions = if search_active {
            let mut records: Vec<SessionRecord> = self
                .search
                .hits
                .iter()
                .map(|hit| {
                    self.sessions
                        .get(&hit.session_id)
                        .cloned()
                        .unwrap_or_else(|| SessionRecord {
                            id: hit.session_id.clone(),
                            title: hit.title.clone().unwrap_or_else(|| hit.session_id.clone()),
                            workspace_id: hit.workspace_id.clone(),
                            cwd: None,
                            created_at: 0,
                            updated_at: 0,
                            activity_at: 0,
                            archived: false,
                            pinned: false,
                            unread: false,
                            running: false,
                            continuation_of: None,
                        })
                })
                .collect();
            records.sort_by_key(|record| {
                hit_order
                    .iter()
                    .position(|id| id == &record.id)
                    .unwrap_or(usize::MAX)
            });
            records
        } else {
            self.sessions.values().cloned().collect()
        };

        let accounted_ids: HashSet<&str> = self
            .workspace_order
            .iter()
            .filter_map(|id| self.workspaces.get(id))
            .flat_map(|workspace| workspace.session_ids.iter().map(String::as_str))
            .collect();
        let mut rows = Vec::new();
        for (position, workspace_id) in self.workspace_order.iter().enumerate() {
            let Some(workspace) = self.workspaces.get(workspace_id) else {
                continue;
            };
            let members: Vec<_> = visible_sessions
                .iter()
                .filter(|session| {
                    workspace.session_ids.iter().any(|id| id == &session.id)
                        || (workspace.session_ids.is_empty()
                            && !accounted_ids.contains(session.id.as_str())
                            && session.workspace_id.as_deref() == Some(workspace_id))
                })
                .collect();
            let ordered = if search_active {
                members
            } else {
                sort_sessions(members, &self.session_order, &self.pinned_session_ids)
            };
            let session_rows: Vec<_> = ordered
                .iter()
                .map(|session| Self::session_row(session))
                .collect();
            let archived_sessions = session_rows.iter().filter(|row| row.archived).count();
            rows.push(WorkspaceRow {
                id: workspace.id.clone(),
                title: workspace.title.clone(),
                path: workspace.path.clone(),
                expanded: self.expanded.contains(&workspace.id),
                position,
                sessions: session_rows,
                archived_sessions,
            });
        }
        let ungrouped_records: Vec<_> = visible_sessions
            .iter()
            .filter(|session| {
                !accounted_ids.contains(session.id.as_str())
                    && (session.workspace_id.is_none()
                        || !self
                            .workspace_order
                            .iter()
                            .any(|id| Some(id) == session.workspace_id.as_ref()))
            })
            .collect();
        let ungrouped_ordered = if search_active {
            ungrouped_records
        } else {
            sort_sessions(
                ungrouped_records,
                &self.session_order,
                &self.pinned_session_ids,
            )
        };
        let ungrouped: Vec<_> = ungrouped_ordered
            .iter()
            .map(|session| Self::session_row(session))
            .collect();
        let visible_sessions =
            rows.iter().map(|row| row.sessions.len()).sum::<usize>() + ungrouped.len();
        SidebarProjection {
            revision: self.revision,
            rows,
            ungrouped,
            total_sessions: self.sessions.len(),
            visible_sessions,
            query: self.search.query.clone(),
            searching: self.search.searching,
        }
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Render the accessible rename dialog as browser markup. The host adapter
/// binds input/submit/cancel events to [`NavigationAction`]; this function owns
/// the invariant accessibility wiring and escaped value presentation.
pub fn render_rename_dialog(dialog: &RenameDialogState) -> String {
    let noun = match dialog.target {
        RenameTarget::Workspace { .. } => "workspace",
        RenameTarget::Session { .. } => "session",
    };
    let error = dialog.error.clone().unwrap_or_else(|| {
        if dialog.validation.duplicate {
            "A workspace with this name already exists".into()
        } else {
            String::new()
        }
    });
    let described_by = if error.is_empty() {
        dialog.description_id.clone()
    } else {
        format!("{} {}", dialog.description_id, dialog.error_id)
    };
    format!(
        "<div class=\"dsh-rename-dialog-backdrop\"><section id=\"{}\" class=\"dsh-rename-dialog\" role=\"dialog\" aria-modal=\"true\" aria-labelledby=\"{}\"><h2 id=\"{}\">Rename {}</h2><p id=\"{}\">Choose a new display name.</p><label for=\"{}\">Name</label><input id=\"{}\" value=\"{}\" aria-describedby=\"{}\" aria-invalid=\"{}\"{} /><div id=\"{}\" class=\"dsh-rename-error\" role=\"alert\">{}</div><div class=\"dsh-rename-actions\"><button type=\"button\" data-action=\"cancel\">Cancel</button><button type=\"submit\" data-action=\"submit\"{}>Rename</button></div></section></div>",
        escape_html(&dialog.dialog_id),
        escape_html(&dialog.label_id),
        escape_html(&dialog.label_id),
        noun,
        escape_html(&dialog.description_id),
        escape_html(&dialog.input_id),
        escape_html(&dialog.input_id),
        escape_html(&dialog.draft),
        escape_html(&described_by),
        (!error.is_empty()).to_string(),
        if dialog.busy { " disabled" } else { "" },
        escape_html(&dialog.error_id),
        escape_html(&error),
        if dialog.busy || dialog.validation.blocked {
            " disabled"
        } else {
            ""
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(id: &str, title: &str) -> WorkspaceRecord {
        WorkspaceRecord {
            id: id.into(),
            title: title.into(),
            path: Some(format!("/tmp/{id}")),
            session_ids: Vec::new(),
            created_at: 1,
            updated_at: 1,
        }
    }

    fn session(id: &str, workspace: Option<&str>, title: &str) -> SessionRecord {
        SessionRecord {
            id: id.into(),
            title: title.into(),
            workspace_id: workspace.map(str::to_owned),
            cwd: Some(format!("/tmp/{id}")),
            created_at: 1,
            updated_at: 1,
            activity_at: 2,
            archived: false,
            pinned: false,
            unread: false,
            running: false,
            continuation_of: None,
        }
    }

    #[test]
    fn reorder_is_immediate_and_rejection_restores_committed_order() {
        let mut controller = NavigationController::new();
        controller.replace_baseline(SidebarBaseline {
            workspaces: vec![workspace("a", "A"), workspace("b", "B")],
            workspace_order: vec!["a".into(), "b".into()],
            sessions: vec![],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        let effects = controller.dispatch(NavigationAction::InsertWorkspaceBefore {
            workspace_id: "b".into(),
            before_workspace_id: Some("a".into()),
        });
        assert_eq!(
            effects,
            vec![NavigationEffect::ReorderWorkspace {
                workspace_id: "b".into(),
                before_workspace_id: Some("a".into())
            }]
        );
        assert_eq!(controller.projection().rows[0].id, "b");
        controller.apply_action_result(NavigationActionResult::ReorderRejected {
            workspace_id: "b".into(),
            order: vec!["a".into(), "b".into()],
        });
        assert_eq!(controller.projection().rows[0].id, "a");
    }

    #[test]
    fn stale_search_generation_is_invalid() {
        let mut controller = NavigationController::new();
        let first = controller.dispatch(NavigationAction::SearchChanged("alp".into()));
        assert_eq!(
            first,
            vec![NavigationEffect::SearchSessions {
                query: "alp".into(),
                generation: 1
            }]
        );
        controller.dispatch(NavigationAction::SearchChanged("beta".into()));
        assert!(!controller.apply_search_results(
            1,
            vec![SessionSearchHit {
                session_id: "s".into(),
                snippet: Some("stale".into()),
                title: Some("stale".into()),
                workspace_id: None,
                rank: 0,
                excerpt: None,
            }]
        ));
        assert!(controller.search_state().hits.is_empty());
    }

    #[test]
    fn rename_dialog_is_accessible_and_rejects_duplicate_workspace_titles() {
        let mut controller = NavigationController::new();
        controller.replace_baseline(SidebarBaseline {
            workspaces: vec![workspace("a", "Alpha"), workspace("b", "Beta")],
            workspace_order: vec!["a".into(), "b".into()],
            sessions: vec![],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        controller.dispatch(NavigationAction::OpenRename(RenameTarget::Workspace {
            workspace_id: "a".into(),
        }));
        controller.dispatch(NavigationAction::RenameDraftChanged("Beta".into()));
        let dialog = controller.rename_dialog().unwrap();
        assert!(dialog.validation.duplicate);
        assert!(dialog.validation.blocked);
        assert_eq!(dialog.label_id, "dsh-rename-label-a");
        assert!(
            controller
                .dispatch(NavigationAction::SubmitRename)
                .is_empty()
        );
        controller.dispatch(NavigationAction::RenameDraftChanged("Gamma".into()));
        assert_eq!(
            controller.dispatch(NavigationAction::SubmitRename),
            vec![NavigationEffect::RenameWorkspace {
                workspace_id: "a".into(),
                title: "Gamma".into()
            }]
        );
    }

    #[test]
    fn delete_fork_and_open_path_emit_complete_backend_effects() {
        let mut controller = NavigationController::new();
        controller.replace_baseline(SidebarBaseline {
            workspaces: vec![workspace("w", "Work")],
            workspace_order: vec!["w".into()],
            sessions: vec![session("s", Some("w"), "Session")],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        assert_eq!(
            controller.dispatch(NavigationAction::DeleteWorkspace {
                workspace_id: "w".into()
            }),
            vec![NavigationEffect::DeleteWorkspace {
                workspace_id: "w".into(),
                member_session_ids: vec!["s".into()]
            }]
        );
        assert_eq!(
            controller.dispatch(NavigationAction::ForkSession {
                session_id: "s".into(),
                at_seq: Some(4)
            }),
            vec![NavigationEffect::ForkSession {
                session_id: "s".into(),
                at_seq: Some(4),
                increase_title: true
            }]
        );
        assert_eq!(
            controller.dispatch(NavigationAction::OpenSessionPath {
                session_id: "s".into()
            }),
            vec![NavigationEffect::OpenPath {
                session_id: "s".into(),
                path: "/tmp/s".into()
            }]
        );
    }

    #[test]
    fn continuous_archived_pinned_frames_reconcile_complete_sets() {
        let mut controller = NavigationController::new();
        let mut owning_workspace = workspace("w", "Work");
        owning_workspace.session_ids = vec!["s".into()];
        controller.replace_baseline(SidebarBaseline {
            workspaces: vec![owning_workspace],
            workspace_order: vec!["w".into()],
            sessions: vec![session("s", Some("w"), "Session")],
            archived_session_ids: vec!["s".into()],
            pinned_session_ids: vec!["s".into()],
        });
        let projection = controller.projection();
        assert!(projection.rows[0].sessions[0].archived);
        assert!(projection.rows[0].sessions[0].pinned);
        assert!(controller.apply_stream_event(NavigationStreamEvent::ArchivedSessions(Vec::new())));
        assert!(controller.apply_stream_event(NavigationStreamEvent::PinnedSessions(Vec::new())));
        let projection = controller.projection();
        assert!(!projection.rows[0].sessions[0].archived);
        assert!(!projection.rows[0].sessions[0].pinned);
    }

    #[test]
    fn session_reorder_uses_workspace_membership_and_emits_oracle_request() {
        let mut controller = NavigationController::new();
        let mut owning_workspace = workspace("w", "Work");
        owning_workspace.session_ids = vec!["a".into(), "b".into()];
        controller.replace_baseline(SidebarBaseline {
            workspaces: vec![owning_workspace],
            workspace_order: vec!["w".into()],
            sessions: vec![session("a", Some("w"), "A"), session("b", Some("w"), "B")],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        assert_eq!(
            controller.dispatch(NavigationAction::InsertSessionBefore {
                workspace_id: "w".into(),
                session_id: "b".into(),
                before_session_id: Some("a".into()),
            }),
            vec![NavigationEffect::ReorderSession {
                workspace_id: "w".into(),
                session_id: "b".into(),
                before_session_id: Some("a".into())
            }]
        );
        assert_eq!(
            controller.workspaces["w"].session_ids,
            vec!["b".to_owned(), "a".to_owned()]
        );
    }

    struct ForkBackend;

    impl BrowserNavigationBackend for ForkBackend {
        fn fork_session(
            &self,
            session_id: SessionId,
            at_seq: Option<i64>,
            increase_title: bool,
        ) -> NavigationFuture<'_, Result<SessionId, String>> {
            Box::pin(async move {
                assert_eq!(session_id, "s");
                assert_eq!(at_seq, Some(4));
                assert!(increase_title);
                Ok("forked".to_owned())
            })
        }
    }

    #[test]
    fn effect_executor_preserves_fork_outcome_identity() {
        let outcome = dsh_prelude::futures::executor::block_on(execute_navigation_effect(
            &ForkBackend,
            &NavigationEffect::ForkSession {
                session_id: "s".into(),
                at_seq: Some(4),
                increase_title: true,
            },
        ))
        .unwrap();
        assert_eq!(
            outcome,
            NavigationEffectOutcome::SessionForked {
                session_id: "forked".into()
            }
        );
    }

    #[test]
    fn rename_dialog_markup_binds_accessibility_ids_and_escapes_draft() {
        let mut controller = NavigationController::new();
        controller.replace_baseline(SidebarBaseline {
            workspaces: vec![workspace("a", "Alpha")],
            workspace_order: vec!["a".into()],
            sessions: vec![],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        controller.dispatch(NavigationAction::OpenRename(RenameTarget::Workspace {
            workspace_id: "a".into(),
        }));
        controller.dispatch(NavigationAction::RenameDraftChanged("<x>".into()));
        let html = render_rename_dialog(controller.rename_dialog().unwrap());
        assert!(html.contains("role=\"dialog\""));
        assert!(html.contains("aria-labelledby=\"dsh-rename-label-a\""));
        assert!(html.contains("aria-describedby=\"dsh-rename-description-a\""));
        assert!(html.contains("value=\"&lt;x&gt;\""));
    }
}
