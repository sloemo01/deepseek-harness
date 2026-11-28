//! Client-side Workspace projection, mutation echoes, and stream/unary race resolution.

use std::collections::{HashSet, VecDeque};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use tokio::sync::watch;
pub use tokio_util::sync::CancellationToken;

use super::types::*;

/// Generated `workspace` Remote namespace facade consumed by the client model.
#[async_trait]
pub trait WorkspaceRemote: Send + Sync {
    async fn create(&self, input: WorkspaceCreateRequest) -> RemoteResult<WorkspaceCreateValue>;
    async fn initialize_default(
        &self,
        signal: Option<CancellationToken>,
    ) -> RemoteResult<Option<WorkspaceValue>>;
    async fn rename(&self, input: WorkspaceRenameRequest) -> RemoteResult<WorkspaceValue>;
    async fn delete(&self, input: WorkspaceDeleteRequest) -> RemoteResult<WorkspaceDeleteValue>;
    async fn insert_before(
        &self,
        input: WorkspaceInsertBeforeRequest,
    ) -> RemoteResult<WorkspaceOrderValue>;
    async fn insert_session_before(
        &self,
        input: WorkspaceInsertSessionBeforeRequest,
    ) -> RemoteResult<WorkspaceValue>;
    async fn archive_session(
        &self,
        input: WorkspaceArchiveSessionRequest,
    ) -> RemoteResult<WorkspaceArchiveValue>;
    async fn unarchive_session(
        &self,
        input: WorkspaceUnarchiveSessionRequest,
    ) -> RemoteResult<WorkspaceArchiveValue>;
    async fn pin_session(
        &self,
        input: WorkspacePinSessionRequest,
    ) -> RemoteResult<WorkspacePinValue>;
    async fn unpin_session(
        &self,
        input: WorkspaceUnpinSessionRequest,
    ) -> RemoteResult<WorkspacePinValue>;
}

/// Monotone Workspace-list arrival lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceListPhase {
    Pending,
    Ready,
}

/// Immutable Client Workspace state.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceSnapshot {
    pub items: Vec<WorkspaceView>,
    pub archived_session_ids: Vec<SessionId>,
    pub pinned_session_ids: Vec<SessionId>,
    pub state: WorkspaceLoadState,
    pub phase: WorkspaceListPhase,
    pub error: Option<RemoteFailure>,
}

/// Coarse projection availability state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceLoadState {
    Idle,
    Loading,
    Error,
}

/// Tombstones protect unary/stream race resolution without letting repeated
/// deletions grow the client model without bound. Host ids are not reused;
/// keeping the most recent deletion cohort preserves that invariant for every
/// plausible in-flight echo while giving the cache a hard count budget.
const REMOVED_WORKSPACE_TOMBSTONE_LIMIT: usize = 1024;

#[derive(Debug)]
struct MutableModel {
    items: Vec<WorkspaceView>,
    archived_session_ids: Vec<SessionId>,
    pinned_session_ids: Vec<SessionId>,
    state: WorkspaceLoadState,
    phase: WorkspaceListPhase,
    error: Option<RemoteFailure>,
    order_request_generation: u64,
    order_frame_generation: u64,
    committed_order: Vec<WorkspaceId>,
    archive_request_seq: u64,
    pin_request_seq: u64,
    removed_ids: HashSet<WorkspaceId>,
    removed_id_order: VecDeque<WorkspaceId>,
    removed_ids: VecDeque<WorkspaceId>,
    snapshot_dirty: bool,
}

impl Default for MutableModel {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
            state: WorkspaceLoadState::Loading,
            phase: WorkspaceListPhase::Pending,
            error: None,
            order_request_generation: 0,
            order_frame_generation: 0,
            committed_order: Vec::new(),
            archive_request_seq: 0,
            pin_request_seq: 0,
            removed_ids: HashSet::new(),
            removed_id_order: VecDeque::new(),
            removed_ids: VecDeque::new(),
            snapshot_dirty: true,
        }
    }
}

