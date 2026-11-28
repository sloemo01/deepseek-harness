//! Narrow cross-lane facades required by the Session-control tool.
//!
//! The Rust core tool registry, Agent object, API Session controller, and
//! Workspace registry are being migrated in parallel units. These traits copy
//! only the operations and ordering contracts consumed by
//! `packages/session/tool-session-control/src/index.ts`; integration should
//! adapt the real services to them rather than widening this tool's behavior.

use super::errors::{RemoteError, SessionControlError};
use super::message::RelayUserMessage;
use super::signal::AbortSignal;
use dsh_core::ids::SessionId;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Live Agent operations needed by this tool.
///
/// `steer` is synchronous exactly like the TypeScript Agent inbox operation:
/// success means the target inbox accepted the message, not that a turn ran.
/// Implementations must return the same error message they would have thrown.
pub trait SessionControlAgent: Send + Sync {
    fn id(&self) -> SessionId;
    fn steer(&self, message: RelayUserMessage) -> Result<(), SessionControlError>;
}

/// Result union of `ctx.sessionController.resolveAgent(id)`.
#[derive(Clone)]
pub enum ResolveAgentResult {
    Agent(Arc<dyn SessionControlAgent>),
    Error(RemoteError),
}

impl ResolveAgentResult {
    pub fn agent(agent: Arc<dyn SessionControlAgent>) -> Self {
        Self::Agent(agent)
    }

    pub fn error(error: RemoteError) -> Self {
        Self::Error(error)
    }
}

/// Ordinary Session activation seam.
///
/// Contract note for integrators: the tool spawns the returned future before
/// checking cancellation, mirroring JavaScript's eager Promise evaluation.
/// Cancellation drops only the tool's join handle, which detaches rather than
/// cancelling the Tokio task. Implementations must therefore treat the future
/// as controller-owned work: once it begins, cancellation of one waiter must
/// not retract the shared restoration or its resulting resident Agent.
/// Owned wait future for one controller admission. The `'static` boundary lets
/// the tool detach the wait on cancellation while the controller operation
/// continues, matching the uncancelable JavaScript Promise.
pub type ResolveAgentFuture = Pin<Box<dyn Future<Output = ResolveAgentResult> + Send + 'static>>;

pub trait SessionControllerFacade: Send + Sync {
    fn resolve_agent(&self, session_id: SessionId) -> ResolveAgentFuture;
}

/// Workspace archive projection seam. The tool reads this live list both
/// before activation and again after activation settles.
pub trait WorkspaceRegistryFacade: Send + Sync {
    fn archived_session_ids(&self) -> Vec<SessionId>;
}

/// Concrete service wrappers make dependency injection through Rust `Any`
/// downcasting explicit while the real service crates remain in flight.
#[derive(Clone)]
pub struct SessionControllerHandle(pub Arc<dyn SessionControllerFacade>);

impl SessionControllerHandle {
    pub fn new(controller: Arc<dyn SessionControllerFacade>) -> Self {
        Self(controller)
    }
}

impl std::ops::Deref for SessionControllerHandle {
    type Target = dyn SessionControllerFacade;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

#[derive(Clone)]
pub struct WorkspaceRegistryHandle(pub Arc<dyn WorkspaceRegistryFacade>);

impl WorkspaceRegistryHandle {
    pub fn new(registry: Arc<dyn WorkspaceRegistryFacade>) -> Self {
        Self(registry)
    }
}

impl std::ops::Deref for WorkspaceRegistryHandle {
    type Target = dyn WorkspaceRegistryFacade;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}

/// Execution context handed to the tool body by the caller-side executor.
#[derive(Clone)]
pub struct ToolExecutionContext {
    pub agent: Option<Arc<dyn SessionControlAgent>>,
    pub signal: AbortSignal,
}

impl ToolExecutionContext {
    pub fn new(agent: Option<Arc<dyn SessionControlAgent>>, signal: AbortSignal) -> Self {
        Self { agent, signal }
    }
}

/// RAII-style registration disposal. Implementations must make `dispose`
/// idempotent; plugin unload may race an explicit administrative removal.
pub trait ToolRegistrationHandle: Send {
    fn dispose(self: Box<Self>);
}

/// Narrow registry seam for this one tool registration. The concrete tool is
/// retained so the eventual core registry adapter can project its schema,
/// executor, and presenters without erasing behavior.
pub trait ToolRegistryFacade: Send + Sync {
    fn register_session_send_message(
        &self,
        tool: super::tool::SessionSendMessageTool,
    ) -> Result<Box<dyn ToolRegistrationHandle>, String>;
}

#[derive(Clone)]
pub struct ToolRegistryHandle(pub Arc<dyn ToolRegistryFacade>);

impl ToolRegistryHandle {
    pub fn new(registry: Arc<dyn ToolRegistryFacade>) -> Self {
        Self(registry)
    }
}

impl std::ops::Deref for ToolRegistryHandle {
    type Target = dyn ToolRegistryFacade;

    fn deref(&self) -> &Self::Target {
        &*self.0
    }
}
