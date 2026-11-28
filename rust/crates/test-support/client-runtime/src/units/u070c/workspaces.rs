//! Test-owned Workspace Controller face: observable standard-kit state plus
//! recorded actions and replaceable typed behavior.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value as JsonValue;

macro_rules! branded_id {
    ($name:ident) => {
        #[derive(
            Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(crate = "dsh_prelude::serde", transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
    };
}

branded_id!(WorkspaceId);
branded_id!(SessionId);

/// One durable Workspace projected for browser consumers. `created_at` and
/// `updated_at` are optional here because the TypeScript test double's inert
/// echoes intentionally expose the minimal shape before production decoding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceView {
    pub workspace_id: WorkspaceId,
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub session_ids: Vec<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

/// Monotone Workspace-list arrival lifecycle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceListPhase {
    #[default]
    Pending,
    Ready,
}

/// Controller synchronization state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceSyncState {
    #[default]
    Idle,
    Loading,
    Error,
}

/// Writable test representation of the immutable Workspace Controller snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFixtureSnapshot {
    pub items: Vec<WorkspaceView>,
    /// Complete registry-global archive set in Host order.
    pub archived_session_ids: Vec<SessionId>,
    /// Complete registry-global pin set, most recently pinned first.
    pub pinned_session_ids: Vec<SessionId>,
    pub state: WorkspaceSyncState,
    pub phase: WorkspaceListPhase,
    pub error: Option<JsonValue>,
}

/// A ready Workspace Controller snapshot with no Workspace rows.
pub fn workspace_snapshot() -> WorkspaceFixtureSnapshot {
    WorkspaceFixtureSnapshot {
        items: Vec::new(),
        archived_session_ids: Vec::new(),
        pinned_session_ids: Vec::new(),
        state: WorkspaceSyncState::Idle,
        phase: WorkspaceListPhase::Ready,
        error: None,
    }
}

/// Bare observable snapshot source matching the client-store contract.
pub struct SnapshotStore<T> {
    shared: Arc<SnapshotStoreShared<T>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}

struct SnapshotStoreShared<T> {
    value: RwLock<T>,
    listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
}