impl MutableModel {
    fn remember_removed(&mut self, workspace_id: &str) {
        if self.removed_ids.insert(workspace_id.to_owned()) {
            self.removed_id_order.push_back(workspace_id.to_owned());
            while self.removed_id_order.len() > REMOVED_WORKSPACE_TOMBSTONE_LIMIT {
                if let Some(evicted) = self.removed_id_order.pop_front() {
                    self.removed_ids.remove(&evicted);
                }
            }
        }
    }
}
/// Maximum removal tombstones retained for stream/unary resurrection protection.
/// The queue is FIFO: newer removals preserve race protection while ancient
/// deletions cannot grow memory without bound.
const REMOVED_WORKSPACE_TOMBSTONE_CAP: usize = 1_024;

/// State operations emitted by a decoded Workspace follow generation.
pub trait WorkspaceFollowSink {
    fn replace_baseline(&self, value: WorkspaceBaseline);
    fn upsert_view(&self, workspace: WorkspaceView);
    fn remove_view(&self, workspace_id: &str);
    fn replace_order(&self, workspace_ids: Vec<WorkspaceId>);
    fn replace_archived(&self, session_ids: Vec<SessionId>);
    fn replace_pinned(&self, pinned_session_ids: Vec<SessionId>);
}

type WorkspaceListener = Arc<dyn Fn() + Send + Sync>;

/// Owned workspace invalidation subscription. Dropping it unregisters the
/// listener, so shell/controller generations cannot accumulate callbacks.
pub struct WorkspaceSubscription {
    listeners: Arc<Mutex<Vec<WorkspaceListener>>>,
    listener: WorkspaceListener,
}

impl Drop for WorkspaceSubscription {
    fn drop(&mut self) {
        if let Ok(mut listeners) = self.listeners.lock() {
            listeners.retain(|candidate| !Arc::ptr_eq(candidate, &self.listener));
        }
    }
}

/// Owns the Client Workspace projection, mutation echoes, and stream/unary race resolution.
///
/// Notifications are synchronous at the commit point in Rust. The oracle's
/// microtask batching is a JavaScript carrier detail; GPUI presenters subscribe
/// after mutation and always reread the cached immutable snapshot.
pub struct ClientWorkspaceModel {
    remote: Arc<dyn WorkspaceRemote>,
    mutable: Mutex<MutableModel>,
    listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
    invalidations: watch::Sender<u64>,
    listeners: Arc<Mutex<Vec<WorkspaceListener>>>,
}

impl ClientWorkspaceModel {
    pub fn new(remote: Arc<dyn WorkspaceRemote>) -> Self {
        let (invalidations, _) = watch::channel(0);
        Self {
            remote,
            mutable: Mutex::new(MutableModel::default()),
            listeners: Mutex::new(Vec::new()),
            invalidations,
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MutableModel> {
        self.mutable.lock().expect("workspace model mutex poisoned")
    }

    fn notify(&self) {
        self.invalidations
            .send_modify(|revision| *revision = revision.wrapping_add(1));
        let listeners = self
            .listeners
            .lock()
            .expect("workspace listeners poisoned")
            .clone();
        for listener in listeners {
            listener();
        }
    }

    /// Watch commit invalidations. The channel intentionally retains only the
    /// latest generation marker, so slow UI consumers coalesce bursts instead
    /// of queueing unbounded Workspace frames.
    pub fn invalidations(&self) -> watch::Receiver<u64> {
        self.invalidations.subscribe()
    }

    /// Read the current stable Workspace list snapshot.
    pub fn snapshot(&self) -> WorkspaceSnapshot {
        let mut state = self.lock();
        state.snapshot_dirty = false;
        WorkspaceSnapshot {
            items: state.items.clone(),
            archived_session_ids: state.archived_session_ids.clone(),
            pinned_session_ids: state.pinned_session_ids.clone(),
            state: state.state,
            phase: state.phase,
            error: state.error.clone(),
        }
    }

    /// Subscribe to Workspace state invalidation for the lifetime of the
    /// returned owned guard.
    pub fn subscribe_owned(&self, listener: WorkspaceListener) -> WorkspaceSubscription {
        self.listeners
            .lock()
            .expect("workspace listeners poisoned")
            .push(listener.clone());
        WorkspaceSubscription {
            listeners: self.listeners.clone(),
            listener,
        }
    }

    /// Subscribe to Workspace state invalidation. Disposing the returned closure unregisters.
    pub fn subscribe<'a>(&'a self, listener: Arc<dyn Fn() + Send + Sync>) -> impl FnOnce() + 'a {
        self.listeners
            .lock()
            .expect("workspace listeners poisoned")
            .push(listener.clone());
        let listeners = &self.listeners;
        move || {
            if let Ok(mut listeners) = listeners.lock() {
                listeners.retain(|candidate| !Arc::ptr_eq(candidate, &listener));
            }
        }
    }

