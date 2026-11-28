//! Shared invocation stages and the two exported fixture execution helpers.
//!
//! The product owner of the tool registry and executor remains the core tools
//! migration. This module preserves the public behavior consumed by the
//! TypeScript testkit behind a narrow service seam so fixture execution has
//! canonical values rather than losing them through a presentation-only API.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_cordis::Context;
use dsh_llm_llm::units::u085a::ContentBlock;
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;

use super::definition::FixtureToolDefinition;
use super::schema::validate_json_schema_value;
use super::types::{
    APPROVAL_SERVICE_KEY, ModelToolFixtureInput, OpaqueAgent, OpaqueResolvedToolSet,
    PostToolDecision, PreToolDecision, TOOLS_SERVICE_KEY, ToolBatchInput, ToolBatchResult,
    ToolCallResult, ToolErrorInfo, ToolExecutionInput, ToolExecutionMode, ToolExecutionResult,
    ToolExecutionToken, ToolFixtureError, ToolGuardDenial, ToolRunContext,
    tool_aborted_before_dispatch_result, tool_aborted_result, tool_error_result,
};

/// Object-safe continuation passed through the executor's around-dispatch chain.
pub type DispatchContinuation = dyn Fn() -> super::definition::FixtureFuture<Result<ToolExecutionResult, ToolFixtureError>>
    + Send
    + Sync;

/// Narrow service seam corresponding to the parts of TypeScript `ToolsService`
/// and its selected executor used by this testkit.
#[async_trait]
pub trait ToolTestkitToolsService: Send + Sync {
    /// Resolve the executable definition for this exact call, applying step admission.
    fn executable(
        &self,
        name: &str,
        agent: Option<&OpaqueAgent>,
        tool_set: Option<&OpaqueResolvedToolSet>,
    ) -> Option<Arc<dyn FixtureToolDefinition>>;

    /// `tools/pre-execute` policy. The default is the TypeScript waterfall fallback.
    async fn pre_execute(
        &self,
        _exec: &ToolRunContext,
    ) -> Result<PreToolDecision, ToolFixtureError> {
        Ok(PreToolDecision::Allow)
    }

    /// Monotonic deny-only guards evaluated after pre-execute and approval.
    fn check_guards(&self, _exec: &ToolRunContext) -> Option<ToolGuardDenial> {
        None
    }

    /// Around-dispatch chain. Implementations must invoke `dispatch` exactly
    /// when the TypeScript waterfall listener invokes `next()`; skipping it is
    /// a legitimate wrapper result, while throwing rejects through `Err`.
    async fn execute_with_wrappers(
        &self,
        _exec: ToolRunContext,
        dispatch: Arc<DispatchContinuation>,
    ) -> Result<ToolExecutionResult, ToolFixtureError> {
        dispatch().await
    }

    /// `tools/post-execute` policy. The default is the TypeScript waterfall fallback.
    async fn post_execute(
        &self,
        _exec: &ToolRunContext,
        _result: &ToolExecutionResult,
    ) -> Result<PostToolDecision, ToolFixtureError> {
        Ok(PostToolDecision::accept())
    }

    /// Observer notification equivalent to `tools/result`. Observers have no
    /// mutation channel; failures are contained by the service implementation.
    fn notify_result(&self, _exec: &ToolRunContext, _result: &ToolExecutionResult) {}

    /// Delegate a raw model batch to the selected executor.
    async fn execute_batch(
        &self,
        input: ToolBatchInput,
    ) -> Result<ToolBatchResult, ToolFixtureError>;
}

/// Concrete service handle stored in Cordis under `tools`.
///
/// A concrete wrapper is used because Rust `Any` downcasting cannot recover an
/// arbitrary implementation as a different trait-object type.
pub struct ToolsServiceHandle {
    service: Arc<dyn ToolTestkitToolsService>,
}

impl ToolsServiceHandle {
    pub fn new(service: Arc<dyn ToolTestkitToolsService>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> Arc<dyn ToolTestkitToolsService> {
        self.service.clone()
    }
}

/// Approval outcome exactly matching the TypeScript approval seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolApprovalOutcome {
    AllowedOnce,
    Rejected,
    Cancelled,
    Unavailable,
}

/// Approval request for one `ask` decision.
#[derive(Clone)]
pub struct ToolApprovalRequest {
    pub agent: OpaqueAgent,
    pub tool_name: String,
    pub call_id: String,
    pub reason: Option<String>,
    pub display_reason: Option<Value>,
    pub signal: tokio_util::sync::CancellationToken,
}

/// Opportunistic approval service seam.
#[async_trait]
pub trait ToolApprovalService: Send + Sync {
    async fn request(&self, request: ToolApprovalRequest) -> ToolApprovalOutcome;
}

