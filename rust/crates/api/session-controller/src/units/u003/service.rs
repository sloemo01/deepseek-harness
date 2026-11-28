//! Client catalog service and source-labelled ownership of exact Session generations.
//!
//! Rust port of `client/sessions/service.ts`.  Cordis scope creation is a
//! cross-unit integration point; this unit provides a typed lightweight
//! [`AgentContext`] facade with the same identity semantics, while the final
//! Cordis owner can adapt it to real fibers without changing retention,
//! catalog projection, or Session lifetime behavior.

use super::events::MutableSessionEventSource;
use super::manager::{SessionListPhase, SessionManager, SessionProjectionSnapshot, SessionTarget};
use super::remote::{CancelToken, SessionRemotes};
use super::session::Session;
use super::wire::*;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// Agent-scoped context facade.  `generation` distinguishes same-id scope
/// replacement exactly like the private scope identity in the TypeScript client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentContext {
    pub session_id: SessionId,
    pub generation: String,
}

/// Identity-stable logical binding for one materialized Client Session.
#[derive(Clone)]
pub struct SessionBinding {
    pub session_id: SessionId,
    pub session: Arc<Session>,
    pub event_source: MutableSessionEventSource,
    pub ctx: AgentContext,
}

/// Client-visible catalog row projected from the Host list plus local retention.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientSessionSummary {
    pub id: SessionId,
    pub title: Option<String>,
    pub display_title: String,
    pub cwd: Option<String>,
    pub parent_id: Option<SessionId>,
    pub origin: Option<SessionOrigin>,
    pub format_status: Option<SessionFormatStatus>,
    pub running: bool,
    pub retained_by: HashMap<String, u32>,
    pub blank: bool,
    pub updated_at: i64,
    pub projection_values: Option<SessionProjectionValues>,
}

/// Catalog metadata and local source counts; catalog membership owns no generation.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionListState {
    pub ids: Vec<SessionId>,
    pub by_id: HashMap<SessionId, ClientSessionSummary>,
    pub phase: SessionListPhase,
    pub projections_by_session: HashMap<SessionId, SessionProjectionSnapshot>,
}

impl Default for SessionListState {
    fn default() -> Self {
        Self {
            ids: Vec::new(),
            by_id: HashMap::new(),
            phase: SessionListPhase::Pending,
            projections_by_session: HashMap::new(),
        }
    }
}

/// Structured session-create failure.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionCreateError {
    pub rpc_error: RemoteFailure,
    pub requested_session_id: Option<SessionId>,
}

impl std::fmt::Display for SessionCreateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "session create failed: {}: {}",
            self.rpc_error.code, self.rpc_error.message
        )
    }
}
impl std::error::Error for SessionCreateError {}

/// Structured session-fork failure.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionForkError {
    pub rpc_error: RemoteFailure,
    pub source_session_id: SessionId,
}

impl std::fmt::Display for SessionForkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "session fork failed: {}: {}",
            self.rpc_error.code, self.rpc_error.message
        )
    }
}
impl std::error::Error for SessionForkError {}

/// Local ownership counts, independent of catalog membership and never persisted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRetainInfo {
    pub reference_count: u32,
    pub retained_by: HashMap<String, u32>,
    pub retained_facets: HashMap<String, u32>,
    pub connection_count: u32,
}

#[derive(Clone, Debug)]
struct RetainedUse {
    source: String,
    facets: Vec<String>,
    connected: bool,
}

fn shift_retention(info: &SessionRetainInfo, use_: &RetainedUse, delta: i32) -> SessionRetainInfo {
    let reference_count = info.reference_count as i32 + delta;
    if reference_count == 0 {
        return SessionRetainInfo::default();
    }
    let mut retained_by = info.retained_by.clone();
    let source_next = retained_by.get(&use_.source).copied().unwrap_or(0) as i32 + delta;
    if source_next > 0 {
        retained_by.insert(use_.source.clone(), source_next as u32);
    } else {
        retained_by.remove(&use_.source);
    }
    let mut retained_facets = info.retained_facets.clone();
    for facet in &use_.facets {
        let next = retained_facets.get(facet).copied().unwrap_or(0) as i32 + delta;
        if next > 0 {
            retained_facets.insert(facet.clone(), next as u32);
        } else {
            retained_facets.remove(facet);
        }
    }
    let connection_count = if use_.connected {
        (info.connection_count as i32 + delta).max(0) as u32
    } else {
        info.connection_count
    };
    SessionRetainInfo {
        reference_count: reference_count as u32,
        retained_by,
        retained_facets,
        connection_count,
    }
}