    pub async fn create(
        &self,
        input: WorkspaceCreateRequest,
    ) -> RemoteResult<WorkspaceCreateValue> {
        let result = self.remote.create(input).await;
        if let Some(value) = result.value() {
            self.upsert(value.workspace.clone());
        }
        result
    }

    pub async fn initialize_default(
        &self,
        signal: Option<CancellationToken>,
    ) -> RemoteResult<Option<WorkspaceValue>> {
        let result = self.remote.initialize_default(signal).await;
        if let Some(Some(value)) = result.value() {
            self.upsert(value.workspace.clone());
        }
        result
    }

    pub async fn rename(
        &self,
        workspace_id: impl Into<String>,
        title: impl Into<String>,
    ) -> RemoteResult<WorkspaceValue> {
        let result = self
            .remote
            .rename(WorkspaceRenameRequest {
                workspace_id: workspace_id.into(),
                title: title.into(),
            })
            .await;
        if let Some(value) = result.value() {
            self.upsert(value.workspace.clone());
        }
        result
    }

    pub async fn delete(
        &self,
        workspace_id: impl Into<String>,
    ) -> RemoteResult<WorkspaceDeleteValue> {
        let workspace_id = workspace_id.into();
        let result = self
            .remote
            .delete(WorkspaceDeleteRequest {
                workspace_id: workspace_id.clone(),
            })
            .await;
        if result.is_ok() {
            self.remove(&workspace_id);
        }
        result
    }

    /// Optimistically move a Workspace and reconcile the returned complete order.
    pub async fn insert_before(
        &self,
        workspace_id: impl Into<String>,
        before_workspace_id: Option<String>,
    ) -> RemoteResult<WorkspaceOrderValue> {
        let workspace_id = workspace_id.into();
        let (request_generation, frame_generation, local_order) = {
            let mut state = self.lock();
            state.order_request_generation += 1;
            (
                state.order_request_generation,
                state.order_frame_generation,
                state
                    .items
                    .iter()
                    .map(|item| item.workspace_id.clone())
                    .collect::<Vec<_>>(),
            )
        };
        self.install_order(
            insert_id_before(&local_order, &workspace_id, before_workspace_id.as_deref()),
            false,
        );
        let result = self
            .remote
            .insert_before(WorkspaceInsertBeforeRequest {
                workspace_id,
                before_workspace_id,
            })
            .await;
        let install = {
            let state = self.lock();
            request_generation == state.order_request_generation
                && frame_generation == state.order_frame_generation
        };
        if install {
            match result.value() {
                Some(value) => self.install_order(value.workspace_ids.clone(), true),
                None => {
                    let committed = self.lock().committed_order.clone();
                    self.install_order(committed, false);
                }
            }
        }
        result
    }

    pub async fn insert_session_before(
        &self,
        workspace_id: impl Into<String>,
        session_id: impl Into<String>,
        before_session_id: Option<String>,
    ) -> RemoteResult<WorkspaceValue> {
        let result = self
            .remote
            .insert_session_before(WorkspaceInsertSessionBeforeRequest {
                workspace_id: workspace_id.into(),
                session_id: session_id.into(),
                before_session_id,
            })
            .await;
        if let Some(value) = result.value() {
            self.upsert(value.workspace.clone());
        }
        result
    }