impl<T: Clone> SnapshotStore<T> {
    pub fn new(value: T) -> Self {
        Self {
            shared: Arc::new(SnapshotStoreShared {
                value: RwLock::new(value),
                listeners: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Read the current snapshot. Rust snapshots are cloned because the store
    /// cannot hand out a reference after releasing its lock; the value remains
    /// deeply immutable to consumers.
    pub fn get_snapshot(&self) -> T {
        self.shared.value.read().expect("snapshot poisoned").clone()
    }

    /// Subscribe to invalidations. The returned closure unsubscribes exactly once.
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> impl FnOnce() {
        self.shared
            .listeners
            .lock()
            .expect("listeners poisoned")
            .push(listener.clone());
        let shared = Arc::downgrade(&self.shared);
        move || {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let mut listeners = shared.listeners.lock().expect("listeners poisoned");
            if let Some(index) = listeners
                .iter()
                .position(|candidate| Arc::ptr_eq(candidate, &listener))
            {
                listeners.remove(index);
            }
        }
    }

    pub fn update(&self, mutate: impl FnOnce(&mut T)) {
        mutate(&mut *self.shared.value.write().expect("snapshot poisoned"));
        for listener in self
            .shared
            .listeners
            .lock()
            .expect("listeners poisoned")
            .iter()
        {
            listener();
        }
    }
}

/// Minimal cancellation signal representation carried through action records.
#[derive(Clone, Debug, Default)]
pub struct AbortSignal {
    aborted: Arc<AtomicBool>,
}

impl AbortSignal {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }
    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
}

/// One action invocation observed on the Workspace face.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceCall {
    pub method: String,
    pub args: Vec<JsonValue>,
}

/// Replaceable action behavior. Returning `Ok(None)` means the inert default
/// for that action; returning `Ok(Some(_))` or `Err(_)` replaces it.
#[async_trait]
pub trait WorkspaceActionStubs: Send + Sync {
    async fn create(&self, _input: WorkspaceCreateInput) -> Option<Result<WorkspaceView, String>> {
        None
    }
    async fn initialize_default(
        &self,
        _signal: Option<AbortSignal>,
    ) -> Option<Result<Option<WorkspaceView>, String>> {
        None
    }
    async fn rename(
        &self,
        _workspace_id: WorkspaceId,
        _title: String,
    ) -> Option<Result<WorkspaceView, String>> {
        None
    }
    async fn delete(&self, _workspace_id: WorkspaceId) -> Option<Result<(), String>> {
        None
    }
    async fn insert_before(
        &self,
        _workspace_id: WorkspaceId,
        _before_workspace_id: Option<WorkspaceId>,
    ) -> Option<Result<(), String>> {
        None
    }
    async fn insert_session_before(
        &self,
        _workspace_id: WorkspaceId,
        _session_id: SessionId,
        _before_session_id: Option<SessionId>,
    ) -> Option<Result<WorkspaceView, String>> {
        None
    }
    async fn archive_session(&self, _session_id: SessionId) -> Option<Result<(), String>> {
        None
    }
    async fn unarchive_session(&self, _session_id: SessionId) -> Option<Result<(), String>> {
        None
    }
    async fn pin_session(&self, _session_id: SessionId) -> Option<Result<(), String>> {
        None
    }
    async fn unpin_session(&self, _session_id: SessionId) -> Option<Result<(), String>> {
        None
    }
}

/// Workspace creation input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkspaceCreateInput {
    pub path: String,
}

fn json<T: Serialize>(value: &T) -> JsonValue {
    dsh_prelude::serde_json::to_value(value).expect("workspace action arguments serialize")
}

fn option_json<T: Serialize>(value: &Option<T>) -> JsonValue {
    match value {
        Some(value) => json(value),
        None => JsonValue::Null,
    }
}

/// act/stabilization wrapper shared by runtime objects. It receives one
/// asynchronous mutation unit and returns when visible state has settled.
pub type Stabilizer = Arc<
    dyn Fn(super::context::BoxFuture<'static, ()>) -> super::context::BoxFuture<'static, ()>
        + Send
        + Sync,
>;

fn identity_stabilizer() -> Stabilizer {
    Arc::new(|work| work)
}

/// Workspaces test double implementing the production Workspace Controller
/// face. Every action records into `calls` before consulting a stub; defaults
/// are the same inert echoes as the TypeScript oracle.
pub struct TestWorkspaces {
    /// The `useWorkspaces` standard feed.
    pub list: Arc<SnapshotStore<WorkspaceFixtureSnapshot>>,
    /// Calls observed on the action face, newest last.
    pub calls: Mutex<Vec<WorkspaceCall>>,
    stubs: RwLock<Option<Arc<dyn WorkspaceActionStubs>>>,
    stabilize: Stabilizer,
}

impl Default for TestWorkspaces {
    fn default() -> Self {
        Self::new()
    }
}

impl TestWorkspaces {
    pub fn new() -> Self {
        Self {
            list: Arc::new(SnapshotStore::new(workspace_snapshot())),
            calls: Mutex::new(Vec::new()),
            stubs: RwLock::new(None),
            stabilize: identity_stabilizer(),
        }
    }

    /// Construct with the owning runtime's stabilization wrapper, matching the
    /// TypeScript constructor's `act` seam.
    pub fn with_stabilizer(stabilizer: Stabilizer) -> Self {
        Self {
            stabilize: stabilizer,
            ..Self::new()
        }
    }

    fn record(&self, method: &str, args: Vec<JsonValue>) {
        self.calls
            .lock()
            .expect("workspace calls poisoned")
            .push(WorkspaceCall {
                method: method.to_owned(),
                args,
            });
    }

    /// Replace all action behavior. The recorded call is still appended first.
    pub fn stub(&self, stubs: Arc<dyn WorkspaceActionStubs>) {
        *self.stubs.write().expect("workspace stubs poisoned") = Some(stubs);
    }

    pub fn clear_stubs(&self) {
        *self.stubs.write().expect("workspace stubs poisoned") = None;
    }

    fn stubs(&self) -> Option<Arc<dyn WorkspaceActionStubs>> {
        self.stubs.read().expect("workspace stubs poisoned").clone()
    }

    /// Update the workspace list state through the owning runtime's stabilizer.
    pub async fn update(
        &self,
        mutate: impl FnOnce(&mut WorkspaceFixtureSnapshot) + Send + 'static,
    ) {
        let list = self.list.clone();
        (self.stabilize)(Box::pin(async move {
            list.update(mutate);
        }))
        .await;
    }

    /// Create a Workspace (recorded). The default echoes a view derived from the input.
    pub async fn create(&self, input: WorkspaceCreateInput) -> Result<WorkspaceView, String> {
        self.record("create", vec![json(&input)]);
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.create(input.clone()).await {
                return result;
            }
        }
        Ok(WorkspaceView {
            workspace_id: WorkspaceId::new(format!("ws-{}", input.path)),
            title: input.path.clone(),
            path: input.path,
            session_ids: Vec::new(),
            created_at: None,
            updated_at: None,
        })
    }

    /// Initialize the default Workspace; defaults to an ineligible first use.
    pub async fn initialize_default(
        &self,
        signal: Option<AbortSignal>,
    ) -> Result<Option<WorkspaceView>, String> {
        self.record(
            "initializeDefault",
            vec![
                signal
                    .as_ref()
                    .map(|signal| JsonValue::Bool(signal.aborted()))
                    .unwrap_or(JsonValue::Null),
            ],
        );
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.initialize_default(signal).await {
                return result;
            }
        }
        Ok(None)
    }