struct ScopeRecord {
    binding: SessionBinding,
    session: Arc<Session>,
    retention: Mutex<SessionRetainInfo>,
    live: AtomicBool,
}

/// Per-reference readiness channel.  A released waiter settles only itself;
/// the shared Session open continues for other references.
struct ReferenceReadiness {
    sender: watch::Sender<Option<Result<(), String>>>,
}

impl ReferenceReadiness {
    fn new() -> Self {
        let (sender, _) = watch::channel(None);
        Self { sender }
    }

    fn publish(&self, result: Result<(), String>) {
        if self.sender.borrow().is_none() {
            let _ = self.sender.send(Some(result));
        }
    }

    fn release(&self, session_id: &SessionId) {
        if self.sender.borrow().is_none() {
            let _ = self.sender.send(Some(Err(format!(
                "Session reference \"{session_id}\" is released"
            ))));
        }
    }
}

/// One independent use of an exact Client generation.
pub struct SessionReference {
    session_id: SessionId,
    record: Mutex<Option<Arc<ScopeRecord>>>,
    readiness: Arc<ReferenceReadiness>,
    release: Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>,
}

impl SessionReference {
    pub fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    /// Shared binding; access fails after reference release or generation disposal.
    pub fn binding(&self) -> Result<SessionBinding, String> {
        let record = self
            .record
            .lock()
            .expect("session reference lock poisoned")
            .clone()
            .ok_or_else(|| format!("Session reference \"{}\" is released", self.session_id))?;
        if !record.live.load(Ordering::SeqCst) {
            return Err(format!(
                "Session reference \"{}\" is released",
                self.session_id
            ));
        }
        Ok(record.binding.clone())
    }

    /// Wait for the shared initial open attempt to settle. Releasing this waiter
    /// cancels only its own wait, never the shared opening.
    pub async fn ready(&self) -> Result<SessionBinding, String> {
        loop {
            let record = self
                .record
                .lock()
                .expect("session reference lock poisoned")
                .clone()
                .ok_or_else(|| format!("Session reference \"{}\" is released", self.session_id))?;
            if !record.live.load(Ordering::SeqCst) {
                return Err(format!(
                    "Session reference \"{}\" is released",
                    self.session_id
                ));
            }
            let mut receiver = self.readiness.sender.subscribe();
            if let Some(result) = receiver.borrow().clone() {
                return result.map(|_| record.binding.clone());
            }
            if receiver.changed().await.is_err() {
                return Err(format!(
                    "Session reference \"{}\" is released",
                    self.session_id
                ));
            }
        }
    }

    /// Release once; the final reference starts local scope and history teardown.
    pub fn release(&self) {
        let release = self
            .release
            .lock()
            .expect("session reference lock poisoned")
            .take();
        self.record
            .lock()
            .expect("session reference lock poisoned")
            .take();
        if release.is_some() {
            self.readiness.release(&self.session_id);
        }
        if let Some(release) = release {
            release();
        }
    }
}

impl Drop for SessionReference {
    fn drop(&mut self) {
        self.release();
    }
}

/// Host catalog and local reference allocator; view selection remains outside the Controller.
pub struct ClientSessions {
    pub search_result_limit: usize,
    manager: Arc<SessionManager>,
    scopes: Mutex<HashMap<SessionId, Arc<ScopeRecord>>>,
    list: Mutex<SessionListState>,
    list_listeners: Mutex<Vec<super::events::Listener>>,
    retention_listeners: Mutex<HashMap<SessionId, Vec<super::events::Listener>>>,
    manager_subscription: Mutex<Option<Box<dyn Fn() + Send + Sync + 'static>>>,
    closed: AtomicBool,
}