    pub async fn archive_session(
        &self,
        session_id: impl Into<String>,
        stop_activity: bool,
    ) -> RemoteResult<WorkspaceArchiveValue> {
        let session_id = session_id.into();
        let request_seq = {
            let mut state = self.lock();
            state.archive_request_seq += 1;
            state.archive_request_seq
        };
        let result = self
            .remote
            .archive_session(WorkspaceArchiveSessionRequest {
                session_id: session_id.clone(),
                stop_activity: stop_activity.then_some(true),
            })
            .await;
        if let Some(value) = result.value() {
            let current = self.lock().archive_request_seq;
            if request_seq == current {
                self.install_archived(value.archived_session_ids.clone());
                let pinned = self.lock().pinned_session_ids.clone();
                self.install_pinned(pinned.into_iter().filter(|id| *id != session_id).collect());
            }
        }
        result
    }

    pub async fn unarchive_session(
        &self,
        session_id: impl Into<String>,
    ) -> RemoteResult<WorkspaceArchiveValue> {
        let request_seq = {
            let mut state = self.lock();
            state.archive_request_seq += 1;
            state.archive_request_seq
        };
        let result = self
            .remote
            .unarchive_session(WorkspaceUnarchiveSessionRequest {
                session_id: session_id.into(),
            })
            .await;
        if let Some(value) = result.value()
            && request_seq == self.lock().archive_request_seq
        {
            self.install_archived(value.archived_session_ids.clone());
        }
        result
    }

    pub async fn pin_session(
        &self,
        session_id: impl Into<String>,
    ) -> RemoteResult<WorkspacePinValue> {
        let request_seq = {
            let mut state = self.lock();
            state.pin_request_seq += 1;
            state.pin_request_seq
        };
        let result = self
            .remote
            .pin_session(WorkspacePinSessionRequest {
                session_id: session_id.into(),
            })
            .await;
        if let Some(value) = result.value()
            && request_seq == self.lock().pin_request_seq
        {
            self.install_pinned(value.pinned_session_ids.clone());
        }
        result
    }

    pub async fn unpin_session(
        &self,
        session_id: impl Into<String>,
    ) -> RemoteResult<WorkspacePinValue> {
        let request_seq = {
            let mut state = self.lock();
            state.pin_request_seq += 1;
            state.pin_request_seq
        };
        let result = self
            .remote
            .unpin_session(WorkspaceUnpinSessionRequest {
                session_id: session_id.into(),
            })
            .await;
        if let Some(value) = result.value()
            && request_seq == self.lock().pin_request_seq
        {
            self.install_pinned(value.pinned_session_ids.clone());
        }
        result
    }

    /// Keep the last complete projection visible while a lost carrier reconnects.
    pub fn handle_carrier_failure(&self) {
        {
            let mut state = self.lock();
            state.state = WorkspaceLoadState::Loading;
            state.error = None;
            state.snapshot_dirty = true;
        }
        self.notify();
    }

    /// Publish a terminal Remote stream failure.
    pub fn handle_stream_failure(&self, error: RemoteFailure) {
        {
            let mut state = self.lock();
            state.state = WorkspaceLoadState::Error;
            state.error = Some(error);
            state.snapshot_dirty = true;
        }
        self.notify();
    }

    fn install_archived(&self, ids: Vec<SessionId>) {
        let changed = {
            let mut state = self.lock();
            if state.archived_session_ids == ids {
                false
            } else {
                state.archived_session_ids = ids;
                state.snapshot_dirty = true;
                true
            }
        };
        if changed {
            self.notify();
        }
    }

    fn install_pinned(&self, ids: Vec<SessionId>) {
        let changed = {
            let mut state = self.lock();
            if state.pinned_session_ids == ids {
                false
            } else {
                state.pinned_session_ids = ids;
                state.snapshot_dirty = true;
                true
            }
        };
        if changed {
            self.notify();
        }
    }