/// Concrete approval handle stored in Cordis under `approval`.
pub struct ApprovalServiceHandle {
    service: Arc<dyn ToolApprovalService>,
}

impl ApprovalServiceHandle {
    pub fn new(service: Arc<dyn ToolApprovalService>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> Arc<dyn ToolApprovalService> {
        self.service.clone()
    }
}

fn tools_service(ctx: &Context) -> Result<Arc<dyn ToolTestkitToolsService>, ToolFixtureError> {
    ctx.get::<ToolsServiceHandle>(TOOLS_SERVICE_KEY)
        .map(|handle| handle.service())
        .ok_or_else(|| ToolFixtureError::plain("tools service is unavailable"))
}

fn approval_service(ctx: &Context) -> Option<Arc<dyn ToolApprovalService>> {
    ctx.get::<ApprovalServiceHandle>(APPROVAL_SERVICE_KEY)
        .map(|handle| handle.service())
}

struct ExecutionState {
    definition_at_prepare: Option<Arc<dyn FixtureToolDefinition>>,
    body_invoked: bool,
}

/// Dispatch-scoped fused signal plus its relay task. Aborting the relay on drop
/// mirrors the TypeScript listener cleanup without weakening cancellation.
struct FusedToolSignal {
    signal: tokio_util::sync::CancellationToken,
    relay: Option<dsh_prelude::tokio::task::JoinHandle<()>>,
}

impl Drop for FusedToolSignal {
    fn drop(&mut self) {
        if let Some(relay) = self.relay.take() {
            relay.abort();
        }
    }
}

fn fuse_tool_signals(
    caller: tokio_util::sync::CancellationToken,
    wrapper: tokio_util::sync::CancellationToken,
) -> FusedToolSignal {
    let signal = tokio_util::sync::CancellationToken::new();
    if caller.is_cancelled() || wrapper.is_cancelled() {
        signal.cancel();
        return FusedToolSignal {
            signal,
            relay: None,
        };
    }
    let fused = signal.clone();
    let relay = dsh_prelude::tokio::spawn(async move {
        dsh_prelude::tokio::select! {
            _ = caller.cancelled_owned() => fused.cancel(),
            _ = wrapper.cancelled_owned() => fused.cancel(),
        }
    });
    FusedToolSignal {
        signal,
        relay: Some(relay),
    }
}

/// Prepared invocation; immediate results retain whether post-execute is required.
pub struct ScheduledToolPreparation {
    pub exec: ToolRunContext,
    pub kind: ScheduledToolPreparationKind,
}

pub enum ScheduledToolPreparationKind {
    Dispatch,
    PostResult(ToolExecutionResult),
    FinalResult(ToolExecutionResult),
}

/// Dispatch outcome; `PostResult` receives post-execute while `FinalResult` bypasses it.
pub enum ScheduledToolDispatch {
    PostResult(ToolExecutionResult),
    FinalResult(ToolExecutionResult),
}

/// Shared invocation stages for direct fixture execution.
pub struct ToolExecutionPipeline {
    tools: Arc<dyn ToolTestkitToolsService>,
    approval: Option<Arc<dyn ToolApprovalService>>,
    states: Arc<Mutex<HashMap<ToolExecutionToken, ExecutionState>>>,
}

impl Clone for ToolExecutionPipeline {
    fn clone(&self) -> Self {
        Self {
            tools: self.tools.clone(),
            approval: self.approval.clone(),
            states: self.states.clone(),
        }
    }
}

impl ToolExecutionPipeline {
    /// Construct the default pipeline over `ctx.tools`, exactly as the TypeScript testkit does.
    pub fn new(ctx: &Context) -> Result<Self, ToolFixtureError> {
        Ok(Self::from_service(
            tools_service(ctx)?,
            approval_service(ctx),
        ))
    }