impl ClientSessions {
    /// Construct the client service over the shared Remote bundle.
    pub fn new(remote: SessionRemotes) -> Arc<Self> {
        let manager = SessionManager::new(remote);
        let this = Arc::new(Self {
            search_result_limit: SESSION_SEARCH_RESULT_LIMIT,
            manager,
            scopes: Mutex::new(HashMap::new()),
            list: Mutex::new(SessionListState::default()),
            list_listeners: Mutex::new(Vec::new()),
            retention_listeners: Mutex::new(HashMap::new()),
            manager_subscription: Mutex::new(None),
            closed: AtomicBool::new(false),
        });
        let weak = Arc::downgrade(&this);
        let subscription = this.manager.subscribe(Arc::new(move || {
            if let Some(service) = weak.upgrade() {
                service.project_list();
            }
        }));
        *this
            .manager_subscription
            .lock()
            .expect("sessions manager subscription lock poisoned") = Some(subscription);
        this.project_list();
        this
    }

    /// Subscribe to catalog projection invalidation.
    pub fn subscribe_list(
        self: &Arc<Self>,
        listener: super::events::Listener,
    ) -> Box<dyn Fn() + Send + Sync + 'static> {
        self.list_listeners
            .lock()
            .expect("sessions list listeners lock poisoned")
            .push(listener.clone());
        let this = Arc::clone(self);
        Box::new(move || {
            this.list_listeners
                .lock()
                .expect("sessions list listeners lock poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        })
    }

    fn publish_list(&self) {
        let listeners = self
            .list_listeners
            .lock()
            .expect("sessions list listeners lock poisoned")
            .clone();
        for listener in listeners {
            listener();
        }
    }

    /// Current catalog projection.
    pub fn list_snapshot(&self) -> SessionListState {
        self.list
            .lock()
            .expect("sessions list lock poisoned")
            .clone()
    }

    /// Retain an exact Client generation and start its shared initial history opening.
    pub fn retain(
        self: &Arc<Self>,
        target: SessionTarget,
        source: impl Into<String>,
        facets: Vec<String>,
        connection: Option<bool>,
        signal: Option<CancelToken>,
    ) -> Result<SessionReference, String> {
        if let Some(signal) = &signal {
            signal
                .throw_if_cancelled()
                .map_err(|error| error.to_string())?;
        }
        if self.closed.load(Ordering::SeqCst) {
            return Err("Session Controller is disposed".to_owned());
        }
        let id = self.manager.resolve_target(target)?;
        let connected = connection != Some(false);
        let use_ = RetainedUse {
            source: source.into(),
            facets,
            connected,
        };
        let record = self.scope_or_materialize(&id);
        {
            let mut retention = record
                .retention
                .lock()
                .expect("scope retention lock poisoned");
            *retention = shift_retention(&retention, &use_, 1);
        }
        let readiness = Arc::new(ReferenceReadiness::new());
        if connected {
            let session = Arc::clone(&record.session);
            let readiness_for_open = Arc::clone(&readiness);
            tokio::spawn(async move {
                let result = session.open().await;
                readiness_for_open.publish(result.map_err(|error| error.to_string()));
            });
        } else {
            readiness.publish(Ok(()));
        }
        let service = Arc::clone(self);
        let record_for_release = Arc::clone(&record);
        let release_use = use_.clone();
        let release_id = id.clone();
        let reference = SessionReference {
            session_id: id.clone(),
            record: Mutex::new(Some(record)),
            readiness,
            release: Mutex::new(Some(Box::new(move || {
                service.release_scope_reference(&release_id, record_for_release, release_use);
            }))),
        };
        if self.list_snapshot().by_id.get(&id).is_none()
            && self.manager.subagent_address(&id).is_some()
        {
            self.project_list();
        }
        self.publish_retention(&id);
        Ok(reference)
    }

    /// Borrow an already-retained binding without extending its lifetime.
    pub fn binding(&self, id: &SessionId) -> Option<SessionBinding> {
        self.scopes
            .lock()
            .expect("sessions scopes lock poisoned")
            .get(id)
            .map(|record| record.binding.clone())
    }

    /// Borrow an already-retained Agent-scoped Context without extending its lifetime.
    pub fn scope(&self, id: &SessionId) -> Option<AgentContext> {
        self.binding(id).map(|binding| binding.ctx)
    }

    /// Read the Agent scope tag off a context facade.
    pub fn scope_of(&self, ctx: &AgentContext) -> Option<SessionId> {
        Some(ctx.session_id.clone())
    }

    /// Resolve the business Session behind an Agent-scoped context facade.
    pub fn session_of(&self, ctx: &AgentContext) -> Option<Arc<Session>> {
        let scopes = self.scopes.lock().expect("sessions scopes lock poisoned");
        let record = scopes.get(&ctx.session_id)?;
        (record.live.load(Ordering::SeqCst) && record.binding.ctx.generation == ctx.generation)
            .then(|| Arc::clone(&record.session))
    }

    /// Observe current local retention counts without retaining or opening.
    pub fn retain_info(&self, id: &SessionId) -> SessionRetainInfo {
        self.scopes
            .lock()
            .expect("sessions scopes lock poisoned")
            .get(id)
            .map(|record| {
                record
                    .retention
                    .lock()
                    .expect("scope retention lock poisoned")
                    .clone()
            })
            .unwrap_or_default()
    }

    /// Subscribe to one identity's retention-count changes.
    pub fn subscribe_retain_info(
        self: &Arc<Self>,
        id: &SessionId,
        listener: super::events::Listener,
    ) -> Box<dyn Fn() + Send + Sync + 'static> {
        self.retention_listeners
            .lock()
            .expect("retention listeners lock poisoned")
            .entry(id.clone())
            .or_default()
            .push(listener.clone());
        let this = Arc::clone(self);
        let id = id.clone();
        Box::new(move || {
            if let Some(listeners) = this
                .retention_listeners
                .lock()
                .expect("retention listeners lock poisoned")
                .get_mut(&id)
            {
                listeners.retain(|candidate| !Arc::ptr_eq(candidate, &listener));
            }
        })
    }

    fn release_scope_reference(
        self: &Arc<Self>,
        id: &SessionId,
        record: Arc<ScopeRecord>,
        use_: RetainedUse,
    ) {
        if !record.live.load(Ordering::SeqCst) {
            return;
        }
        let before = record
            .retention
            .lock()
            .expect("scope retention lock poisoned")
            .clone();
        let after = shift_retention(&before, &use_, -1);
        *record
            .retention
            .lock()
            .expect("scope retention lock poisoned") = after.clone();
        if after.reference_count == 0 {
            self.retire_scope(id, &record);
            return;
        }
        self.publish_retention(id);
        if before.connection_count > 0 && after.connection_count == 0 {
            let session = Arc::clone(&record.session);
            tokio::spawn(async move { session.disconnect().await });
        } else if !before.retained_facets.is_empty() && after.retained_facets.is_empty() {
            record.session.buffer_older();
        }
    }

    fn scope_or_materialize(self: &Arc<Self>, id: &SessionId) -> Arc<ScopeRecord> {
        if let Some(record) = self
            .scopes
            .lock()
            .expect("sessions scopes lock poisoned")
            .get(id)
        {
            return Arc::clone(record);
        }
        let session = self.manager.get(id.clone());
        let ctx = AgentContext {
            session_id: id.clone(),
            generation: uuid::Uuid::new_v4().to_string(),
        };
        let binding = SessionBinding {
            session_id: id.clone(),
            session: Arc::clone(&session),
            event_source: session.event_source.clone(),
            ctx,
        };
        let record = Arc::new(ScopeRecord {
            binding,
            session,
            retention: Mutex::new(SessionRetainInfo::default()),
            live: AtomicBool::new(true),
        });
        self.scopes
            .lock()
            .expect("sessions scopes lock poisoned")
            .insert(id.clone(), Arc::clone(&record));
        record
    }

    fn retire_scope(self: &Arc<Self>, id: &SessionId, record: &Arc<ScopeRecord>) {
        if !record.live.swap(false, Ordering::SeqCst) {
            return;
        }
        self.scopes
            .lock()
            .expect("sessions scopes lock poisoned")
            .remove(id);
        self.project_list();
        self.publish_retention(id);
        let manager = Arc::clone(&self.manager);
        let session = Arc::clone(&record.session);
        let id = id.clone();
        tokio::spawn(async move {
            manager.drop_session(&id, &session).await;
        });
    }

    /// Resolve an already discovered direct-parent address without opening it.
    pub fn subagent_address(&self, id: &SessionId) -> Option<SubagentAddress> {
        self.manager.subagent_address(id)
    }

    /// Read projections without starting migration.
    pub async fn refresh_projections(self: &Arc<Self>, session_id: SessionId) {
        self.manager.refresh_projections(session_id).await
    }

    /// Refresh the real Session baseline.
    pub async fn refresh(self: &Arc<Self>) {
        self.manager.refresh_list().await
    }

    /// Search visible message content; results stay request-local.
    pub async fn search(
        &self,
        query: impl Into<String>,
        signal: CancelToken,
    ) -> RemoteResult<SessionSearchValue> {
        self.manager.search(query, signal).await
    }

    /// Apply one Session Controller live-control frame.
    pub fn handle_control_frame(self: &Arc<Self>, frame: SessionControlFrame) {
        self.manager.handle_control_frame(frame)
    }
    pub fn handle_session_added(self: &Arc<Self>, summary: SessionSummary) {
        self.manager.handle_session_added(summary)
    }
    pub fn handle_session_removed(&self, session_id: &SessionId) {
        self.manager.handle_session_removed(session_id)
    }
    pub fn handle_session_status(&self, session_id: &SessionId, running: bool) {
        self.manager.handle_session_status(session_id, running)
    }
    pub fn handle_session_activity(&self, session_id: &SessionId, updated_at: i64) {
        self.manager.handle_session_activity(session_id, updated_at)
    }
    pub fn handle_session_error(&self, session_id: &SessionId, message: impl Into<String>) {
        self.manager.handle_session_error(session_id, message)
    }
    pub fn handle_connected(self: &Arc<Self>) {
        self.manager.handle_connected()
    }

    /// Create a Host Session and publish its catalog row before resolving.
    pub async fn create(
        self: &Arc<Self>,
        request: SessionCreateRequest,
    ) -> Result<SessionId, SessionCreateError> {
        let requested_session_id = request.session_id.clone();
        let result = self.manager.create(request).await;
        match result {
            Ok(value) => {
                self.project_list();
                Ok(value.session_id)
            }
            Err(rpc_error) => Err(SessionCreateError {
                rpc_error,
                requested_session_id,
            }),
        }
    }

    /// Fork a session, optionally incrementing its inherited durable title.
    pub async fn fork(
        self: &Arc<Self>,
        session_id: SessionId,
        at_seq: Option<i64>,
        increase_title: bool,
        allow_migration: Option<bool>,
        on_created: Option<Box<dyn FnOnce(&SessionId) + Send + 'static>>,
    ) -> Result<SessionId, SessionForkError> {
        let source_title = increase_title
            .then(|| {
                self.list_snapshot()
                    .by_id
                    .get(&session_id)
                    .and_then(|row| row.title.clone())
            })
            .flatten();
        let result = self
            .manager
            .fork(SessionForkRequest {
                session_id: session_id.clone(),
                at_seq,
                allow_migration,
            })
            .await;
        let value = match result {
            Ok(value) => value,
            Err(rpc_error) => {
                return Err(SessionForkError {
                    rpc_error,
                    source_session_id: session_id,
                });
            }
        };
        self.project_list();
        let child_id = value.session_id;
        if let Some(on_created) = on_created {
            on_created(&child_id);
        }
        if let Some(source_title) = source_title {
            let list = self.list_snapshot();
            let taken: HashSet<String> = list
                .ids
                .iter()
                .filter_map(|id| list.by_id.get(id).and_then(|row| row.title.clone()))
                .collect();
            let title = increased_fork_title(&source_title, &taken);
            self.manager
                .rename(child_id.clone(), title)
                .await
                .map_err(|error| SessionForkError {
                    rpc_error: error,
                    source_session_id: session_id.clone(),
                })?;
        }
        Ok(child_id)
    }

    /// Stop the service and every retained generation.
    pub async fn dispose(self: &Arc<Self>) {
        self.closed.store(true, Ordering::SeqCst);
        if let Some(unsubscribe) = self
            .manager_subscription
            .lock()
            .expect("sessions manager subscription lock poisoned")
            .take()
        {
            unsubscribe();
        }
        let scopes = {
            let mut locked = self.scopes.lock().expect("sessions scopes lock poisoned");
            locked.drain().map(|(_, record)| record).collect::<Vec<_>>()
        };
        for record in &scopes {
            record.live.store(false, Ordering::SeqCst);
        }
        futures::future::join_all(scopes.iter().map(|record| {
            let manager = Arc::clone(&self.manager);
            let session = Arc::clone(&record.session);
            let id = record.binding.session_id.clone();
            async move { manager.drop_session(&id, &session).await }
        }))
        .await;
        self.manager.dispose().await;
    }

    fn publish_retention(&self, id: &SessionId) {
        let snapshot = self.retain_info(id);
        {
            let mut list = self.list.lock().expect("sessions list lock poisoned");
            if let Some(row) = list.by_id.get_mut(id) {
                row.retained_by = snapshot.retained_by.clone();
            }
        }
        if let Some(listeners) = self
            .retention_listeners
            .lock()
            .expect("retention listeners lock poisoned")
            .get(id)
        {
            for listener in listeners.clone() {
                listener();
            }
        }
        self.publish_list();
    }

    /// Project the manager list snapshot into the service store; titles are display-only derivations.
    fn project_list(&self) {
        let manager_snapshot = self.manager.list_snapshot();
        let mut ids = Vec::new();
        let mut by_id = HashMap::new();
        let scopes = self
            .scopes
            .lock()
            .expect("sessions scopes lock poisoned")
            .clone();
        for entry in manager_snapshot.items {
            let id = entry.session_id.clone();
            let retained_by = scopes
                .get(&id)
                .map(|record| {
                    record
                        .retention
                        .lock()
                        .expect("scope retention lock poisoned")
                        .retained_by
                        .clone()
                })
                .unwrap_or_default();
            ids.push(id.clone());
            by_id.insert(
                id.clone(),
                ClientSessionSummary {
                    id: id.clone(),
                    display_title: display_title_of(
                        entry.title.as_deref(),
                        entry.cwd.as_deref(),
                        &id,
                    ),
                    running: entry.running,
                    retained_by,
                    blank: entry.blank,
                    updated_at: entry.updated_at,
                    format_status: entry.format_status,
                    projection_values: entry.projection_values,
                    title: entry.title,
                    cwd: entry.cwd,
                    parent_id: entry.parent_session_id,
                    origin: entry.origin,
                },
            );
        }
        // Catalogued direct children survive as rows even when the Host list omits child sessions.
        for (parent_id, projection) in &manager_snapshot.projections_by_session {
            let Some(children) = projection
                .values
                .get("subagentCatalog")
                .and_then(Value::as_array)
            else {
                continue;
            };
            for child in children {
                if child.get("mode").and_then(Value::as_str) == Some("external") {
                    continue;
                }
                let Some(child_id) = child.get("id").and_then(Value::as_str).map(SessionId::new)
                else {
                    continue;
                };
                let label = child
                    .get("label")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let projection_values = by_id
                    .get(&child_id)
                    .and_then(|row| row.projection_values.clone())
                    .or_else(|| self.manager.projection_values(&child_id));
                let title = projection_values
                    .as_ref()
                    .and_then(|values| values.get("title"))
                    .and_then(Value::as_str)
                    .filter(|title| !title.is_empty())
                    .map(str::to_owned);
                let display_title = title
                    .clone()
                    .or(label)
                    .unwrap_or_else(|| child_id.to_string());
                let running = scopes
                    .get(&child_id)
                    .map(|record| record.session.snapshot().running)
                    .unwrap_or(false);
                let retained_by = scopes
                    .get(&child_id)
                    .map(|record| {
                        record
                            .retention
                            .lock()
                            .expect("scope retention lock poisoned")
                            .retained_by
                            .clone()
                    })
                    .unwrap_or_default();
                match by_id.get_mut(&child_id) {
                    Some(row) => {
                        row.display_title = display_title;
                        row.projection_values = projection_values;
                    }
                    None => {
                        by_id.insert(
                            child_id.clone(),
                            ClientSessionSummary {
                                id: child_id,
                                title,
                                display_title,
                                cwd: None,
                                parent_id: Some(parent_id.clone()),
                                origin: Some(SessionOrigin::Subagent),
                                format_status: None,
                                running,
                                retained_by,
                                blank: false,
                                updated_at: 0,
                                projection_values,
                            },
                        );
                    }
                }
            }
        }
        // Retained subagent fallback rows preserve live state across Host-list removal.
        for (id, record) in &scopes {
            if by_id.contains_key(id) {
                continue;
            }
            let Some(address) = self.manager.subagent_address(id) else {
                continue;
            };
            let snapshot = record.session.snapshot();
            let projection_values = self.manager.projection_values(id);
            let title = projection_values
                .as_ref()
                .and_then(|values| values.get("title"))
                .and_then(Value::as_str)
                .filter(|title| !title.is_empty())
                .map(str::to_owned);
            by_id.insert(
                id.clone(),
                ClientSessionSummary {
                    id: id.clone(),
                    display_title: title.clone().unwrap_or_else(|| id.to_string()),
                    title,
                    cwd: None,
                    parent_id: Some(address.parent_session_id),
                    origin: Some(SessionOrigin::Subagent),
                    format_status: None,
                    running: snapshot.running,
                    retained_by: record
                        .retention
                        .lock()
                        .expect("scope retention lock poisoned")
                        .retained_by
                        .clone(),
                    blank: snapshot.blank,
                    updated_at: 0,
                    projection_values,
                },
            );
        }
        *self.list.lock().expect("sessions list lock poisoned") = SessionListState {
            ids,
            by_id,
            phase: manager_snapshot.phase,
            projections_by_session: manager_snapshot.projections_by_session,
        };
        self.publish_list();
    }
}

/// Display title projection: durable title, project directory basename, then raw id.
fn display_title_of(title: Option<&str>, cwd: Option<&str>, id: &SessionId) -> String {
    if let Some(title) = title {
        return title.to_owned();
    }
    if let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) {
        let base = workspace_title_of(cwd);
        if !base.is_empty() {
            return base;
        }
    }
    id.to_string()
}