    fn install_order(&self, workspace_ids: Vec<WorkspaceId>, committed: bool) {
        let changed = {
            let mut state = self.lock();
            if committed {
                state.committed_order = workspace_ids.clone();
            }
            let rank = |id: &str| {
                workspace_ids
                    .iter()
                    .position(|candidate| candidate == id)
                    .unwrap_or(usize::MAX)
            };
            let mut items = state.items.clone();
            items.sort_by_key(|item| rank(&item.workspace_id));
            if items == state.items {
                false
            } else {
                state.items = items;
                state.snapshot_dirty = true;
                true
            }
        };
        if changed {
            self.notify();
        }
    }

    fn upsert(&self, view: WorkspaceView) {
        let changed = {
            let mut state = self.lock();
            if state.removed_ids.iter().any(|id| id == &view.workspace_id) {
                false
            } else {
                let index = state
                    .items
                    .iter()
                    .position(|item| item.workspace_id == view.workspace_id);
                if let Some(index) = index {
                    let installed = &state.items[index];
                    if parse_time(&view.updated_at) < parse_time(&installed.updated_at) {
                        return;
                    }
                }
                if !state.committed_order.contains(&view.workspace_id) {
                    state.committed_order.insert(0, view.workspace_id.clone());
                }
                match index {
                    None => state.items.insert(0, view),
                    Some(index) => state.items[index] = view,
                }
                state.snapshot_dirty = true;
                true
            }
        };
        if changed {
            self.notify();
        }
    }

    fn remove(&self, workspace_id: &str) {
        let changed = {
            let mut state = self.lock();
            state.remember_removed(workspace_id);
            if !state.removed_ids.iter().any(|id| id == workspace_id) {
                state.removed_ids.push_back(workspace_id.to_owned());
            }
            while state.removed_ids.len() > REMOVED_WORKSPACE_TOMBSTONE_CAP {
                state.removed_ids.pop_front();
            }
            state.committed_order.retain(|id| id != workspace_id);
            let before = state.items.len();
            state.items.retain(|item| item.workspace_id != workspace_id);
            let changed = state.items.len() != before;
            if changed {
                state.snapshot_dirty = true;
            }
            changed
        };
        if changed {
            self.notify();
        }
    }

    fn install_views(&self, views: Vec<WorkspaceView>) {
        let mut state = self.lock();
        state.items = views
            .iter()
            .filter(|view| !state.removed_ids.iter().any(|id| id == &view.workspace_id))
            .cloned()
            .collect();
        state.committed_order = views.into_iter().map(|view| view.workspace_id).collect();
        state.snapshot_dirty = true;
    }
}

impl WorkspaceFollowSink for ClientWorkspaceModel {
    fn replace_baseline(&self, value: WorkspaceBaseline) {
        {
            let mut state = self.lock();
            state.order_frame_generation += 1;
            state.archive_request_seq += 1;
            state.pin_request_seq += 1;
        }
        self.install_views(value.items);
        self.install_archived(value.archived_session_ids);
        self.install_pinned(value.pinned_session_ids);
        {
            let mut state = self.lock();
            state.state = WorkspaceLoadState::Idle;
            state.phase = WorkspaceListPhase::Ready;
            state.error = None;
            state.snapshot_dirty = true;
        }
        self.notify();
    }

    fn upsert_view(&self, workspace: WorkspaceView) {
        self.upsert(workspace);
    }

    fn remove_view(&self, workspace_id: &str) {
        self.remove(workspace_id);
    }

    fn replace_order(&self, workspace_ids: Vec<WorkspaceId>) {
        self.lock().order_frame_generation += 1;
        self.install_order(workspace_ids, true);
    }

    fn replace_archived(&self, session_ids: Vec<SessionId>) {
        self.lock().archive_request_seq += 1;
        self.install_archived(session_ids);
    }

    fn replace_pinned(&self, pinned_session_ids: Vec<SessionId>) {
        self.lock().pin_request_seq += 1;
        self.install_pinned(pinned_session_ids);
    }
}

