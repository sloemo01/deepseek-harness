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

// Canonical core-tools adapter below. Filesystem and working-directory stay
// injected; registration, validation, execution context, errors, schemas,
// and rendering bind `dsh-core-tools`.
use std::future::Future;
use std::pin::Pin;

use dsh_core_agent::{Agent, CancelCause, CancelSource};
use dsh_core_tools::units::u022a::{ToolRegistration, ToolRegistry};
use dsh_core_tools::units::u022b::{ContentBlock, DefineToolOptions, ToolDefinition, define_tool};
use serde_json::json;

use crate::units::u022b::schema::{TOOL_DESCRIPTION, TOOL_NAME};
use crate::units::u022b::tool::PresentTool;
use crate::units::u022b::types::{PresentArgs, PresentOutput};

pub type BoxedResultFuture<T> = Pin<Box<dyn Future<Output = Result<T, HarnessError>> + Send>>;

struct AbortJoinOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortJoinOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub type EnsureWorkingDirectoryFn =
    dyn Fn(Arc<Agent>, Cancellation) -> BoxedResultFuture<String> + Send + Sync;

fn parameter_schema_spec() -> serde_json::Value {
    json!({
        "files": {"type":"array","required":true,"description":"Usually the 1-2 most important deliverables; at most 4 per call.","items":{"type":"object","additionalProperties":false,"properties":{"path":{"type":"string","required":true,"description":"Path of an existing regular file. Relative paths use the Session working directory."},"description":{"type":"string","description":"Brief description for the user."}}}}
    })
}

fn output_schema_spec() -> serde_json::Value {
    json!({
        "type":"object","additionalProperties":false,"properties":{"turn":{"type":"integer","required":true},"files":{"type":"array","required":true,"items":{"type":"object","additionalProperties":false,"properties":{"path":{"type":"string","required":true},"description":{"type":"string"}}}}}
    })
}

struct AgentPresentSession {
    agent: Arc<Agent>,
}

impl PresentSession for AgentPresentSession {
    fn turn_boundary(&self) -> crate::units::u022b::types::TurnBoundary {
        let boundary = self.agent.turn_boundary();
        crate::units::u022b::types::TurnBoundary {
            open_turn_start_seq: boundary.open_turn_start_seq,
            last_turn: boundary.last_turn,
        }
    }

    fn append(&self, event: &str, data: serde_json::Value) {
        let _ = self.agent.append_event(event, data);
    }
}

struct CanonicalPresentExecution {
    agent: Option<Arc<Agent>>,
    call_id: ToolCallId,
    cancellation: Cancellation,
    ensure: Arc<EnsureWorkingDirectoryFn>,
}

#[async_trait]
impl PresentExecution for CanonicalPresentExecution {
    fn session(&self) -> Option<Arc<dyn PresentSession>> {
        self.agent
            .clone()
            .map(|agent| Arc::new(AgentPresentSession { agent }) as Arc<dyn PresentSession>)
    }
    fn call_id(&self) -> &ToolCallId {
        &self.call_id
    }
    fn signal(&self) -> &Cancellation {
        &self.cancellation
    }
    async fn ensure_working_directory(&self) -> Result<String, HarnessError> {
        let agent = self.agent.clone().ok_or_else(|| {
            HarnessError::from(
                dsh_core_tools::units::u022b::ToolContextUnavailableError::new(
                    "present requires an agent Session",
                ),
            )
        })?;
        (self.ensure)(agent, self.cancellation.clone()).await
    }
}

/// Build the canonical `present` tool definition around the validated plugin
/// body and its injected filesystem/working-directory services.
pub fn present_tool_definition(
    tool: Arc<PresentTool>,
    fs: Arc<dyn PresentFs>,
    ensure_working_directory: Arc<EnsureWorkingDirectoryFn>,
) -> Result<ToolDefinition, HarnessError> {
    define_tool(DefineToolOptions {
        name: TOOL_NAME.to_string(),
        description: TOOL_DESCRIPTION.to_string(),
        parameters: parameter_schema_spec(),
        output_schema: output_schema_spec(),
        render: Arc::new(|_args, value| {
            let output: PresentOutput = serde_json::from_value(value.clone())
                .map_err(|error| HarnessError::type_error(error.to_string()))?;
            let text = output
                .files
                .iter()
                .map(|file| format!("Presented {}", file.path))
                .collect::<Vec<_>>()
                .join("\n");
            Ok(vec![ContentBlock::text_block(text)])
        }),
        presentation_meta: None,
        defer_loading: None,
        timeout_ms: None,
        is_concurrency_safe: Some(Arc::new(|_| false)),
        execute: Arc::new(move |args, exec| {
            let tool = tool.clone();
            let fs = fs.clone();
            let ensure = ensure_working_directory.clone();
            Box::pin(async move {
                let typed: PresentArgs = serde_json::from_value(args)
                    .map_err(|error| HarnessError::type_error(error.to_string()))?;
                let caller_signal = exec.signal();
                let (source, cancellation) = CancelSource::new();
                let relay = if caller_signal.aborted() {
                    source.cancel(CancelCause::User);
                    None
                } else {
                    Some(tokio::spawn(async move {
                        caller_signal.wait().await;
                        source.cancel(CancelCause::User);
                    }))
                };
                let _relay_cleanup = relay.map(AbortJoinOnDrop);
                let execution = CanonicalPresentExecution {
                    agent: exec.agent.clone(),
                    call_id: ToolCallId::from(exec.call_id.as_str()),
                    cancellation,
                    ensure,
                };
                let output = tool
                    .execute(typed, &execution, fs.as_ref())
                    .await
                    .map_err(crate::units::u022b::errors::PresentFailure::into_harness_error)?;
                serde_json::to_value(output)
                    .map_err(|error| HarnessError::type_error(error.to_string()))
            })
        }),
        project_content: None,
        finalize_content: None,
        present_call: None,
        present_result: None,
    })
}

/// Register `present` on the canonical registry.
pub fn apply(
    registry: &ToolRegistry,
    fs: Arc<dyn PresentFs>,
    ensure_working_directory: Arc<EnsureWorkingDirectoryFn>,
    config: crate::units::u022b::tool::Config,
) -> Result<(ToolRegistration, Arc<PresentTool>), HarnessError> {
    let tool = Arc::new(PresentTool::new(config).map_err(HarnessError::type_error)?);
    registry.add_result_observer(Arc::new(PresentToolResultObserver { tool: tool.clone() }));
    let definition = present_tool_definition(tool.clone(), fs, ensure_working_directory)?;
    let registration = registry.register(Arc::new(definition))?;
    Ok((registration, tool))
}

/// Canonical `tools/result` observer that commits durable deliveries.
pub struct PresentToolResultObserver {
    tool: Arc<PresentTool>,
}

impl dsh_core_tools::units::u022b::ToolResultObserver for PresentToolResultObserver {
    fn observe(
        &self,
        exec: &dsh_core_tools::units::u022b::ToolRunContext,
        result: &dsh_core_tools::units::u022b::ToolExecutionResult,
    ) -> dsh_core_tools::units::u022b::BoxFuture<'static, Result<(), HarnessError>> {
        let tool = self.tool.clone();
        let is_present = exec.name == TOOL_NAME;
        let call_id = ToolCallId::from(exec.call_id.as_str());
        let is_error = result.is_error;
        Box::pin(async move {
            if is_present {
                tool.on_tool_result(&call_id, is_error);
            }
            Ok(())
        })
    }
}