/// Read the final non-empty segment of a POSIX or Windows workspace path.
fn workspace_title_of(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .to_owned()
}

/// Increment the fork number until the candidate is not taken.
fn increased_fork_title(title: &str, taken: &HashSet<String>) -> String {
    let mut next = incremented_title(title);
    while taken.contains(&next) {
        next = incremented_title(&next);
    }
    next
}

/// Increment trailing half-width or full-width parenthesized decimal numbers;
/// unnumbered titles start with ` (1)`. Decimal increment is arbitrary precision.
fn incremented_title(title: &str) -> String {
    for (close, open) in [(')', '('), ('）', '（')] {
        if !title.ends_with(close) {
            continue;
        }
        let body = &title[..title.len() - close.len_utf8()];
        let mut digits = 0usize;
        for ch in body.chars().rev() {
            if ch.is_ascii_digit() {
                digits += 1
            } else {
                break;
            }
        }
        if digits == 0 || digits >= body.len() {
            continue;
        }
        let split = body.len() - digits;
        if !body[..split].ends_with(open) {
            continue;
        }
        let prefix = &body[..split - open.len_utf8()];
        let number = increment_decimal(&body[split..]);
        return format!("{prefix}{open}{number}{close}");
    }
    format!("{title} (1)")
}

fn increment_decimal(digits: &str) -> String {
    let mut chars: Vec<u8> = digits.bytes().collect();
    for index in (0..chars.len()).rev() {
        if chars[index] != b'9' {
            chars[index] += 1;
            return String::from_utf8(chars).expect("ascii digits");
        }
        chars[index] = b'0';
    }
    let mut result = String::from("1");
    result.push_str(std::str::from_utf8(&chars).expect("ascii digits"));
    result
}