fn parse_time(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .map(|time| time.timestamp_millis())
        .unwrap_or(0)
}

/// DOM-insertBefore-like id order helper used by optimistic reordering.
pub fn insert_id_before(
    ids: &[WorkspaceId],
    id: &str,
    before_id: Option<&str>,
) -> Vec<WorkspaceId> {
    if !ids.iter().any(|candidate| candidate == id)
        || before_id.is_some_and(|before| !ids.iter().any(|candidate| candidate == before))
        || before_id == Some(id)
    {
        return ids.to_vec();
    }
    let without = ids
        .iter()
        .filter(|candidate| candidate.as_str() != id)
        .cloned()
        .collect::<Vec<_>>();
    let at = before_id
        .and_then(|before| without.iter().position(|candidate| candidate == before))
        .unwrap_or(without.len());
    let mut out = without[..at].to_vec();
    out.push(id.to_owned());
    out.extend(without[at..].iter().cloned());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::async_trait;

    struct NoopRemote;

    #[async_trait]
    impl WorkspaceRemote for NoopRemote {
        async fn create(
            &self,
            _input: WorkspaceCreateRequest,
        ) -> RemoteResult<WorkspaceCreateValue> {
            todo!()
        }

        async fn initialize_default(
            &self,
            _signal: Option<CancellationToken>,
        ) -> RemoteResult<Option<WorkspaceValue>> {
            todo!()
        }

        async fn rename(&self, _input: WorkspaceRenameRequest) -> RemoteResult<WorkspaceValue> {
            todo!()
        }

        async fn delete(
            &self,
            _input: WorkspaceDeleteRequest,
        ) -> RemoteResult<WorkspaceDeleteValue> {
            todo!()
        }

        async fn insert_before(
            &self,
            _input: WorkspaceInsertBeforeRequest,
        ) -> RemoteResult<WorkspaceOrderValue> {
            todo!()
        }

        async fn insert_session_before(
            &self,
            _input: WorkspaceInsertSessionBeforeRequest,
        ) -> RemoteResult<WorkspaceValue> {
            todo!()
        }

        async fn archive_session(
            &self,
            _input: WorkspaceArchiveSessionRequest,
        ) -> RemoteResult<WorkspaceArchiveValue> {
            todo!()
        }

        async fn unarchive_session(
            &self,
            _input: WorkspaceUnarchiveSessionRequest,
        ) -> RemoteResult<WorkspaceArchiveValue> {
            todo!()
        }

        async fn pin_session(
            &self,
            _input: WorkspacePinSessionRequest,
        ) -> RemoteResult<WorkspacePinValue> {
            todo!()
        }

        async fn unpin_session(
            &self,
            _input: WorkspaceUnpinSessionRequest,
        ) -> RemoteResult<WorkspacePinValue> {
            todo!()
        }
    }

    struct UnusedRemote;

    #[async_trait]
    impl WorkspaceRemote for UnusedRemote {
        async fn create(&self, _: WorkspaceCreateRequest) -> RemoteResult<WorkspaceCreateValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn initialize_default(
            &self,
            _: Option<CancellationToken>,
        ) -> RemoteResult<Option<WorkspaceValue>> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn rename(&self, _: WorkspaceRenameRequest) -> RemoteResult<WorkspaceValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn delete(&self, _: WorkspaceDeleteRequest) -> RemoteResult<WorkspaceDeleteValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn insert_before(
            &self,
            _: WorkspaceInsertBeforeRequest,
        ) -> RemoteResult<WorkspaceOrderValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn insert_session_before(
            &self,
            _: WorkspaceInsertSessionBeforeRequest,
        ) -> RemoteResult<WorkspaceValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn archive_session(
            &self,
            _: WorkspaceArchiveSessionRequest,
        ) -> RemoteResult<WorkspaceArchiveValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn unarchive_session(
            &self,
            _: WorkspaceUnarchiveSessionRequest,
        ) -> RemoteResult<WorkspaceArchiveValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn pin_session(
            &self,
            _: WorkspacePinSessionRequest,
        ) -> RemoteResult<WorkspacePinValue> {
            unreachable!("sink tests never invoke the remote")
        }
        async fn unpin_session(
            &self,
            _: WorkspaceUnpinSessionRequest,
        ) -> RemoteResult<WorkspacePinValue> {
            unreachable!("sink tests never invoke the remote")
        }
    }

    fn model() -> ClientWorkspaceModel {
        ClientWorkspaceModel::new(Arc::new(UnusedRemote))
    }

    #[test]
    fn insert_before_matches_dom_semantics() {
        let ids = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(insert_id_before(&ids, "c", Some("a")), vec!["c", "a", "b"]);
        assert_eq!(insert_id_before(&ids, "a", None), vec!["b", "c", "a"]);
        assert_eq!(insert_id_before(&ids, "a", Some("a")), ids);
        assert_eq!(insert_id_before(&ids, "x", None), ids);
    }

    #[tokio::test]
    async fn invalidations_publish_coalesced_commit_generations() {
        let model = model();
        let mut invalidations = model.invalidations();
        model.replace_baseline(WorkspaceBaseline {
            items: Vec::new(),
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        invalidations
            .changed()
            .await
            .expect("model sender is alive");
        let initial = *invalidations.borrow_and_update();
        model.replace_archived(vec!["session".into()]);
        model.replace_pinned(vec!["session".into()]);
        invalidations
            .changed()
            .await
            .expect("model sender is alive");
        assert!(*invalidations.borrow() >= initial + 2);
    }

    #[test]
    fn retained_tombstones_filter_later_baselines() {
        let model = model();
        let workspace = WorkspaceView {
            workspace_id: "workspace".into(),
            path: "/tmp/workspace".into(),
            title: "Workspace".into(),
            session_ids: Vec::new(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        };
        model.replace_baseline(WorkspaceBaseline {
            items: vec![workspace.clone()],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        model.remove_view("workspace");
        model.replace_baseline(WorkspaceBaseline {
            items: vec![workspace],
            archived_session_ids: Vec::new(),
            pinned_session_ids: Vec::new(),
        });
        assert!(model.snapshot().items.is_empty());
    }

    #[test]
    fn removal_tombstones_have_a_hard_count_budget() {
        let model = model();
        for index in 0..=REMOVED_WORKSPACE_TOMBSTONE_LIMIT {
            model.remove_view(&format!("workspace-{index}"));
        }
        let state = model.lock();
        assert_eq!(state.removed_ids.len(), REMOVED_WORKSPACE_TOMBSTONE_LIMIT);
        assert_eq!(
            state.removed_id_order.len(),
            REMOVED_WORKSPACE_TOMBSTONE_LIMIT
        );
        assert!(!state.removed_ids.contains("workspace-0"));
        assert!(state.removed_ids.contains("workspace-1"));
    #[test]
    fn removal_tombstones_are_bounded_fifo() {
        let model = ClientWorkspaceModel::new(Arc::new(NoopRemote));
        for index in 0..REMOVED_WORKSPACE_TOMBSTONE_CAP + 8 {
            model.remove_view(&format!("workspace-{index}"));
        }
        let state = model.lock();
        assert_eq!(state.removed_ids.len(), REMOVED_WORKSPACE_TOMBSTONE_CAP);
        assert!(!state.removed_ids.iter().any(|id| id == "workspace-0"));
        assert!(
            state
                .removed_ids
                .iter()
                .any(|id| id == &format!("workspace-{}", REMOVED_WORKSPACE_TOMBSTONE_CAP + 7))
        );
    }

    #[test]
    fn owned_subscription_unregisters_on_drop() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let model = ClientWorkspaceModel::new(Arc::new(NoopRemote));
        let calls = Arc::new(AtomicUsize::new(0));
        let listener_calls = calls.clone();
        {
            let _subscription = model.subscribe_owned(Arc::new(move || {
                listener_calls.fetch_add(1, Ordering::SeqCst);
            }));
            model.notify();
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
        model.notify();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