    /// Rename a Workspace (recorded). The default echoes a minimal view.
    pub async fn rename(
        &self,
        workspace_id: WorkspaceId,
        title: String,
    ) -> Result<WorkspaceView, String> {
        self.record("rename", vec![json(&workspace_id), json(&title)]);
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.rename(workspace_id.clone(), title.clone()).await {
                return result;
            }
        }
        Ok(WorkspaceView {
            workspace_id,
            path: format!("/{title}"),
            title,
            session_ids: Vec::new(),
            created_at: None,
            updated_at: None,
        })
    }

    /// Delete a Workspace (recorded; default no-op).
    pub async fn delete(&self, workspace_id: WorkspaceId) -> Result<(), String> {
        self.record("delete", vec![json(&workspace_id)]);
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.delete(workspace_id).await {
                return result;
            }
        }
        Ok(())
    }

    /// Move a Workspace in display order (recorded; default no-op).
    pub async fn insert_before(
        &self,
        workspace_id: WorkspaceId,
        before_workspace_id: Option<WorkspaceId>,
    ) -> Result<(), String> {
        self.record(
            "insertBefore",
            vec![json(&workspace_id), option_json(&before_workspace_id)],
        );
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.insert_before(workspace_id, before_workspace_id).await {
                return result;
            }
        }
        Ok(())
    }

    /// Move an accounted session (recorded). The default echoes a minimal view.
    pub async fn insert_session_before(
        &self,
        workspace_id: WorkspaceId,
        session_id: SessionId,
        before_session_id: Option<SessionId>,
    ) -> Result<WorkspaceView, String> {
        self.record(
            "insertSessionBefore",
            vec![
                json(&workspace_id),
                json(&session_id),
                option_json(&before_session_id),
            ],
        );
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs
                .insert_session_before(workspace_id.clone(), session_id.clone(), before_session_id)
                .await
            {
                return result;
            }
        }
        Ok(WorkspaceView {
            workspace_id,
            title: String::new(),
            path: String::new(),
            session_ids: vec![session_id],
            created_at: None,
            updated_at: None,
        })
    }

    /// Archive a session (recorded). The default mirrors the production face's
    /// observable effect: the id joins the list state's archive set.
    pub async fn archive_session(&self, session_id: SessionId) -> Result<(), String> {
        self.record("archiveSession", vec![json(&session_id)]);
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.archive_session(session_id.clone()).await {
                return result;
            }
        }
        self.update(|draft| draft.archived_session_ids.push(session_id))
            .await;
        Ok(())
    }

    /// Unarchive a session (recorded). The default removes the id from the archive set.
    pub async fn unarchive_session(&self, session_id: SessionId) -> Result<(), String> {
        self.record("unarchiveSession", vec![json(&session_id)]);
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.unarchive_session(session_id.clone()).await {
                return result;
            }
        }
        self.update(move |draft| draft.archived_session_ids.retain(|id| *id != session_id))
            .await;
        Ok(())
    }

    /// Pin a session (recorded). The default makes the id lead the pin set.
    pub async fn pin_session(&self, session_id: SessionId) -> Result<(), String> {
        self.record("pinSession", vec![json(&session_id)]);
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.pin_session(session_id.clone()).await {
                return result;
            }
        }
        self.update(move |draft| {
            draft.pinned_session_ids.retain(|id| *id != session_id);
            draft.pinned_session_ids.insert(0, session_id.clone());
        })
        .await;
        Ok(())
    }

    /// Unpin a session (recorded). The default removes the id from the pin set.
    pub async fn unpin_session(&self, session_id: SessionId) -> Result<(), String> {
        self.record("unpinSession", vec![json(&session_id)]);
        if let Some(stubs) = self.stubs() {
            if let Some(result) = stubs.unpin_session(session_id.clone()).await {
                return result;
            }
        }
        self.update(move |draft| draft.pinned_session_ids.retain(|id| *id != session_id))
            .await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_and_pin_defaults_update_snapshot() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let workspaces = TestWorkspaces::new();
                let session = SessionId::from("s1");
                workspaces.archive_session(session.clone()).await.unwrap();
                workspaces.pin_session(session.clone()).await.unwrap();
                let snapshot = workspaces.list.get_snapshot();
                assert_eq!(snapshot.archived_session_ids, [session.clone()]);
                assert_eq!(snapshot.pinned_session_ids, [session.clone()]);
                workspaces.unpin_session(session.clone()).await.unwrap();
                workspaces.unarchive_session(session).await.unwrap();
                let snapshot = workspaces.list.get_snapshot();
                assert!(snapshot.archived_session_ids.is_empty());
                assert!(snapshot.pinned_session_ids.is_empty());
            })
    }

    #[test]
    fn default_actions_are_inert_echoes_and_recorded() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let workspaces = TestWorkspaces::new();
                let created = workspaces
                    .create(WorkspaceCreateInput {
                        path: "/tmp/a".into(),
                    })
                    .await
                    .unwrap();
                assert_eq!(created.workspace_id.as_str(), "ws-/tmp/a");
                assert_eq!(created.title, "/tmp/a");
                let calls = workspaces.calls.lock().unwrap();
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].method, "create");
            })
    }
}
