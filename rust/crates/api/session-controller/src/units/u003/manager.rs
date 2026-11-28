//! Host catalog manager: lazy Session instances, durable projection caches,
//! ordered list snapshots, and host-event sinks.
//!
//! Rust port of `client/sessions/manager.ts`.  The manager keeps projection
//! stores alive independently of resident Sessions so list rows, titles, and
//! subagent catalogs converge on the same sequenced values.

use super::events::Listener;
use super::projections::ProjectionValueStore;
use super::remote::{CancelToken, SessionRemotes};
use super::session::{Session, SessionOptions};
use super::wire::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::sync::Mutex as AsyncMutex;

type Subscription = Box<dyn Fn() + Send + Sync + 'static>;

/// Acquisition target accepted by the reference allocator: a known session id
/// or a durable direct-parent subagent address.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionTarget {
    Session(SessionId),
    Subagent(SubagentAddress),
}

/// List arrival lifecycle, orthogonal to the pull-activity state axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionListPhase {
    #[default]
    Pending,
    Ready,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListPullState {
    #[default]
    Idle,
    Loading,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectionLoadState {
    #[default]
    Idle,
    Loading,
    Ready,
    MigrationRequired,
    Error,
}

/// Projection values plus the lifecycle of their explicit baseline read.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionProjectionSnapshot {
    pub values: SessionProjectionValues,
    pub state: ProjectionLoadState,
    pub error: Option<RemoteFailure>,
}

/// One flattened session-list row with lineage depth.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionListEntry {
    pub session_id: SessionId,
    pub title: Option<String>,
    pub updated_at: i64,
    pub running: bool,
    pub blank: bool,
    pub parent_session_id: Option<SessionId>,
    pub origin: Option<SessionOrigin>,
    pub format_status: Option<SessionFormatStatus>,
    pub cwd: Option<String>,
    pub projection_values: Option<SessionProjectionValues>,
    pub depth: usize,
}

/// Immutable session-list snapshot consumed by GPUI list views.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionListSnapshot {
    pub items: Vec<SessionListEntry>,
    pub state: ListPullState,
    pub phase: SessionListPhase,
    pub error: Option<RemoteFailure>,
    pub projections_by_session: HashMap<SessionId, SessionProjectionSnapshot>,
}

#[derive(Clone, Debug)]
enum SessionListMutation {
    Upsert(SessionSummary),
    Placeholder(SessionSummary),
    Remove(SessionId),
    Status {
        session_id: SessionId,
        running: bool,
        agent_available: bool,
    },
    Activity {
        session_id: SessionId,
        updated_at: i64,
    },
    Engaged(SessionId),
}

#[derive(Default)]
struct ManagerState {
    sessions: HashMap<SessionId, Arc<Session>>,
    engaged_sessions: HashSet<SessionId>,
    disposed: bool,
    projection_stores: HashMap<SessionId, ProjectionValueStore>,
    projection_subscriptions: HashMap<SessionId, Subscription>,
    summaries: Vec<SessionSummary>,
    list_state: ListPullState,
    list_phase: SessionListPhase,
    list_error: Option<RemoteFailure>,
    list_mutations: Option<Vec<SessionListMutation>>,
    list_generation: u64,
    addresses: HashMap<SessionId, SubagentAddress>,
    projection_loads: HashMap<SessionId, (ProjectionLoadState, Option<RemoteFailure>)>,
    projection_cancel: HashMap<SessionId, CancelToken>,
}

/// Host catalog, projection-store cluster, and resident Session instances.
pub struct SessionManager {
    remote: SessionRemotes,
    state: Mutex<ManagerState>,
    listeners: Mutex<Vec<Listener>>,
    snapshot_cache: Mutex<Option<SessionListSnapshot>>,
    list_lock: AsyncMutex<()>,
    projection_lock: AsyncMutex<()>,
}

