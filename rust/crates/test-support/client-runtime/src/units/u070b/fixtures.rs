//! Controller and UI-domain fixture shapes for the client test runtime.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use dsh_api_session_controller::units::u003::{
    ClientSessionSummary, HistoryLoadStatus, OpenState, SessionEventLikeEntry, SessionId,
    SessionSnapshot,
};
use serde_json::Value;

use super::core::AbortSignal;

/// Boxed future used by scripted asynchronous test behavior.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One scripted session verb. Arguments are transported as JSON-compatible
/// values so feature-specific casts retain the same open extension surface as
/// the TypeScript fixture object.
pub type SessionVerb =
    Arc<dyn Fn(Vec<Value>) -> BoxFuture<'static, Result<Value, String>> + Send + Sync + 'static>;

/// Fixture overrides for the session behavior face. A verb absent from this
/// map remains fail-loud; a present verb is invoked verbatim.
pub type SessionBehaviorOverrides = HashMap<String, SessionVerb>;

/// Synchronous act-equivalent mutation runner shared by runtime objects.
///
/// Native tests do not have React's microtask/act boundary. The runner still
/// owns the mutation publication step so a GPUI or future UI adapter can wrap
/// frame flushing without changing fixture behavior.
pub type Stabilizer = Arc<dyn Fn(&mut dyn FnMut()) + Send + Sync + 'static>;

/// The default stabilizer: run the mutation immediately.
pub fn immediate_stabilizer() -> Stabilizer {
    Arc::new(|mutation| mutation())
}

/// Optional shared initial-opening barrier for a fixture's client generation.
pub type InitialOpen =
    Arc<dyn Fn(AbortSignal) -> BoxFuture<'static, Result<(), String>> + Send + Sync + 'static>;

/// Session fixture accepted by [`super::sessions::TestSessions::add`].
#[derive(Clone, Default)]
pub struct SessionFixture {
    pub id: String,
    /// Snapshot fields merged over [`session_snapshot`]. The complete value is
    /// supplied natively because Rust has no structural partial merge.
    pub snapshot: Option<SessionSnapshot>,
    /// List-row fields merged over the defaults derived from `id`.
    pub summary: Option<ClientSessionSummary>,
    /// Session behavior verbs the feature under test calls.
    pub session: SessionBehaviorOverrides,
    /// Initial contiguous event window consumed by conversation assembly.
    pub events: Option<Vec<SessionEventLikeEntry>>,
    /// Whether the initial event window has an older page.
    pub has_more: Option<bool>,
    /// Optional shared initial-opening barrier.
    pub initial_open: Option<InitialOpen>,
}

/// A complete quiescent Session Controller snapshot.
pub fn session_snapshot(session_id: SessionId) -> SessionSnapshot {
    SessionSnapshot {
        session_id,
        pending_submissions: Vec::new(),
        running: false,
        subagent: None,
        removed: false,
        open_state: OpenState::Open,
        open_error: None,
        has_more: false,
        loading_older: false,
        history_load_status: HistoryLoadStatus::Idle,
        history_was_partial: false,
        prompt_error: None,
        blank: false,
        last_agent_error: None,
        prompt_attempted: false,
        awaiting_first_turn: false,
    }
}

/// Target-neutral conversation snapshot. Conversation data is raw
/// JSON-compatible projection state in this migration unit because the
/// conversation owner crate owns its concrete target model.
pub fn conversation_snapshot(overrides: Option<Value>) -> Value {
    merge_json_object(Value::Object(Default::default()), overrides)
}

/// Chat target snapshot. The empty Chat snapshot is object-shaped projection
/// state; overrides replace top-level keys exactly like object spread.
pub fn chat_snapshot(overrides: Option<Value>) -> Value {
    merge_json_object(Value::Object(Default::default()), overrides)
}

fn merge_json_object(base: Value, overrides: Option<Value>) -> Value {
    let Some(overrides) = overrides else {
        return base;
    };
    let mut base = base;
    let (Some(base_object), Some(override_object)) = (base.as_object_mut(), overrides.as_object())
    else {
        return overrides;
    };
    for (key, value) in override_object {
        base_object.insert(key.clone(), value.clone());
    }
    base
}

/// Workspace list row used by the workspace test double. Fields mirror the
/// controller's wire view; additional wire fields are preserved in `extra`.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceView {
    pub workspace_id: String,
    pub title: String,
    pub path: String,
    pub session_ids: Vec<String>,
    pub extra: HashMap<String, Value>,
}

impl WorkspaceView {
    pub fn new(
        workspace_id: impl Into<String>,
        title: impl Into<String>,
        path: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            title: title.into(),
            path: path.into(),
            session_ids: Vec::new(),
            extra: HashMap::new(),
        }
    }
}

/// Immutable Workspace Controller snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceSnapshot {
    pub items: Vec<WorkspaceView>,
    pub archived_session_ids: Vec<String>,
    pub pinned_session_ids: Vec<String>,
    pub state: WorkspaceSnapshotState,
    pub phase: WorkspaceListPhase,
    pub error: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceSnapshotState {
    Idle,
    Loading,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceListPhase {
    Pending,
    Ready,
}

/// A ready Workspace Controller snapshot with no Workspace rows.
pub fn workspace_snapshot() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
        items: Vec::new(),
        archived_session_ids: Vec::new(),
        pinned_session_ids: Vec::new(),
        state: WorkspaceSnapshotState::Idle,
        phase: WorkspaceListPhase::Ready,
        error: None,
    }
}

/// Construct a scripted asynchronous successful verb.
pub fn verb_value(value: Value) -> SessionVerb {
    Arc::new(move |_| {
        let value = value.clone();
        Box::pin(async move { Ok(value) })
    })
}

/// Construct a scripted asynchronous failing verb.
pub fn verb_error(message: impl Into<String>) -> SessionVerb {
    let message = message.into();
    Arc::new(move |_| {
        let message = message.clone();
        Box::pin(async move { Err(message) })
    })
}
