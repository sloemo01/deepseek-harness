//! Narrow cross-lane facades used by the approval service.
//!
//! The Session, Agent, scope, and system-prompt migration units are owned by
//! neighboring lanes. These traits deliberately expose only the operations the
//! TypeScript oracle consumes; production adapters should implement them over
//! the real `Session` and `Agent` types when those lanes land. No fallback or
//! compatibility behavior is hidden here: event append failures propagate.

use std::sync::{Arc, Mutex};

use dsh_prelude::{anyhow, serde_json::Value};

use super::types::UserApprovalMessage;

/// One committed Session event reduced to the fields the approval projection
/// consumes. The owning Session adapter supplies records in commit order.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalSessionEvent {
    pub kind: String,
    pub data: Value,
}

impl ApprovalSessionEvent {
    pub fn new(kind: impl Into<String>, data: Value) -> Self {
        Self {
            kind: kind.into(),
            data,
        }
    }
}

/// The exact Session surface consumed by `ApprovalService`.
///
/// `append` corresponds to the oracle's synchronous committing `session.append`;
/// `snapshot_events` is the read side a session-projection adapter uses to
/// reconstruct committed events. Implementations must surface append failures
/// rather than pretending an audit record exists.
pub trait ApprovalSession: Send + Sync {
    /// Append one committed log event with an already encoded payload.
    fn append(&self, kind: &str, data: Value) -> Result<(), anyhow::Error>;

    /// Read the committed event prefix in order. The approval projection folds
    /// only `turn/start`, `turn/end`, and `approval/policy` and ignores all
    /// other records, exactly like its TypeScript `apply` default branch.
    fn snapshot_events(&self) -> Vec<ApprovalSessionEvent>;
}

/// The exact Agent surface consumed by the oracle.
pub trait ApprovalAgent: Send + Sync {
    /// Session receiving the audit and policy events.
    fn session(&self) -> Arc<dyn ApprovalSession>;

    /// Queue one user-role message for the agent's next model step. The real
    /// Agent lane should implement this as `agent.inject(message)`.
    fn inject_policy_notice(&self, message: UserApprovalMessage) -> Result<(), anyhow::Error>;
}

/// Identity key for the exact agent object used in scoped dispatch.
///
/// Cordis scope identity in TypeScript is object identity. In Rust the canonical
/// agent handle is an `Arc`; adapters must reuse the same allocation for the
/// same logical live agent rather than wrapping it repeatedly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ApprovalAgentKey(usize);

impl ApprovalAgentKey {
    pub fn of(agent: &Arc<dyn ApprovalAgent>) -> Self {
        Self(Arc::as_ptr(agent) as *const () as usize)
    }
}

/// In-memory implementation of the session facade.
///
/// This is a real event log suitable for unit tests, headless embeddings, and
/// adapter development, but it is not the durable Session implementation: the
/// Session lane owns persistence, envelopes, observer broadcast, and recovery.
#[derive(Debug, Default)]
pub struct MemoryApprovalSession {
    events: Mutex<Vec<ApprovalSessionEvent>>,
}

impl MemoryApprovalSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Convenience for tests and embeddings seeding the standard turn boundary.
    pub fn open_turn(&self) -> Result<(), anyhow::Error> {
        self.append("turn/start", dsh_prelude::serde_json::json!({"turn":1}))
    }

    /// Convenience for tests and embeddings closing the standard turn boundary.
    pub fn close_turn(&self) -> Result<(), anyhow::Error> {
        self.append(
            "turn/end",
            dsh_prelude::serde_json::json!({"turn":1,"reason":{"kind":"completed"}}),
        )
    }

    pub fn events_of_kind(&self, kind: &str) -> Vec<ApprovalSessionEvent> {
        self.snapshot_events()
            .into_iter()
            .filter(|event| event.kind == kind)
            .collect()
    }
}

impl ApprovalSession for MemoryApprovalSession {
    fn append(&self, kind: &str, data: Value) -> Result<(), anyhow::Error> {
        self.events
            .lock()
            .map_err(|_| anyhow::anyhow!("memory approval session event log is poisoned"))?
            .push(ApprovalSessionEvent::new(kind, data));
        Ok(())
    }

    fn snapshot_events(&self) -> Vec<ApprovalSessionEvent> {
        self.events
            .lock()
            .expect("memory approval session event log is poisoned")
            .clone()
    }
}