impl SessionManager {
    /// Construct an empty manager; no pull begins until [`refresh_list`](Self::refresh_list).
    pub fn new(remote: SessionRemotes) -> Arc<Self> {
        Arc::new(Self {
            remote,
            state: Mutex::new(ManagerState::default()),
            listeners: Mutex::new(Vec::new()),
            snapshot_cache: Mutex::new(None),
            list_lock: AsyncMutex::new(()),
            projection_lock: AsyncMutex::new(()),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ManagerState> {
        self.state.lock().expect("session manager lock poisoned")
    }

    fn mark_dirty(&self) {
        *self
            .snapshot_cache
            .lock()
            .expect("manager snapshot lock poisoned") = None;
        let listeners = self
            .listeners
            .lock()
            .expect("manager listeners lock poisoned")
            .clone();
        for listener in listeners {
            listener();
        }
    }

    /// Subscribe to list invalidation; dropping the returned closure unsubscribes only when invoked.
    pub fn subscribe(self: &Arc<Self>, listener: Listener) -> Subscription {
        self.listeners
            .lock()
            .expect("manager listeners lock poisoned")
            .push(listener.clone());
        let this = Arc::clone(self);
        Box::new(move || {
            this.listeners
                .lock()
                .expect("manager listeners lock poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        })
    }

    /// Resolve an acquisition target without materializing a Session.
    pub fn resolve_target(self: &Arc<Self>, target: SessionTarget) -> Result<SessionId, String> {
        let (id, explicit) = match target {
            SessionTarget::Session(id) => (id, None),
            SessionTarget::Subagent(address) => (address.child_session_id.clone(), Some(address)),
        };
        let address = explicit.clone().or_else(|| self.subagent_address(&id));
        {
            let mut state = self.lock();
            if explicit.is_none()
                && !state.sessions.contains_key(&id)
                && !state
                    .summaries
                    .iter()
                    .any(|summary| summary.session_id == id)
                && address.is_none()
            {
                return Err(format!("sessions.retain: unknown session {id}"));
            }
            if let Some(address) = &address {
                state.addresses.insert(id.clone(), address.clone());
            }
        }
        if let Some(session) = self.lock().sessions.get(&id).cloned() {
            session.configure_subagent(address);
        }
        Ok(id)
    }

    /// Resolve a child address from retained metadata, catalogs, then list evidence.
    pub fn subagent_address(&self, session_id: &SessionId) -> Option<SubagentAddress> {
        let state = self.lock();
        if let Some(retained) = state.addresses.get(session_id) {
            return Some(retained.clone());
        }
        for (parent_session_id, store) in &state.projection_stores {
            if let Some(children) = store
                .values()
                .get("subagentCatalog")
                .and_then(Value::as_array)
            {
                for child in children {
                    if child.get("id").and_then(Value::as_str) == Some(session_id.as_str())
                        && child.get("mode").and_then(Value::as_str) != Some("external")
                    {
                        return Some(SubagentAddress {
                            parent_session_id: parent_session_id.clone(),
                            child_session_id: session_id.clone(),
                            mode: parse_subagent_mode(child.get("mode").and_then(Value::as_str)),
                        });
                    }
                }
            }
        }
        let summary = state
            .summaries
            .iter()
            .find(|summary| &summary.session_id == session_id)?;
        if summary.origin != Some(SessionOrigin::Subagent) {
            return None;
        }
        summary
            .parent_session_id
            .clone()
            .map(|parent_session_id| SubagentAddress {
                parent_session_id,
                child_session_id: session_id.clone(),
                mode: SubagentMode::Unknown,
            })
    }

    /// Return the resident instance or lazily construct one without opening history.
    pub fn get(self: &Arc<Self>, session_id: SessionId) -> Arc<Session> {
        if let Some(session) = self.lock().sessions.get(&session_id).cloned() {
            return session;
        }
        let session = self.create_session(session_id.clone());
        let (summary, catalogued_child) = {
            let mut state = self.lock();
            state.sessions.insert(session_id.clone(), session.clone());
            let summary = state
                .summaries
                .iter()
                .find(|summary| summary.session_id == session_id)
                .cloned();
            let catalogued_child = state.addresses.get(&session_id).and_then(|address| {
                state
                    .projection_stores
                    .get(&address.parent_session_id)
                    .and_then(|store| {
                        store
                            .values()
                            .get("subagentCatalog")
                            .and_then(Value::as_array)
                            .and_then(|children| {
                                children
                                    .iter()
                                    .find(|child| {
                                        child.get("id").and_then(Value::as_str)
                                            == Some(session_id.as_str())
                                            && child.get("mode").and_then(Value::as_str)
                                                != Some("external")
                                    })
                                    .cloned()
                            })
                    })
            });
            (summary, catalogued_child)
        };
        if let Some(summary) = summary {
            let engaged = self.lock().engaged_sessions.contains(&session_id);
            session.handle_blank(summary.blank && !engaged);
            session.handle_running(summary.running);
        } else if catalogued_child.is_some() {
            session.handle_blank(false);
            session.handle_running(false);
        } else {
            session.handle_blank(true);
        }
        session
    }

    fn create_session(self: &Arc<Self>, session_id: SessionId) -> Arc<Session> {
        let address = self.lock().addresses.get(&session_id).cloned();
        let projections = self.projection_store(&session_id);
        let weak = Arc::downgrade(self);
        Session::new(
            session_id,
            self.remote.clone(),
            SessionOptions {
                address,
                projections: Some(projections),
                on_engaged: Some(Arc::new(move |engaged| {
                    if let Some(manager) = weak.upgrade() {
                        manager.handle_engaged(&engaged);
                    }
                })),
            },
        )
    }

    fn handle_engaged(self: &Arc<Self>, session_id: &SessionId) {
        let mut state = self.lock();
        if state.disposed || !retained_ids(&state).contains(session_id) {
            return;
        }
        if state.engaged_sessions.insert(session_id.clone()) {
            apply_and_record_locked(&mut state, SessionListMutation::Engaged(session_id.clone()));
        }
        let session = state.sessions.get(session_id).cloned();
        drop(state);
        if let Some(session) = session {
            session.handle_blank(false);
        }
        self.mark_dirty();
    }

    /// Withdraw an exact instance before running its stream teardown.
    pub async fn drop_session(&self, session_id: &SessionId, expected: &Arc<Session>) {
        let session = {
            let mut state = self.lock();
            match state.sessions.get(session_id) {
                Some(session) if Arc::ptr_eq(session, expected) => {
                    let session = session.clone();
                    state.sessions.remove(session_id);
                    state.addresses.remove(session_id);
                    let retained = retained_ids(&state);
                    if !retained.contains(session_id) {
                        state.engaged_sessions.remove(session_id);
                    }
                    Some(session)
                }
                _ => None,
            }
        };
        if let Some(session) = session {
            session.dispose().await;
        }
    }

    /// Stop catalog activity and dispose every resident Session.
    pub async fn dispose(self: &Arc<Self>) {
        let sessions = {
            let mut state = self.lock();
            state.disposed = true;
            state.list_mutations = None;
            state.list_generation += 1;
            state.engaged_sessions.clear();
            for token in state.projection_cancel.values() {
                token.cancel();
            }
            state.projection_cancel.clear();
            state.addresses.clear();
            state
                .sessions
                .drain()
                .map(|(_, session)| session)
                .collect::<Vec<_>>()
        };
        futures::future::join_all(
            sessions
                .into_iter()
                .map(|session| async move { session.dispose().await }),
        )
        .await;
    }

    /// Resident per-session projection store (create-on-demand; outlives instantiation).
    pub fn projection_store(self: &Arc<Self>, session_id: &SessionId) -> ProjectionValueStore {
        if let Some(store) = self.lock().projection_stores.get(session_id) {
            return store.clone();
        }
        let store = ProjectionValueStore::new();
        let weak = Arc::downgrade(self);
        let watched = session_id.clone();
        let projections = store.clone();
        let subscription = store.subscribe_any(Arc::new(move || {
            let Some(manager) = weak.upgrade() else {
                return;
            };
            let blank_false = projections
                .values()
                .get("sessionListMetadata")
                .and_then(|metadata| metadata.get("blank"))
                .and_then(Value::as_bool)
                == Some(false);
            if blank_false {
                if let Some(session) = manager.lock().sessions.get(&watched).cloned() {
                    session.handle_blank(false);
                }
            }
            manager.mark_dirty();
        }));
        let mut state = self.lock();
        state
            .projection_stores
            .insert(session_id.clone(), store.clone());
        state
            .projection_subscriptions
            .insert(session_id.clone(), subscription);
        store
    }

    /// Read projections without starting migration; retry failed or migration-deferred reads.
    pub async fn refresh_projections(self: &Arc<Self>, session_id: SessionId) {
        let _permit = self.projection_lock.lock().await;
        {
            let state = self.lock();
            if state.disposed
                || matches!(
                    state.projection_loads.get(&session_id),
                    Some((ProjectionLoadState::Ready, _))
                )
            {
                return;
            }
        }
        let store = self.projection_store(&session_id);
        let initial_values = store.values();
        let token = CancelToken::new();
        {
            let mut state = self.lock();
            state
                .projection_loads
                .insert(session_id.clone(), (ProjectionLoadState::Loading, None));
            state
                .projection_cancel
                .insert(session_id.clone(), token.clone());
        }
        self.mark_dirty();
        let result = self
            .remote
            .session
            .projections(
                SessionProjectionsRequest {
                    session_id: session_id.clone(),
                },
                Some(token.clone()),
            )
            .await;
        if token.is_cancelled() {
            return;
        }
        {
            let mut state = self.lock();
            state.projection_cancel.remove(&session_id);
            match &result {
                Ok(value) => {
                    if let Some(value) = value {
                        match value {
                            SessionProjectionsValue::Sequenced { as_of_seq, values } => {
                                store.seed(&SessionProjectionBaseline {
                                    as_of_seq: *as_of_seq,
                                    values: values.clone(),
                                });
                            }
                            SessionProjectionsValue::MigrationRequired { values } => {
                                store.apply_cached(values)
                            }
                        }
                    } else if store.values() == initial_values {
                        store.clear();
                    }
                    let load_state = if matches!(
                        value,
                        Some(SessionProjectionsValue::MigrationRequired { .. })
                    ) {
                        ProjectionLoadState::MigrationRequired
                    } else {
                        ProjectionLoadState::Ready
                    };
                    state
                        .projection_loads
                        .insert(session_id.clone(), (load_state, None));
                }
                Err(error) => {
                    state.projection_loads.insert(
                        session_id.clone(),
                        (ProjectionLoadState::Error, Some(error.clone())),
                    );
                }
            }
        }
        self.mark_dirty();
    }

    /// Full refresh through `session.list`; concurrent callers coalesce behind the active pull.
    pub async fn refresh_list(self: &Arc<Self>) {
        let generation_before = self.lock().list_generation;
        let _permit = self.list_lock.lock().await;
        let (generation, established, phase) = {
            let mut state = self.lock();
            if state.disposed
                || (state.list_generation != generation_before && state.list_mutations.is_none())
            {
                return;
            }
            state.list_state = ListPullState::Loading;
            state.list_error = None;
            state.list_mutations = Some(Vec::new());
            (
                state.list_generation,
                state.summaries.clone(),
                state.list_phase,
            )
        };
        self.mark_dirty();
        let result = self
            .remote
            .session
            .list(SessionListRequest::default())
            .await;
        let mut notify = false;
        {
            let mut state = self.lock();
            if !state.disposed
                && state.list_generation == generation
                && state.list_mutations.is_some()
            {
                notify = true;
                // Completion also ends single-flight identity: callers already queued
                // behind this pull observe the generation edge and return without a duplicate pull.
                state.list_generation += 1;
                match result {
                    Ok(value) => {
                        let baseline = if phase == SessionListPhase::Pending {
                            value.items.clone()
                        } else {
                            merge_ordered_baseline(&established, &value.items)
                        };
                        let mutations = state.list_mutations.take().unwrap_or_default();
                        let removed_since_pull: HashSet<SessionId> = mutations
                            .iter()
                            .filter_map(|mutation| match mutation {
                                SessionListMutation::Remove(id) => Some(id.clone()),
                                _ => None,
                            })
                            .collect();
                        for summary in &baseline {
                            if summary.running && !removed_since_pull.contains(&summary.session_id)
                            {
                                state.engaged_sessions.insert(summary.session_id.clone());
                            }
                        }
                        let mut summaries = baseline;
                        for mutation in mutations {
                            summaries = apply_mutation(summaries, mutation);
                        }
                        state.summaries = summaries;
                        let retained = retained_ids(&state);
                        state.engaged_sessions.retain(|id| retained.contains(id));
                        state.list_state = ListPullState::Idle;
                        state.list_phase = SessionListPhase::Ready;
                        for summary in state.summaries.clone() {
                            if let Some(session) = state.sessions.get(&summary.session_id) {
                                session.handle_blank(
                                    summary.blank
                                        && !state.engaged_sessions.contains(&summary.session_id),
                                );
                                session.handle_running(summary.running);
                            }
                        }
                        let blocks = value
                            .items
                            .iter()
                            .filter_map(|summary| {
                                summary
                                    .projections
                                    .as_ref()
                                    .map(|block| (summary.session_id.clone(), block.clone()))
                            })
                            .collect::<Vec<_>>();
                        drop(state);
                        for (session_id, block) in blocks {
                            self.apply_list_block(&session_id, &block);
                        }
                    }
                    Err(error) => {
                        state.list_mutations = None;
                        state.list_state = ListPullState::Error;
                        state.list_error = Some(error);
                    }
                }
            }
        }
        if notify {
            self.mark_dirty();
        }
    }

    /// Search visible session message content.
    pub async fn search(
        &self,
        query: impl Into<String>,
        signal: CancelToken,
    ) -> RemoteResult<SessionSearchValue> {
        self.remote
            .session
            .search(
                SessionSearchRequest {
                    query: query.into(),
                },
                Some(signal),
            )
            .await
    }

    /// Create or reuse a Session and merge its blank placeholder synchronously on admission.
    pub async fn create(&self, request: SessionCreateRequest) -> RemoteResult<SessionCreateValue> {
        let cwd = request.cwd.clone();
        let result = self.remote.session.create(request).await;
        let placeholder_id = match &result {
            Ok(value) => Some(value.session_id.clone()),
            Err(error) => workspace_attach_session_id(error),
        };
        if let Some(session_id) = placeholder_id {
            self.record_mutation(SessionListMutation::Placeholder(SessionSummary {
                agent_available: true,
                format_status: None,
                session_id,
                updated_at: chrono::Utc::now().timestamp_millis(),
                running: false,
                blank: true,
                parent_session_id: None,
                origin: None,
                cwd,
                projections: None,
            }));
        }
        result
    }

    /// Fork a Session and merge the child placeholder synchronously on admission.
    pub async fn fork(&self, request: SessionForkRequest) -> RemoteResult<SessionForkValue> {
        let source = self
            .lock()
            .summaries
            .iter()
            .find(|summary| summary.session_id == request.session_id)
            .cloned();
        let result = self.remote.session.fork(request).await;
        let child_id = match &result {
            Ok(value) => Some(value.session_id.clone()),
            Err(error) => workspace_attach_session_id(error),
        };
        if let Some(session_id) = child_id {
            self.record_mutation(SessionListMutation::Placeholder(SessionSummary {
                agent_available: true,
                format_status: None,
                session_id,
                updated_at: chrono::Utc::now().timestamp_millis(),
                running: false,
                blank: true,
                parent_session_id: None,
                origin: None,
                cwd: source.and_then(|source| source.cwd),
                projections: None,
            }));
        }
        result
    }

    /// Rename a Session and update its title projection without opening history.
    pub async fn rename(
        self: &Arc<Self>,
        session_id: SessionId,
        title: impl Into<String>,
    ) -> RemoteResult<SessionRenameValue> {
        let result = self
            .remote
            .session
            .rename(SessionRenameRequest {
                session_id: session_id.clone(),
                title: title.into(),
            })
            .await;
        if let Ok(value) = &result {
            self.projection_store(&session_id).apply(
                "title",
                Value::String(value.title.clone()),
                value.seq,
            );
        }
        result
    }

    fn record_mutation(&self, mutation: SessionListMutation) {
        let mut state = self.lock();
        if state.disposed {
            return;
        }
        apply_and_record_locked(&mut state, mutation);
        drop(state);
        self.mark_dirty();
    }

    /// Cached list snapshot, rebuilt after invalidation.
    pub fn list_snapshot(&self) -> SessionListSnapshot {
        if let Some(snapshot) = self
            .snapshot_cache
            .lock()
            .expect("manager snapshot lock poisoned")
            .clone()
        {
            return snapshot;
        }
        let snapshot = self.build_list_snapshot();
        *self
            .snapshot_cache
            .lock()
            .expect("manager snapshot lock poisoned") = Some(snapshot.clone());
        snapshot
    }

    /// Read cached projection values for a Session that may exist only in a subagent catalog.
    pub fn projection_values(&self, session_id: &SessionId) -> Option<SessionProjectionValues> {
        self.lock()
            .projection_stores
            .get(session_id)
            .map(ProjectionValueStore::values)
    }

    /// Apply a complete control baseline or one later per-event projection frame.
    pub fn handle_control_frame(self: &Arc<Self>, frame: SessionControlFrame) {
        match frame {
            SessionControlFrame::Baseline { value } => {
                for (session_id, block) in value.projections {
                    self.projection_store(&session_id).seed(&block);
                }
            }
            SessionControlFrame::Projection {
                session_id,
                seq,
                changes,
            } => {
                let store = self.projection_store(&session_id);
                for change in changes {
                    store.apply(change.key, change.val, seq);
                }
            }
        }
        self.mark_dirty();
    }

    /// Apply one Session-list addition forwarded by the Host event stream.
    pub fn handle_session_added(self: &Arc<Self>, summary: SessionSummary) {
        self.record_mutation(SessionListMutation::Upsert(summary.clone()));
        {
            let mut state = self.lock();
            if !state.disposed && summary.running {
                state.engaged_sessions.insert(summary.session_id.clone());
            }
        }
        if let Some(session) = self.lock().sessions.get(&summary.session_id).cloned() {
            let engaged = self.lock().engaged_sessions.contains(&summary.session_id);
            session.handle_blank(summary.blank && !engaged);
        }
        if let Some(block) = &summary.projections {
            self.apply_list_block(&summary.session_id, block);
        }
    }

    fn apply_list_block(self: &Arc<Self>, session_id: &SessionId, block: &SessionProjectionHints) {
        let store = self.projection_store(session_id);
        match block.kind {
            SessionProjectionHintsKind::Sequenced => {
                for (key, value) in &block.values {
                    store.apply(key.clone(), value.clone(), block.as_of_seq);
                }
            }
            SessionProjectionHintsKind::Cached => store.apply_cached(&block.values),
        }
    }

    /// Apply one Session removal; durable subagents degrade rather than disappear.
    pub fn handle_session_removed(&self, session_id: &SessionId) {
        let durable_subagent = {
            let state = self.lock();
            state.addresses.contains_key(session_id)
                || state.summaries.iter().any(|summary| {
                    &summary.session_id == session_id
                        && summary.origin == Some(SessionOrigin::Subagent)
                })
        };
        self.record_mutation(if durable_subagent {
            SessionListMutation::Status {
                session_id: session_id.clone(),
                running: false,
                agent_available: false,
            }
        } else {
            SessionListMutation::Remove(session_id.clone())
        });
        if let Some(session) = self.lock().sessions.get(session_id).cloned() {
            if durable_subagent {
                session.handle_running(false)
            } else {
                session.handle_removed()
            }
        }
        let mut state = self.lock();
        let catalog_empty = state
            .projection_stores
            .get(session_id)
            .and_then(|store| {
                store
                    .values()
                    .get("subagentCatalog")
                    .and_then(Value::as_array)
                    .map(Vec::is_empty)
            })
            .unwrap_or(true);
        if !durable_subagent && catalog_empty {
            state.projection_stores.remove(session_id);
            state.projection_subscriptions.remove(session_id);
        }
        let retained = retained_ids(&state);
        if !retained.contains(session_id) {
            state.engaged_sessions.remove(session_id);
        }
        if let Some(token) = state.projection_cancel.remove(session_id) {
            token.cancel();
        }
        state.projection_loads.remove(session_id);
    }

    /// Apply one live Agent running-state change.
    pub fn handle_session_status(&self, session_id: &SessionId, running: bool) {
        {
            let mut state = self.lock();
            if !state.disposed && running {
                state.engaged_sessions.insert(session_id.clone());
            }
        }
        self.record_mutation(SessionListMutation::Status {
            session_id: session_id.clone(),
            running,
            agent_available: true,
        });
        if let Some(session) = self.lock().sessions.get(session_id).cloned() {
            session.handle_running(running);
        }
    }

    /// Advance Session-list activity from one user-authored durable message.
    pub fn handle_session_activity(&self, session_id: &SessionId, updated_at: i64) {
        self.record_mutation(SessionListMutation::Activity {
            session_id: session_id.clone(),
            updated_at,
        });
    }

    /// Surface one live Agent failure on an already-materialized Session.
    pub fn handle_session_error(&self, session_id: &SessionId, message: impl Into<String>) {
        if let Some(session) = self.lock().sessions.get(session_id).cloned() {
            session.handle_agent_error(message);
        }
    }

    /// Repair one re-established Host-event generation with queryable baselines.
    pub fn handle_connected(self: &Arc<Self>) {
        let parents = {
            let mut state = self.lock();
            for store in state.projection_stores.values() {
                store.clear();
            }
            state.list_mutations = None;
            state.list_generation += 1;
            for token in state.projection_cancel.values() {
                token.cancel();
            }
            state.projection_cancel.clear();
            let mut parents: HashSet<SessionId> = state.projection_loads.keys().cloned().collect();
            for id in state.sessions.keys() {
                if let Some(address) = state.addresses.get(id) {
                    parents.insert(address.parent_session_id.clone());
                }
            }
            state.projection_loads.clear();
            parents.into_iter().collect::<Vec<_>>()
        };
        let manager = Arc::clone(self);
        tokio::spawn(async move { manager.refresh_list().await });
        for parent in parents {
            let manager = Arc::clone(self);
            tokio::spawn(async move { manager.refresh_projections(parent).await });
        }
    }

    fn build_list_snapshot(&self) -> SessionListSnapshot {
        let state = self.lock();
        let rows = state
            .summaries
            .iter()
            .map(|summary| {
                let store = state.projection_stores.get(&summary.session_id);
                let title = store
                    .and_then(|store| store.get("title"))
                    .and_then(|value| value.as_str().map(str::to_owned));
                let projection_values = store.map(ProjectionValueStore::values);
                let metadata = projection_values
                    .as_ref()
                    .and_then(|values| values.get("sessionListMetadata"));
                let metadata_blank = metadata
                    .and_then(|metadata| metadata.get("blank"))
                    .and_then(Value::as_bool);
                let last_prompt_at = metadata
                    .and_then(|metadata| metadata.get("lastPromptAt"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                TitledSummary {
                    summary: summary.clone(),
                    title: title.filter(|title| !title.is_empty()),
                    projection_values,
                    blank: summary.blank
                        && !state.engaged_sessions.contains(&summary.session_id)
                        && metadata_blank != Some(false),
                    updated_at: summary.updated_at.max(last_prompt_at),
                }
            })
            .collect::<Vec<_>>();
        let items = flatten_lineage(rows);
        let projections_by_session = state
            .projection_stores
            .iter()
            .map(|(session_id, store)| {
                let (load_state, error) = state
                    .projection_loads
                    .get(session_id)
                    .cloned()
                    .unwrap_or((ProjectionLoadState::Idle, None));
                (
                    session_id.clone(),
                    SessionProjectionSnapshot {
                        values: store.values(),
                        state: load_state,
                        error,
                    },
                )
            })
            .collect();
        SessionListSnapshot {
            items,
            state: state.list_state,
            phase: state.list_phase,
            error: state.list_error.clone(),
            projections_by_session,
        }
    }
}

fn parse_subagent_mode(mode: Option<&str>) -> SubagentMode {
    match mode {
        Some("one-shot") => SubagentMode::OneShot,
        Some("continuable") => SubagentMode::Continuable,
        Some("external") => SubagentMode::External,
        _ => SubagentMode::Unknown,
    }
}

fn retained_ids(state: &ManagerState) -> HashSet<SessionId> {
    let mut retained: HashSet<SessionId> = state
        .summaries
        .iter()
        .map(|summary| summary.session_id.clone())
        .collect();
    retained.extend(state.sessions.keys().cloned());
    retained.extend(state.addresses.keys().cloned());
    retained
}

fn apply_and_record_locked(state: &mut ManagerState, mutation: SessionListMutation) {
    if let Some(mutations) = state.list_mutations.as_mut() {
        mutations.push(mutation.clone());
    }
    state.summaries = apply_mutation(std::mem::take(&mut state.summaries), mutation);
}

/// Apply one list mutation without deriving display order.
fn apply_mutation(
    summaries: Vec<SessionSummary>,
    mutation: SessionListMutation,
) -> Vec<SessionSummary> {
    let mutation_is_upsert = matches!(mutation, SessionListMutation::Upsert(_));
    match mutation {
        SessionListMutation::Upsert(incoming) | SessionListMutation::Placeholder(incoming) => {
            let is_upsert = mutation_is_upsert;
            let Some(index) = summaries
                .iter()
                .position(|summary| summary.session_id == incoming.session_id)
            else {
                let mut next = vec![incoming];
                next.extend(summaries);
                return next;
            };
            let existing = &summaries[index];
            let mut filled = existing.clone();
            filled.blank = existing.blank && incoming.blank;
            if is_upsert {
                filled.agent_available = incoming.agent_available;
                filled.running = incoming.running;
                if incoming.format_status.is_some() {
                    filled.format_status = incoming.format_status;
                }
            }
            if filled.cwd.is_none() && incoming.cwd.is_some() {
                filled.cwd = incoming.cwd.clone();
            }
            if filled.parent_session_id.is_none() && incoming.parent_session_id.is_some() {
                filled.parent_session_id = incoming.parent_session_id.clone();
            }
            if filled.origin.is_none() && incoming.origin.is_some() {
                filled.origin = incoming.origin;
            }
            if filled == *existing {
                return summaries;
            }
            summaries
                .into_iter()
                .enumerate()
                .map(|(i, summary)| if i == index { filled.clone() } else { summary })
                .collect()
        }
        SessionListMutation::Remove(session_id) => summaries
            .into_iter()
            .filter(|summary| summary.session_id != session_id)
            .collect(),
        SessionListMutation::Status {
            session_id,
            running,
            agent_available,
        } => summaries
            .into_iter()
            .map(|summary| {
                if summary.session_id == session_id
                    && (summary.running != running
                        || summary.agent_available != agent_available
                        || (running && summary.blank))
                {
                    SessionSummary {
                        running,
                        agent_available,
                        blank: summary.blank && !running,
                        ..summary
                    }
                } else {
                    summary
                }
            })
            .collect(),
        SessionListMutation::Activity {
            session_id,
            updated_at,
        } => summaries
            .into_iter()
            .map(|summary| {
                if summary.session_id == session_id && updated_at > summary.updated_at {
                    SessionSummary {
                        updated_at,
                        ..summary
                    }
                } else {
                    summary
                }
            })
            .collect(),
        SessionListMutation::Engaged(session_id) => summaries
            .into_iter()
            .map(|summary| {
                if summary.session_id == session_id && summary.blank {
                    SessionSummary {
                        blank: false,
                        ..summary
                    }
                } else {
                    summary
                }
            })
            .collect(),
    }
}

/// Merge an authoritative baseline without moving identities already visible to the client.
fn merge_ordered_baseline(
    current: &[SessionSummary],
    baseline: &[SessionSummary],
) -> Vec<SessionSummary> {
    let baseline_by_id: HashMap<SessionId, SessionSummary> = baseline
        .iter()
        .map(|value| (value.session_id.clone(), value.clone()))
        .collect();
    let mut merged: Vec<SessionSummary> = current
        .iter()
        .filter_map(|value| baseline_by_id.get(&value.session_id).cloned())
        .collect();
    let mut merged_keys: HashSet<SessionId> = merged
        .iter()
        .map(|value| value.session_id.clone())
        .collect();
    for (index, value) in baseline.iter().enumerate() {
        if merged_keys.contains(&value.session_id) {
            continue;
        }
        let mut insertion = merged.len();
        for candidate in baseline.iter().skip(index + 1) {
            if let Some(known) = merged
                .iter()
                .position(|item| item.session_id == candidate.session_id)
            {
                insertion = known;
                break;
            }
        }
        merged.insert(insertion, value.clone());
        merged_keys.insert(value.session_id.clone());
    }
    merged
}

#[derive(Clone)]
struct TitledSummary {
    summary: SessionSummary,
    title: Option<String>,
    projection_values: Option<SessionProjectionValues>,
    blank: bool,
    updated_at: i64,
}

/// Flatten lineage without reordering roots or siblings; orphan and cycle members degrade to roots.
fn flatten_lineage(summaries: Vec<TitledSummary>) -> Vec<SessionListEntry> {
    let ids: HashSet<SessionId> = summaries
        .iter()
        .map(|summary| summary.summary.session_id.clone())
        .collect();
    let mut children: HashMap<SessionId, Vec<usize>> = HashMap::new();
    let mut roots = Vec::new();
    for (index, summary) in summaries.iter().enumerate() {
        if summary.summary.origin == Some(SessionOrigin::Subagent)
            && summary
                .summary
                .parent_session_id
                .as_ref()
                .is_some_and(|parent| ids.contains(parent))
        {
            children
                .entry(summary.summary.parent_session_id.clone().expect("checked"))
                .or_default()
                .push(index);
        } else {
            roots.push(index);
        }
    }
    fn walk(
        index: usize,
        depth: usize,
        summaries: &[TitledSummary],
        children: &HashMap<SessionId, Vec<usize>>,
        visited: &mut HashSet<SessionId>,
        out: &mut Vec<SessionListEntry>,
    ) {
        let row = &summaries[index];
        if !visited.insert(row.summary.session_id.clone()) {
            return;
        }
        out.push(SessionListEntry {
            session_id: row.summary.session_id.clone(),
            title: row.title.clone(),
            updated_at: row.updated_at,
            running: row.summary.running,
            blank: row.blank,
            parent_session_id: row.summary.parent_session_id.clone(),
            origin: row.summary.origin,
            format_status: row.summary.format_status,
            cwd: row.summary.cwd.clone(),
            projection_values: row.projection_values.clone(),
            depth,
        });
        if let Some(indexes) = children.get(&row.summary.session_id) {
            for child in indexes {
                walk(*child, depth + 1, summaries, children, visited, out);
            }
        }
    }
    let mut out = Vec::new();
    let mut visited = HashSet::new();
    for root in roots {
        walk(root, 0, &summaries, &children, &mut visited, &mut out);
    }
    for index in 0..summaries.len() {
        if !visited.contains(&summaries[index].summary.session_id) {
            walk(index, 0, &summaries, &children, &mut visited, &mut out);
        }
    }
    out
}

/// Extract the real Session published before a Workspace attachment failure.
fn workspace_attach_session_id(error: &RemoteFailure) -> Option<SessionId> {
    if error.code != "session/workspace-attach-failed" {
        return None;
    }
    error
        .details
        .get("sessionId")
        .and_then(Value::as_str)
        .map(SessionId::new)
}
