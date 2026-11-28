//! Narrow cross-lane facades the present tool consumes.
//!
//! CROSS-LANE FACADES: in TypeScript these surfaces are the injected services
//! `ctx.fs` (`@deepseek-ai/dsh-fs`), `ctx.workingDirectory`
//! (`@deepseek-ai/dsh-working-directory`), `ctx.agents`
//! (`@deepseek-ai/dsh-agent`), the Session append API
//! (`@deepseek-ai/dsh-session`), and the tool-execution context
//! (`@deepseek-ai/dsh-tools`). Those crates are owned by other migration
//! lanes and are not yet implemented in Rust. These traits narrow each
//! surface to exactly what `present` uses; integration should implement them
//! as thin adapters over the real services and delete nothing here.

use std::sync::Arc;

use dsh_core::ids::ToolCallId;
use dsh_core_agent::Cancellation;
use dsh_prelude::async_trait;

use crate::units::u022b::errors::HarnessError;
use crate::units::u022b::types::{FsInfo, FsPathInfo, FsTarget, TurnBoundary};

/// The slice of the filesystem Service Definition (`ctx.fs`) the tool uses.
///
/// Method signatures mirror the TypeScript service:
/// - `lstat(path, { cwd }, signal)` reports path-level metadata without
///   following the final symlink, `None` when the path entry is absent.
/// - `resolve(path, { cwd, signal })` resolves a path against the Session
///   working directory into a stable target identity.
/// - `stat(target, signal)` reports target metadata, `None` when absent.
/// - `processPath(target)` projects the backend target into the process-local
///   path the user opens.
#[async_trait]
pub trait PresentFs: Send + Sync {
    async fn lstat(
        &self,
        path: &str,
        cwd: &str,
        signal: &Cancellation,
    ) -> Result<Option<FsPathInfo>, HarnessError>;

    async fn resolve(
        &self,
        path: &str,
        cwd: &str,
        signal: &Cancellation,
    ) -> Result<FsTarget, HarnessError>;

    async fn stat(
        &self,
        target: &FsTarget,
        signal: &Cancellation,
    ) -> Result<Option<FsInfo>, HarnessError>;

    fn process_path(&self, target: &FsTarget) -> String;
}

/// The agent/session-scoped context of one tool execution.
///
/// In TypeScript the body reads `exec.agent`, `exec.callId`, and
/// `exec.signal`; the working-directory surface is the injected service call
/// `ctx.workingDirectory.ensure(exec.agent, exec.signal)`, narrowed here onto
/// the execution because the agent is only ever the calling one.
#[async_trait]
pub trait PresentExecution: Send + Sync {
    /// The calling agent's Session handle, or `None` when the call lacks an
    /// agent Session (`exec.agent === undefined` in TypeScript).
    fn session(&self) -> Option<Arc<dyn PresentSession>>;

    /// The durable identity of this tool call.
    fn call_id(&self) -> &ToolCallId;

    /// The caller's cancellation signal.
    fn signal(&self) -> &Cancellation;

    /// Ensure and return the Session working directory
    /// (`ctx.workingDirectory.ensure(exec.agent, exec.signal)`).
    async fn ensure_working_directory(&self) -> Result<String, HarnessError>;
}

/// The slice of one Session the tool reads and writes.
///
/// `turn_boundary` is the `ctx.agents.turnBoundaryOf(session)` projection
/// read; `append` is the durable `session.append(event, data)` commit.
#[async_trait]
pub trait PresentSession: Send + Sync {
    fn turn_boundary(&self) -> TurnBoundary;

    /// Append one durable session event. The TypeScript call is not awaited
    /// by the listener, so this surface is synchronous fire-and-commit.
    fn append(&self, event: &str, data: serde_json::Value);
}
