//! Narrow Host runtime facades consumed by the runner.
//!
//! These are integration seams, not simplified product behavior: the native composition layer
//! adapts its Agent, event bus, service directory, and Gateway liveness to these exact traits.

use serde::Serialize;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::tokio::sync::Notify;

/// Cooperative cancellation equivalent to the relevant `AbortSignal` behavior.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    aborted: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
        self.notify.notify_one();
    }
    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
    pub async fn cancelled(&self) {
        if self.is_aborted() {
            return;
        }
        self.notify.notified().await;
    }
}

/// Text steered/injected into the owning Agent's next model-visible context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserMessage {
    pub text: String,
    pub source_kind: &'static str,
}

impl UserMessage {
    pub fn cordis(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            source_kind: "cordis-host-runner",
        }
    }
}

type MessageHook = Arc<dyn Fn(UserMessage) + Send + Sync>;

/// Agent facade. Identity is authoritative; hooks reproduce `steer` and `inject`.
#[derive(Clone, Default)]
pub struct AgentHandle {
    pub id: String,
    steer_hook: Option<MessageHook>,
    inject_hook: Option<MessageHook>,
}

impl std::fmt::Debug for AgentHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentHandle").field("id", &self.id).finish()
    }
}

impl AgentHandle {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }
    pub fn with_steer(mut self, hook: impl Fn(UserMessage) + Send + Sync + 'static) -> Self {
        self.steer_hook = Some(Arc::new(hook));
        self
    }
    pub fn with_inject(mut self, hook: impl Fn(UserMessage) + Send + Sync + 'static) -> Self {
        self.inject_hook = Some(Arc::new(hook));
        self
    }
    pub fn steer(&self, message: UserMessage) {
        if let Some(hook) = &self.steer_hook {
            hook(message);
        }
    }
    pub fn inject(&self, message: UserMessage) {
        if let Some(hook) = &self.inject_hook {
            hook(message);
        }
    }
}

/// Typed event emission facade. Payloads are serialized at this boundary so integration can
/// forward either native typed events or the existing RPC event transport without changing behavior.
pub trait EventSink: Send + Sync {
    fn emit(&self, name: &'static str, payload: Value);
}

/// Recording sink useful for embedding and behavior tests.
#[derive(Debug, Default)]
pub struct RecordingEventSink {
    events: Mutex<Vec<(String, Value)>>,
}

impl RecordingEventSink {
    pub fn events(&self) -> Vec<(String, Value)> {
        self.events.lock().expect("event recorder poisoned").clone()
    }
}

impl EventSink for RecordingEventSink {
    fn emit(&self, name: &'static str, payload: Value) {
        self.events
            .lock()
            .expect("event recorder poisoned")
            .push((name.to_owned(), payload));
    }
}

impl EventSink for Vec<(String, Value)> {
    fn emit(&self, _name: &'static str, _payload: Value) {
        // A shared immutable Vec cannot receive events; production integrations implement the trait directly.
    }
}

pub fn emit_json<T: Serialize>(sink: &dyn EventSink, name: &'static str, payload: &T) {
    sink.emit(name, serde_json::to_value(payload).unwrap_or(Value::Null));
}

/// Process-global Agent directory facade (`ctx.agents` in the TypeScript composition).
pub trait AgentDirectory: Send + Sync {
    fn get(&self, id: &str) -> Option<AgentHandle>;
}

/// Empty directory for isolated native embedding.
pub struct NoAgents;
impl AgentDirectory for NoAgents {
    fn get(&self, _id: &str) -> Option<AgentHandle> {
        None
    }
}