    /// Construct over an explicit service; integration tests use this when no
    /// Cordis activation is needed.
    pub fn from_service(
        tools: Arc<dyn ToolTestkitToolsService>,
        approval: Option<Arc<dyn ToolApprovalService>>,
    ) -> Self {
        Self {
            tools,
            approval,
            states: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn resolve_execution(&self, exec: &ToolRunContext) -> Option<Arc<dyn FixtureToolDefinition>> {
        self.tools
            .executable(exec.name(), exec.agent(), exec.tool_set())
    }

    /// Fail-closed scheduling mode classification: only an exact `true` opts in.
    pub fn execution_mode(&self, input: &ToolExecutionInput) -> ToolExecutionMode {
        if self
            .tools
            .executable(&input.name, input.agent.as_ref(), input.tool_set.as_ref())
            .is_some_and(|tool| tool.is_concurrency_safe(&input.arguments))
        {
            ToolExecutionMode::Parallel
        } else {
            ToolExecutionMode::Exclusive
        }
    }

    fn caller_cancelled(exec: &ToolRunContext) -> bool {
        exec.caller_signal().is_cancelled()
    }

    /// Snapshot input, assign identity, and run ordered pre-execute policy and guards.
    pub async fn prepare(&self, input: ToolExecutionInput) -> ScheduledToolPreparation {
        let exec = ToolRunContext::new(&input);
        let visible =
            self.tools
                .executable(&input.name, input.agent.as_ref(), input.tool_set.as_ref());
        self.states
            .lock()
            .expect("pipeline states poisoned")
            .insert(
                exec.token(),
                ExecutionState {
                    definition_at_prepare: visible,
                    body_invoked: false,
                },
            );

        if Self::caller_cancelled(&exec) {
            return ScheduledToolPreparation {
                exec,
                kind: ScheduledToolPreparationKind::FinalResult(
                    tool_aborted_before_dispatch_result(None),
                ),
            };
        }

        let gate = match self.tools.pre_execute(&exec).await {
            Ok(gate) => gate,
            Err(error) => {
                return ScheduledToolPreparation {
                    exec,
                    kind: ScheduledToolPreparationKind::FinalResult(tool_error_result(&error)),
                };
            }
        };
        let (decision, approval_cancelled) = match gate {
            PreToolDecision::Ask {
                reason,
                display_reason,
            } => self.service_ask(&exec, reason, display_reason).await,
            decision => (decision, false),
        };

        if Self::caller_cancelled(&exec) && approval_cancelled {
            return ScheduledToolPreparation {
                exec,
                kind: ScheduledToolPreparationKind::PostResult(
                    tool_aborted_before_dispatch_result(None),
                ),
            };
        }
        if matches!(decision, PreToolDecision::Cancel) {
            return ScheduledToolPreparation {
                exec,
                kind: ScheduledToolPreparationKind::PostResult(
                    tool_aborted_before_dispatch_result(None),
                ),
            };
        }

        let denial = match decision {
            PreToolDecision::Allow => self.tools.check_guards(&exec),
            PreToolDecision::Deny { reason, info } => Some(ToolGuardDenial { reason, info }),
            PreToolDecision::Cancel => unreachable!("cancel returned above"),
            PreToolDecision::Ask { .. } => unreachable!("ask is resolved before this point"),
        };
        if let Some(denial) = denial {
            let result = ToolExecutionResult::failure(denial.reason, denial.info);
            return ScheduledToolPreparation {
                exec,
                kind: ScheduledToolPreparationKind::PostResult(result),
            };
        }
        if Self::caller_cancelled(&exec) {
            return ScheduledToolPreparation {
                exec,
                kind: ScheduledToolPreparationKind::PostResult(
                    tool_aborted_before_dispatch_result(None),
                ),
            };
        }
        ScheduledToolPreparation {
            exec,
            kind: ScheduledToolPreparationKind::Dispatch,
        }
    }

    async fn service_ask(
        &self,
        exec: &ToolRunContext,
        reason: Option<String>,
        display_reason: Option<Value>,
    ) -> (PreToolDecision, bool) {
        let unavailable = |reason: String| {
            (
                PreToolDecision::Deny {
                    reason,
                    info: Some(ToolErrorInfo {
                        name: "ApprovalError".into(),
                        code: "APPROVAL_UNAVAILABLE".into(),
                        reason: None,
                    }),
                },
                false,
            )
        };
        let Some(approval) = &self.approval else {
            return unavailable(reason.unwrap_or_else(|| {
                format!(
                    "tool \"{}\" requires approval (not yet supported)",
                    exec.name()
                )
            }));
        };
        let Some(agent) = exec.agent().cloned() else {
            return unavailable(format!(
                "tool \"{}\" requires approval, but the call has no agent to route it through",
                exec.name()
            ));
        };
        let outcome = approval
            .request(ToolApprovalRequest {
                agent,
                tool_name: exec.name().to_owned(),
                call_id: exec.call_id().to_owned(),
                reason,
                display_reason,
                signal: exec.signal(),
            })
            .await;
        match outcome {
            ToolApprovalOutcome::AllowedOnce => (PreToolDecision::Allow, false),
            ToolApprovalOutcome::Rejected => (
                PreToolDecision::Deny {
                    reason: format!("the user rejected tool \"{}\"", exec.name()),
                    info: Some(ToolErrorInfo {
                        name: "ApprovalError".into(),
                        code: "APPROVAL_REJECTED".into(),
                        reason: None,
                    }),
                },
                false,
            ),
            ToolApprovalOutcome::Cancelled => (
                PreToolDecision::Deny {
                    reason: format!("approval for tool \"{}\" was cancelled", exec.name()),
                    info: Some(ToolErrorInfo {
                        name: "ApprovalError".into(),
                        code: "APPROVAL_CANCELLED".into(),
                        reason: None,
                    }),
                },
                true,
            ),
            ToolApprovalOutcome::Unavailable => (
                PreToolDecision::Deny {
                    reason: format!(
                        "tool \"{}\" requires approval, but no approval channel is available",
                        exec.name()
                    ),
                    info: Some(ToolErrorInfo {
                        name: "ApprovalError".into(),
                        code: "APPROVAL_UNAVAILABLE".into(),
                        reason: None,
                    }),
                },
                false,
            ),
        }
    }

    fn mark_body_invoked(&self, exec: &ToolRunContext) {
        if let Some(state) = self
            .states
            .lock()
            .expect("pipeline states poisoned")
            .get_mut(&exec.token())
        {
            state.body_invoked = true;
        }
    }

    fn body_invoked(&self, exec: &ToolRunContext) -> bool {
        self.states
            .lock()
            .expect("pipeline states poisoned")
            .get(&exec.token())
            .is_some_and(|state| state.body_invoked)
    }

    fn prepared_definition(&self, exec: &ToolRunContext) -> Option<Arc<dyn FixtureToolDefinition>> {
        self.states
            .lock()
            .expect("pipeline states poisoned")
            .get(&exec.token())
            .and_then(|state| state.definition_at_prepare.clone())
    }

    fn cancellation_result(
        &self,
        exec: &ToolRunContext,
        prior: Option<&ToolExecutionResult>,
    ) -> ToolExecutionResult {
        if self.body_invoked(exec) {
            tool_aborted_result(prior)
        } else {
            tool_aborted_before_dispatch_result(prior)
        }
    }

    fn is_unclassified_cancellation(error: &ToolFixtureError) -> bool {
        error.info.is_none() && error.plain_name.as_deref() == Some("AbortError")
    }

    fn cancellation_error_result(
        &self,
        exec: &ToolRunContext,
        error: &ToolFixtureError,
    ) -> ToolExecutionResult {
        ToolExecutionResult::failure(
            error.message.clone(),
            Some(ToolErrorInfo {
                name: "AbortError".into(),
                code: if self.body_invoked(exec) {
                    "ABORTED".into()
                } else {
                    "ABORTED_BEFORE_DISPATCH".into()
                },
                reason: None,
            }),
        )
    }

    fn wrapper_failure_result(
        &self,
        exec: &ToolRunContext,
        error: &ToolFixtureError,
    ) -> ToolExecutionResult {
        if exec.caller_signal().is_cancelled() && Self::is_unclassified_cancellation(error) {
            self.cancellation_error_result(exec, error)
        } else {
            tool_error_result(error)
        }
    }

    async fn dispatch_tool_body_fused(
        &self,
        exec: &ToolRunContext,
        signal: &tokio_util::sync::CancellationToken,
    ) -> Result<ToolExecutionResult, ToolFixtureError> {
        if signal.is_cancelled() {
            return Ok(tool_aborted_before_dispatch_result(None));
        }
        let Some(tool) = self.resolve_execution(exec) else {
            return Ok(tool_error_result(&ToolFixtureError::unknown_tool(
                exec.name(),
            )));
        };
        self.mark_body_invoked(exec);
        match tool.execute(exec.arguments().clone(), exec.clone()).await {
            Ok(returned) => {
                let result = match self.create_success_result(exec, tool.as_ref(), returned) {
                    Ok(result) => result,
                    Err(error) => return Ok(tool_error_result(&error)),
                };
                if signal.is_cancelled() {
                    Ok(tool_aborted_result(Some(&result)))
                } else {
                    Ok(result)
                }
            }
            Err(error) => {
                if signal.is_cancelled() && Self::is_unclassified_cancellation(&error) {
                    Ok(self.cancellation_error_result(exec, &error))
                } else {
                    Ok(tool_error_result(&error))
                }
            }
        }
    }

    async fn dispatch_tool_body(
        &self,
        exec: &ToolRunContext,
    ) -> Result<ToolExecutionResult, ToolFixtureError> {
        let wrapper_signal = exec.signal();
        let fused = fuse_tool_signals(exec.caller_signal(), wrapper_signal.clone());
        if fused.signal.is_cancelled() {
            return Ok(tool_aborted_before_dispatch_result(None));
        }
        exec.replace_signal(fused.signal.clone());
        let result = self.dispatch_tool_body_fused(exec, &fused.signal).await;
        exec.replace_signal(wrapper_signal);
        result
    }

    /// Run around-dispatch and the tool body.
    pub async fn dispatch(&self, exec: ToolRunContext) -> ScheduledToolDispatch {
        let pipeline = self.clone();
        let body_exec = exec.clone();
        let continuation: Arc<DispatchContinuation> = Arc::new(move || {
            let pipeline = pipeline.clone();
            let body_exec = body_exec.clone();
            Box::pin(async move { pipeline.dispatch_tool_body(&body_exec).await })
        });
        let result = match self
            .tools
            .execute_with_wrappers(exec.clone(), continuation)
            .await
        {
            Ok(result) => result,
            Err(error) => {
                return ScheduledToolDispatch::FinalResult(
                    self.wrapper_failure_result(&exec, &error),
                );
            }
        };
        match self.normalize_dispatch_result(&exec, result) {
            Ok(mut normalized) => {
                let deferred = exec.take_deferred_contexts();
                if !deferred.is_empty() {
                    let mut contexts = deferred;
                    if let Some(existing) = normalized.additional_contexts.take() {
                        contexts.extend(existing);
                    }
                    normalized.additional_contexts = Some(contexts);
                }
                if Self::caller_cancelled(&exec) && !normalized.is_error {
                    normalized = self.cancellation_result(&exec, Some(&normalized));
                }
                ScheduledToolDispatch::PostResult(normalized)
            }
            Err(error) => ScheduledToolDispatch::FinalResult(tool_error_result(&error)),
        }
    }

    fn mark_canonical(
        &self,
        exec: &ToolRunContext,
        mut result: ToolExecutionResult,
    ) -> ToolExecutionResult {
        result.canonical_token = Some(exec.token());
        result
    }

    fn create_success_result(
        &self,
        exec: &ToolRunContext,
        tool: &dyn FixtureToolDefinition,
        candidate: Value,
    ) -> Result<ToolExecutionResult, ToolFixtureError> {
        let violations = validate_json_schema_value(tool.output_schema(), &candidate, "value");
        if !violations.is_empty() {
            return Err(ToolFixtureError::invalid_output(tool.name(), &violations));
        }
        let content = match tool.render(exec.arguments(), &candidate) {
            Ok(content) => content,
            Err(error) => {
                return Err(ToolFixtureError::invalid_output(
                    tool.name(),
                    &[format!("output.render failed: {}", error.message)],
                ));
            }
        };
        let meta = match tool.presentation_meta(exec.arguments(), &candidate) {
            Ok(meta) => meta,
            Err(error) => {
                return Err(ToolFixtureError::invalid_output(
                    tool.name(),
                    &[format!("output.presentationMeta failed: {}", error.message)],
                ));
            }
        };
        let mut result = ToolExecutionResult::success(candidate, content);
        result.meta = meta;
        result.concludes_turn = exec.concludes_turn();
        Ok(self.mark_canonical(exec, result))
    }

    /// Normalize an around-dispatch wrapper result through the owning output contract.
    fn normalize_dispatch_result(
        &self,
        exec: &ToolRunContext,
        result: ToolExecutionResult,
    ) -> Result<ToolExecutionResult, ToolFixtureError> {
        if result.canonical_token == Some(exec.token()) {
            return Ok(result);
        }
        if result.is_error {
            let normalized = ToolExecutionResult {
                is_error: true,
                value: None,
                content: result.content,
                error: result.error,
                meta: result.meta,
                additional_contexts: result.additional_contexts,
                concludes_turn: false,
                canonical_token: None,
            };
            return Ok(self.mark_canonical(exec, normalized));
        }
        let Some(tool) = self.resolve_execution(exec) else {
            return Err(ToolFixtureError::unknown_tool(exec.name()));
        };
        let value = result.value.clone().ok_or_else(|| {
            ToolFixtureError::invalid_output(
                tool.name(),
                &["value is not lossless JSON".to_owned()],
            )
        })?;
        let mut normalized = self.create_success_result(exec, tool.as_ref(), value)?;
        normalized.additional_contexts = result.additional_contexts;
        Ok(self.mark_canonical(exec, normalized))
    }

    /// Run post-execute when required, apply final content, and publish the result.
    pub async fn complete(
        &self,
        exec: ToolRunContext,
        outcome: ScheduledToolDispatch,
    ) -> ToolExecutionResult {
        let result = match outcome {
            ScheduledToolDispatch::FinalResult(result) => return self.finish(&exec, result),
            ScheduledToolDispatch::PostResult(result) => result,
        };
        let projected = match self.apply_projected_content(&exec, result) {
            Ok(result) => result,
            Err(error) => return self.finish(&exec, tool_error_result(&error)),
        };
        let post_result = match self.post_execute(&exec, projected).await {
            Ok(result) => result,
            Err(error) => tool_error_result(&error),
        };
        let final_candidate = if Self::caller_cancelled(&exec) && !post_result.is_error {
            self.cancellation_result(&exec, Some(&post_result))
        } else {
            post_result
        };
        self.finish(&exec, final_candidate)
    }

    fn apply_projected_content(
        &self,
        exec: &ToolRunContext,
        mut result: ToolExecutionResult,
    ) -> Result<ToolExecutionResult, ToolFixtureError> {
        let Some(definition) = self.prepared_definition(exec) else {
            return Ok(result);
        };
        if let Some(content) = definition.project_content(exec, &result)? {
            result.content = content;
        }
        Ok(result)
    }

    async fn post_execute(
        &self,
        exec: &ToolRunContext,
        result: ToolExecutionResult,
    ) -> Result<ToolExecutionResult, ToolFixtureError> {
        let decision = self.tools.post_execute(exec, &result).await?;
        match decision {
            PostToolDecision::Block {
                feedback,
                info,
                additional_contexts,
            } => {
                let message = failure_message_from_content(&feedback);
                let mut blocked = ToolExecutionResult {
                    is_error: true,
                    value: None,
                    content: feedback,
                    error: Some(super::types::ToolFailure { message, info }),
                    meta: None,
                    additional_contexts: (!additional_contexts.is_empty())
                        .then_some(additional_contexts),
                    concludes_turn: false,
                    canonical_token: None,
                };
                blocked.concludes_turn = false;
                Ok(self.mark_canonical(exec, blocked))
            }
            PostToolDecision::Accept {
                content,
                value,
                additional_contexts,
            } => {
                if content.is_some() && value.is_some() {
                    return Err(ToolFixtureError::type_error(
                        "tools/post-execute accept decision cannot replace both value and content",
                    ));
                }
                let mut contexts = result.additional_contexts.clone().unwrap_or_default();
                contexts.extend(additional_contexts);
                if let Some(value) = value {
                    if result.is_error {
                        return Err(ToolFixtureError::type_error(
                            "tools/post-execute cannot replace the value of a failed result",
                        ));
                    }
                    let Some(tool) = self.resolve_execution(exec) else {
                        return Err(ToolFixtureError::unknown_tool(exec.name()));
                    };
                    let mut replaced = self.create_success_result(exec, tool.as_ref(), value)?;
                    if !contexts.is_empty() {
                        replaced.additional_contexts = Some(contexts);
                    }
                    return Ok(self.mark_canonical(exec, replaced));
                }
                let mut accepted = result;
                if let Some(content) = content {
                    accepted.content = content;
                }
                if !contexts.is_empty() {
                    accepted.additional_contexts = Some(contexts);
                }
                Ok(self.mark_canonical(exec, accepted))
            }
        }
    }

    /// Apply final content and notify observers. Rust values are immutable already,
    /// so materialization needs no deep-freeze/copy pass.
    fn finish(&self, exec: &ToolRunContext, result: ToolExecutionResult) -> ToolExecutionResult {
        let mut final_result = result;
        if let Some(definition) = self.prepared_definition(exec) {
            match definition.finalize_content(exec, &final_result) {
                Ok(Some(content)) => final_result.content = content,
                Ok(None) => {}
                Err(error) => final_result = tool_error_result(&error),
            }
        }
        self.tools.notify_result(exec, &final_result);
        final_result
    }

    /// Execute one prepared input through all three stages.
    pub async fn execute_input(&self, input: ToolExecutionInput) -> ToolExecutionResult {
        let prepared = self.prepare(input).await;
        let exec = prepared.exec.clone();
        let outcome = match prepared.kind {
            ScheduledToolPreparationKind::Dispatch => self.dispatch(exec.clone()).await,
            ScheduledToolPreparationKind::PostResult(result) => {
                ScheduledToolDispatch::PostResult(result)
            }
            ScheduledToolPreparationKind::FinalResult(result) => {
                ScheduledToolDispatch::FinalResult(result)
            }
        };
        self.complete(exec, outcome).await
    }
}

fn failure_message_from_content(content: &[ContentBlock]) -> String {
    let text = content
        .iter()
        .map(|block| {
            if block.block_type() == "text" {
                block.text().unwrap_or_default().to_owned()
            } else {
                format!("[{} content]", block.block_type())
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        "tool result blocked by post-execute policy".into()
    } else {
        text
    }
}

/// Exercise invocation stages directly, preserving parsed and nested test inputs.
///
/// This is the staged `prepare -> dispatch? -> complete` sequence from the
/// TypeScript oracle. Fallible pipeline construction is returned as `Err`;
/// failures after invocation starts are represented as tool results.
pub async fn execute_tool_fixture(
    ctx: &Context,
    input: ToolExecutionInput,
) -> Result<ToolExecutionResult, ToolFixtureError> {
    let pipeline = ToolExecutionPipeline::new(ctx)?;
    let prepared = pipeline.prepare(input).await;
    let exec = prepared.exec.clone();
    let outcome = match prepared.kind {
        ScheduledToolPreparationKind::Dispatch => pipeline.dispatch(exec.clone()).await,
        ScheduledToolPreparationKind::PostResult(result) => {
            ScheduledToolDispatch::PostResult(result)
        }
        ScheduledToolPreparationKind::FinalResult(result) => {
            ScheduledToolDispatch::FinalResult(result)
        }
    };
    Ok(pipeline.complete(exec, outcome).await)
}

/// Run one raw call through the selected executor without root Session logging.
pub async fn execute_model_tool_fixture(
    ctx: &Context,
    input: ModelToolFixtureInput,
) -> Result<ToolExecutionResult, ToolFixtureError> {
    let arguments = dsh_prelude::serde_json::to_string(&input.arguments).map_err(|_| {
        ToolFixtureError::type_error("Model tool fixture arguments must encode as JSON")
    })?;
    let batch = tools_service(ctx)?
        .execute_batch(ToolBatchInput {
            calls: vec![super::types::ToolCallBlock::new(
                input.call_id,
                input.name,
                arguments,
            )],
            signal: input.signal,
            max_parallel_tool_calls: None,
            agent: input.agent,
            tool_set: input.tool_set,
        })
        .await?;
    let outcome =
        batch.results.into_iter().next().ok_or_else(|| {
            ToolFixtureError::plain("Executor omitted the model tool fixture result")
        })?;
    Ok(outcome.result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u072b::definition::{ContentToolFixtureOptions, define_content_tool_fixture};
    use dsh_cordis::{Plugin, Runtime};
    use dsh_prelude::serde_json::json;
    use std::sync::Mutex;

    #[derive(Clone)]
    struct TestTools {
        tool: Arc<dyn FixtureToolDefinition>,
    }

    impl TestTools {
        fn new(tool: Arc<dyn FixtureToolDefinition>) -> Self {
            Self { tool }
        }
    }

    #[async_trait]
    impl ToolTestkitToolsService for TestTools {
        fn executable(
            &self,
            name: &str,
            _agent: Option<&OpaqueAgent>,
            _tool_set: Option<&OpaqueResolvedToolSet>,
        ) -> Option<Arc<dyn FixtureToolDefinition>> {
            (name == self.tool.name()).then(|| self.tool.clone())
        }

        async fn execute_batch(
            &self,
            input: ToolBatchInput,
        ) -> Result<ToolBatchResult, ToolFixtureError> {
            let mut results = Vec::new();
            let mut additional_contexts = Vec::new();
            let mut concluded = false;
            for call in input.calls {
                let arguments = if call.arguments.is_empty() {
                    json!({})
                } else {
                    dsh_prelude::serde_json::from_str(&call.arguments)
                        .unwrap_or(Value::String(call.arguments.clone()))
                };
                let execution_input = ToolExecutionInput {
                    call_id: call.id.clone(),
                    root_call_id: None,
                    name: call.name.clone(),
                    schema: None,
                    arguments,
                    agent: input.agent.clone(),
                    tool_set: input.tool_set.clone(),
                    parent: None,
                    signal: input.signal.clone(),
                };
                let pipeline = ToolExecutionPipeline::from_service(Arc::new(self.clone()), None);
                let result = pipeline.execute_input(execution_input).await;
                if !result.is_error && result.concludes_turn {
                    concluded = true;
                }
                if let Some(contexts) = &result.additional_contexts {
                    additional_contexts.extend(contexts.iter().cloned());
                }
                results.push(ToolCallResult {
                    call_id: call.id,
                    result,
                });
            }
            Ok(ToolBatchResult {
                results,
                additional_contexts,
                concluded,
            })
        }
    }

    struct ProvideTools {
        tools: Arc<TestTools>,
        ctx: Arc<Mutex<Option<Context>>>,
    }

    #[async_trait]
    impl Plugin for ProvideTools {
        fn name(&self) -> &'static str {
            "provide-test-tools"
        }

        async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
            *self.ctx.lock().unwrap() = Some(ctx.clone());
            ctx.provide(
                TOOLS_SERVICE_KEY,
                Arc::new(ToolsServiceHandle::new(self.tools.clone())),
            )?;
            Ok(())
        }
    }

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn mounted_context(tools: Arc<TestTools>) -> (Runtime, Context) {
        block_on(async {
            let slot = Arc::new(Mutex::new(None));
            let plugin = ProvideTools {
                tools,
                ctx: slot.clone(),
            };
            let mut runtime = Runtime::new();
            runtime.mount(&plugin).await.unwrap();
            let ctx = slot.lock().unwrap().clone().unwrap();
            (runtime, ctx)
        })
    }

    fn echo_fixture() -> Arc<dyn FixtureToolDefinition> {
        Arc::new(
            define_content_tool_fixture(ContentToolFixtureOptions::new(
                "echo",
                "echo content",
                json!({ "command": { "type": "string", "required": true } }),
                |args, exec| async move {
                    assert_eq!(args["command"], json!("hello"));
                    exec.defer_context(json!({ "kind": "fixture-context" }));
                    exec.conclude_turn();
                    Ok(vec![
                        ContentBlock::Text {
                            text: "hello".into(),
                        },
                        ContentBlock::Reasoning {
                            text: "fixture".into(),
                        },
                    ])
                },
            ))
            .unwrap(),
        )
    }

    fn input(call_id: &str, arguments: Value) -> ToolExecutionInput {
        ToolExecutionInput {
            call_id: call_id.into(),
            root_call_id: None,
            name: "echo".into(),
            schema: None,
            arguments,
            agent: None,
            tool_set: None,
            parent: None,
            signal: tokio_util::sync::CancellationToken::new(),
        }
    }

    #[test]
    fn direct_fixture_preserves_content_as_canonical_value_and_context() {
        let (runtime, ctx) = mounted_context(Arc::new(TestTools::new(echo_fixture())));
        let result = block_on(execute_tool_fixture(
            &ctx,
            input("call-1", json!({ "command": "hello" })),
        ))
        .unwrap();
        assert!(!result.is_error);
        assert_eq!(
            result.value,
            Some(json!([
                { "type": "text", "text": "hello" },
                { "type": "reasoning", "text": "fixture" }
            ]))
        );
        assert_eq!(
            result.content,
            vec![
                ContentBlock::Text {
                    text: "hello".into()
                },
                ContentBlock::Reasoning {
                    text: "fixture".into()
                },
            ]
        );
        assert!(result.concludes_turn);
        assert_eq!(
            result.additional_contexts,
            Some(vec![json!({ "kind": "fixture-context" })])
        );
        block_on(runtime.shutdown());
    }

    #[test]
    fn direct_fixture_validates_arguments_before_body() {
        let (runtime, ctx) = mounted_context(Arc::new(TestTools::new(echo_fixture())));
        let result = block_on(execute_tool_fixture(
            &ctx,
            input("bad-1", json!({ "command": 3 })),
        ))
        .unwrap();
        assert!(result.is_error);
        assert_eq!(result.value, None);
        assert_eq!(
            result.content,
            vec![ContentBlock::Text {
                text: "Error: invalid arguments: \"command\" must be a string".into(),
            }]
        );
        assert_eq!(
            result
                .error
                .as_ref()
                .and_then(|error| error.info.as_ref())
                .map(|info| info.code.as_str()),
            Some("INVALID_ARGS")
        );
        block_on(runtime.shutdown());
    }

    #[test]
    fn model_fixture_serializes_one_raw_call_and_returns_first_result() {
        let (runtime, ctx) = mounted_context(Arc::new(TestTools::new(echo_fixture())));
        let result = block_on(execute_model_tool_fixture(
            &ctx,
            ModelToolFixtureInput {
                call_id: "model-1".into(),
                name: "echo".into(),
                arguments: json!({ "command": "hello" }),
                signal: tokio_util::sync::CancellationToken::new(),
                agent: None,
                tool_set: None,
            },
        ))
        .unwrap();
        assert!(!result.is_error);
        assert_eq!(
            result.value,
            Some(json!([
                { "type": "text", "text": "hello" },
                { "type": "reasoning", "text": "fixture" }
            ]))
        );
        block_on(runtime.shutdown());
    }

    #[test]
    fn unknown_tool_is_a_post_policy_tool_result() {
        let (runtime, ctx) = mounted_context(Arc::new(TestTools::new(echo_fixture())));
        let mut missing = input("missing-1", json!({}));
        missing.name = "missing".into();
        let result = block_on(execute_tool_fixture(&ctx, missing)).unwrap();
        assert!(result.is_error);
        assert_eq!(
            result
                .error
                .as_ref()
                .and_then(|error| error.info.as_ref())
                .map(|info| info.code.as_str()),
            Some("UNKNOWN_TOOL")
        );
        assert_eq!(
            result.content,
            vec![ContentBlock::Text {
                text: "Error: unknown tool \"missing\"".into(),
            }]
        );
        block_on(runtime.shutdown());
    }
}
