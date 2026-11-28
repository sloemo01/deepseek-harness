//! Shared tool invocation policy, cancellation, and result settlement.
//!
//! This is the Rust implementation of the staged pipeline in
//! `packages/core/tools/src/pipeline.ts`: prepare, dispatch, and complete are
//! separate scheduler-visible operations, with waterfall policy, approval,
//! guards, fused cancellation, content projection/finalization, deferred
//! context propagation, and canonical result normalization.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use dsh_core_agent::Agent;
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::task::JoinHandle;

use super::super::u022a::json_schema::validate_json_schema_value;
use super::contracts::ToolDefinition;
use super::contracts::{
    APPROVAL_CANCELLED, APPROVAL_ERROR_NAME, APPROVAL_REJECTED, APPROVAL_UNAVAILABLE,
    ApprovalOutcome, BoxFuture, ContentBlock, HarnessError, PostToolDecision, PreToolDecision,
    ResolvedToolSet, TOOL_ABORTED, TOOL_ABORTED_BEFORE_DISPATCH, ToolErrorInfo, ToolExecutionInput,
    ToolExecutionMode, ToolExecutionResult, ToolGuardDenial, ToolRunContext, ToolSignal,
    create_execution_token, tool_not_found_error, tool_output_error,
};

/// The one-shot continuation from Cordis waterfall dispatch. Dropping it ends
/// the chain without invoking later listeners or the fallback.
pub struct Next<'a, Output>(Box<dyn FnOnce() -> BoxFuture<'a, Output> + Send + 'a>);

impl<'a, Output> Next<'a, Output> {
    pub fn new(f: impl FnOnce() -> BoxFuture<'a, Output> + Send + 'a) -> Self {
        Self(Box::new(f))
    }

    pub fn run(self) -> BoxFuture<'a, Output> {
        (self.0)()
    }
}

/// Typed waterfall listener used for the three tool-policy events.
pub trait WaterfallListener<Input, Output>: Send + Sync {
    fn call<'a>(&'a self, input: &'a Input, next: Next<'a, Output>) -> BoxFuture<'a, Output>;
}

fn dispatch_waterfall<'a, 'f, Input: Sync, Output: 'a>(
    listeners: &'a [Arc<dyn WaterfallListener<Input, Output>>],
    input: &'a Input,
    fallback: Next<'f, Output>,
) -> BoxFuture<'a, Output>
where
    'f: 'a,
{
    if let Some((outer, rest)) = listeners.split_first() {
        outer.call(
            input,
            Next::new(move || dispatch_waterfall(rest, input, fallback)),
        )
    } else {
        fallback.run()
    }
}

pub type PreExecuteOutput = Result<PreToolDecision, HarnessError>;
pub type PreExecuteListener = dyn WaterfallListener<ToolRunContext, PreExecuteOutput>;
pub type ExecuteOutput = Result<ToolExecutionResult, HarnessError>;
pub type ExecuteListener = dyn WaterfallListener<ToolRunContext, ExecuteOutput>;

/// Immutable pair passed through the post-execute waterfall.
#[derive(Clone)]
pub struct PostExecuteInput {
    pub exec: ToolRunContext,
    pub result: ToolExecutionResult,
}

pub type PostExecuteOutput = Result<PostToolDecision, HarnessError>;
pub type PostExecuteListener = dyn WaterfallListener<PostExecuteInput, PostExecuteOutput>;

/// Executor-owned lookup and restrictions applied before execution policy.
pub trait ToolExecutionSource: Send + Sync {
    fn get(
        &self,
        name: &str,
        agent: Option<&Agent>,
        tool_set: Option<&ResolvedToolSet>,
    ) -> Option<Arc<ToolDefinition>>;

    fn reject(&self, _name: &str, _nested: bool) -> Option<HarnessError> {
        None
    }
}

/// Monotonic deny-only guard evaluated after pre-execute and approval.
pub trait ToolGuard: Send + Sync {
    fn check(&self, exec: &ToolRunContext) -> Option<ToolGuardDenial>;
}

/// Approval request passed to the approval service seam.
#[derive(Clone)]
pub struct ApprovalRequest {
    pub agent: Arc<Agent>,
    pub tool_name: String,
    pub call_id: String,
    pub reason: Option<String>,
    pub display_reason: Option<Value>,
    pub signal: ToolSignal,
}

/// Narrow approval service seam.
pub trait ApprovalService: Send + Sync {
    fn request<'a>(
        &'a self,
        request: ApprovalRequest,
    ) -> BoxFuture<'a, Result<ApprovalOutcome, HarnessError>>;
}

/// Observer of one authoritative final result. Failures are logged and cannot
/// mutate the committed outcome.
pub trait ToolResultObserver: Send + Sync {
    /// Start an independent observer operation. The returned future is
    /// deliberately not awaited by result settlement, matching the oracle's
    /// no-mutation/no-error-channel `tools/result` dispatch.
    fn observe(
        &self,
        exec: &ToolRunContext,
        result: &ToolExecutionResult,
    ) -> BoxFuture<'static, Result<(), HarnessError>>;
}

/// Prepared invocation; immediate results carry their post-execute requirement.
pub enum ScheduledToolPreparation {
    Dispatch {
        exec: ToolRunContext,
    },
    PostResult {
        exec: ToolRunContext,
        result: ToolExecutionResult,
    },
    FinalResult {
        exec: ToolRunContext,
        result: ToolExecutionResult,
    },
}

/// A `post-result` receives post-execute; a `final-result` bypasses it.
pub enum ScheduledToolDispatch {
    PostResult { result: ToolExecutionResult },
    FinalResult { result: ToolExecutionResult },
}

struct ToolAskResolution {
    decision: PreToolDecision,
    approval_cancelled: bool,
}

/// Shared invocation stages for batch and program schedulers.
pub struct ToolExecutionPipeline {
    tools: ResolvedToolSet,
    source: Option<Arc<dyn ToolExecutionSource>>,
    pre_execute_listeners: Mutex<Vec<Arc<PreExecuteListener>>>,
    execute_listeners: Mutex<Vec<Arc<ExecuteListener>>>,
    post_execute_listeners: Mutex<Vec<Arc<PostExecuteListener>>>,
    guards: Mutex<Vec<Arc<dyn ToolGuard>>>,
    result_observers: Arc<Mutex<Vec<Arc<dyn ToolResultObserver>>>>,
    approval: Mutex<Option<Arc<dyn ApprovalService>>>,
}

impl ToolExecutionPipeline {
    pub fn new(tools: ResolvedToolSet) -> Self {
        Self {
            tools,
            source: None,
            pre_execute_listeners: Mutex::new(Vec::new()),
            execute_listeners: Mutex::new(Vec::new()),
            post_execute_listeners: Mutex::new(Vec::new()),
            guards: Mutex::new(Vec::new()),
            result_observers: Arc::new(Mutex::new(Vec::new())),
            approval: Mutex::new(None),
        }
    }

    pub fn with_source(tools: ResolvedToolSet, source: Arc<dyn ToolExecutionSource>) -> Self {
        let mut pipeline = Self::new(tools);
        pipeline.source = Some(source);
        pipeline
    }

    pub fn add_pre_execute_listener(&self, listener: Arc<PreExecuteListener>) {
        self.pre_execute_listeners
            .lock()
            .expect("pre-execute listeners poisoned")
            .push(listener);
    }

    pub fn add_execute_listener(&self, listener: Arc<ExecuteListener>) {
        self.execute_listeners
            .lock()
            .expect("execute listeners poisoned")
            .push(listener);
    }

    pub fn add_post_execute_listener(&self, listener: Arc<PostExecuteListener>) {
        self.post_execute_listeners
            .lock()
            .expect("post-execute listeners poisoned")
            .push(listener);
    }

    pub fn add_guard(&self, guard: Arc<dyn ToolGuard>) {
        self.guards
            .lock()
            .expect("tool guards poisoned")
            .push(guard);
    }

    pub fn add_result_observer(&self, observer: Arc<dyn ToolResultObserver>) {
        self.result_observers
            .lock()
            .expect("tool result observers poisoned")
            .push(observer);
    }

    pub(crate) fn use_result_observers(
        &mut self,
        observers: Arc<Mutex<Vec<Arc<dyn ToolResultObserver>>>>,
    ) {
        self.result_observers = observers;
    }

    pub fn set_approval(&self, approval: Option<Arc<dyn ApprovalService>>) {
        *self.approval.lock().expect("approval service poisoned") = approval;
    }

    fn get(
        &self,
        name: &str,
        agent: Option<&Agent>,
        tool_set: Option<&ResolvedToolSet>,
    ) -> Option<Arc<ToolDefinition>> {
        if let Some(source) = &self.source {
            return source.get(name, agent, tool_set);
        }
        if let Some(set) = tool_set {
            let scope = agent.map(Agent::scope_key);
            return set.get_for(name, scope.as_ref());
        }
        self.tools.get(name)
    }

    fn resolve_execution(
        &self,
        name: &str,
        agent: Option<&Agent>,
        nested: bool,
        tool_set: Option<&ResolvedToolSet>,
    ) -> Option<Arc<ToolDefinition>> {
        let tool = self.get(name, agent, tool_set)?;
        if self
            .source
            .as_ref()
            .and_then(|source| source.reject(name, nested))
            .is_some()
        {
            None
        } else {
            Some(tool)
        }
    }

    /// Classify a pending call fail-closed through the visible definition.
    pub fn execution_mode(&self, exec: &ToolExecutionInput) -> ToolExecutionMode {
        let Some(tool) = self.resolve_execution(
            &exec.name,
            exec.agent.as_deref(),
            exec.parent.is_some(),
            exec.tool_set.as_ref(),
        ) else {
            return ToolExecutionMode::Exclusive;
        };
        let Some(classifier) = &tool.is_concurrency_safe else {
            return ToolExecutionMode::Exclusive;
        };
        let safe = catch_unwind(AssertUnwindSafe(|| classifier(&exec.arguments))).unwrap_or(false);
        if safe {
            ToolExecutionMode::Parallel
        } else {
            ToolExecutionMode::Exclusive
        }
    }

    fn create_execution(&self, input: &ToolExecutionInput) -> CreateExecution {
        let token = create_execution_token();
        let exec = ToolRunContext::from_input(input, token);
        let visible = self.get(&input.name, input.agent.as_deref(), input.tool_set.as_ref());
        let rejection = if visible.is_some() {
            self.source
                .as_ref()
                .and_then(|source| source.reject(&input.name, input.parent.is_some()))
        } else {
            None
        };
        let rejected = rejection.is_some();
        let captured_finalizer = visible
            .as_ref()
            .and_then(|tool| tool.finalize_content.clone());
        let captured_projector = visible
            .as_ref()
            .and_then(|tool| tool.project_content.clone());
        let finalizer = if rejected && !input.signal.aborted() {
            None
        } else {
            captured_finalizer
        };
        *exec
            .content_finalizer
            .lock()
            .expect("execution content finalizer poisoned") = finalizer;
        *exec
            .content_projector
            .lock()
            .expect("execution content projector poisoned") =
            (!rejected).then_some(captured_projector).flatten();

        if let Some(rejection) = rejection {
            if input.signal.aborted() {
                return CreateExecution::FinalResult {
                    exec,
                    result: tool_aborted_before_dispatch_result(None),
                };
            }
            return CreateExecution::FinalResult {
                exec,
                result: tool_error_result(rejection, None),
            };
        }
        CreateExecution::Ready(exec)
    }

    /// Snapshot input, assign its token, and run ordered pre-execute policy,
    /// approval, guards, and caller-cancellation checks.
    pub async fn prepare(&self, input: ToolExecutionInput) -> ScheduledToolPreparation {
        let exec = match self.create_execution(&input) {
            CreateExecution::Ready(exec) => exec,
            CreateExecution::FinalResult { exec, result } => {
                return ScheduledToolPreparation::FinalResult { exec, result };
            }
        };
        if self.caller_cancelled(&exec) {
            return ScheduledToolPreparation::FinalResult {
                exec,
                result: tool_aborted_before_dispatch_result(None),
            };
        }

        let gate = match self.run_pre_execute(&exec).await {
            Ok(decision) => decision,
            Err(error) => {
                return ScheduledToolPreparation::FinalResult {
                    exec,
                    result: tool_error_result(error, None),
                };
            }
        };
        let ask_resolution = match &gate {
            PreToolDecision::Ask { .. } => match self.service_ask(&exec, &gate).await {
                Ok(resolution) => resolution,
                Err(error) => {
                    return ScheduledToolPreparation::FinalResult {
                        exec,
                        result: tool_error_result(error, None),
                    };
                }
            },
            _ => ToolAskResolution {
                decision: gate,
                approval_cancelled: false,
            },
        };
        let decision = ask_resolution.decision;
        if self.caller_cancelled(&exec) && ask_resolution.approval_cancelled {
            return ScheduledToolPreparation::PostResult {
                exec,
                result: tool_aborted_before_dispatch_result(None),
            };
        }
        if matches!(&decision, PreToolDecision::Cancel) {
            return ScheduledToolPreparation::PostResult {
                exec,
                result: tool_aborted_before_dispatch_result(None),
            };
        }

        let denial = match decision {
            PreToolDecision::Allow => self
                .check_guards(&exec)
                .map(|guard| (guard.reason, guard.info)),
            PreToolDecision::Deny { reason, info } => Some((reason, info)),
            PreToolDecision::Cancel => unreachable!("cancel returned above"),
            PreToolDecision::Ask { .. } => unreachable!("ask is resolved before guards"),
        };
        if let Some((reason, info)) = denial {
            let result = self.materialize_final_result(tool_error_result(
                HarnessError {
                    message: reason,
                    code: info.as_ref().map(|info| info.code.clone()),
                    name: info.as_ref().map(|info| info.name.clone()),
                    reason: info.as_ref().and_then(|info| info.reason.clone()),
                },
                info,
            ));
            return ScheduledToolPreparation::PostResult { exec, result };
        }
        if self.caller_cancelled(&exec) {
            return ScheduledToolPreparation::PostResult {
                exec,
                result: tool_aborted_before_dispatch_result(None),
            };
        }
        ScheduledToolPreparation::Dispatch { exec }
    }

    fn caller_cancelled(&self, exec: &ToolRunContext) -> bool {
        exec.caller_signal.aborted()
    }

    fn cancellation_result(
        &self,
        exec: &ToolRunContext,
        prior: Option<&ToolExecutionResult>,
    ) -> ToolExecutionResult {
        if exec.body_invoked.load(Ordering::SeqCst) {
            tool_aborted_result(prior)
        } else {
            tool_aborted_before_dispatch_result(prior)
        }
    }

    async fn run_pre_execute(&self, exec: &ToolRunContext) -> PreExecuteOutput {
        let listeners = self
            .pre_execute_listeners
            .lock()
            .expect("pre-execute listeners poisoned")
            .clone();
        let fallback = move || -> BoxFuture<'_, PreExecuteOutput> {
            Box::pin(async move { Ok(PreToolDecision::Allow) })
        };
        dispatch_waterfall(&listeners, exec, Next::new(fallback)).await
    }

    async fn run_execute_wrappers(&self, exec: &ToolRunContext) -> ExecuteOutput {
        let listeners = self
            .execute_listeners
            .lock()
            .expect("execute listeners poisoned")
            .clone();
        let fallback = move || -> BoxFuture<'_, ExecuteOutput> {
            Box::pin(async move { self.dispatch_tool_body(exec).await })
        };
        dispatch_waterfall(&listeners, exec, Next::new(fallback)).await
    }

    async fn run_post_execute(&self, input: &PostExecuteInput) -> PostExecuteOutput {
        let listeners = self
            .post_execute_listeners
            .lock()
            .expect("post-execute listeners poisoned")
            .clone();
        let fallback = move || -> BoxFuture<'_, PostExecuteOutput> {
            Box::pin(async move { Ok(PostToolDecision::default()) })
        };
        dispatch_waterfall(&listeners, input, Next::new(fallback)).await
    }

    /// Dispatch the registered body with caller cancellation fused into any
    /// around-wrapper replacement. A started body is awaited to quiescence.
    async fn dispatch_tool_body(&self, exec: &ToolRunContext) -> ExecuteOutput {
        let wrapper_signal = exec.signal();
        let mut fused = fuse_tool_signals(&exec.caller_signal, &wrapper_signal);
        let signal = fused.signal.clone();
        if signal.aborted() {
            fused.dispose();
            return Ok(tool_aborted_before_dispatch_result(None));
        }
        exec.replace_signal(signal.clone());
        let outcome = self.invoke_tool_body(exec, &signal).await;
        fused.dispose();
        exec.replace_signal(wrapper_signal);
        outcome
    }

    async fn invoke_tool_body(&self, exec: &ToolRunContext, signal: &ToolSignal) -> ExecuteOutput {
        let result = match self.resolve_execution(
            &exec.name,
            exec.agent.as_deref(),
            exec.parent.is_some(),
            exec.tool_set.as_ref(),
        ) {
            Some(tool) => {
                exec.body_invoked.store(true, Ordering::SeqCst);
                match (tool.execute)(exec.arguments.clone(), exec.clone()).await {
                    Ok(value) => self.create_success_result(exec, &tool, value),
                    Err(error) => Err(error),
                }
            }
            None => Err(tool_not_found_error(&exec.name, None)),
        };

        Ok(match result {
            Ok(result) => {
                if signal.aborted() {
                    tool_aborted_result(Some(&result))
                } else {
                    result
                }
            }
            Err(error) => {
                if signal.aborted() && is_unclassified_cancellation(&error, signal) {
                    tool_error_result(
                        error,
                        Some(ToolErrorInfo {
                            name: "AbortError".into(),
                            code: TOOL_ABORTED.into(),
                            reason: None,
                        }),
                    )
                } else {
                    tool_error_result(error, None)
                }
            }
        })
    }

    /// Run around-dispatch and the tool body, then classify whether the result
    /// still needs post-execute.
    pub async fn dispatch(&self, exec: ToolRunContext) -> ScheduledToolDispatch {
        let result = match self.run_execute_wrappers(&exec).await {
            Ok(result) => result,
            Err(error) => {
                return ScheduledToolDispatch::FinalResult {
                    result: self.wrapper_failure_result(&exec, error),
                };
            }
        };
        let normalized = match self.normalize_dispatch_result(&exec, result) {
            Ok(result) => result,
            Err(error) => {
                return ScheduledToolDispatch::FinalResult {
                    result: self.wrapper_failure_result(&exec, error),
                };
            }
        };
        let deferred = exec.deferred_contexts();
        let with_deferred = if deferred.is_empty() {
            normalized
        } else {
            let mut result = normalized;
            let mut contexts = deferred;
            contexts.extend(result.additional_contexts);
            result.additional_contexts = contexts;
            self.mark_canonical(&exec, result)
        };
        ScheduledToolDispatch::PostResult {
            result: if self.caller_cancelled(&exec) && !with_deferred.is_error {
                self.cancellation_result(&exec, Some(&with_deferred))
            } else {
                with_deferred
            },
        }
    }

    fn wrapper_failure_result(
        &self,
        exec: &ToolRunContext,
        error: HarnessError,
    ) -> ToolExecutionResult {
        if !exec.caller_signal.aborted()
            || !is_unclassified_cancellation(&error, &exec.caller_signal)
        {
            return tool_error_result(error, None);
        }
        tool_error_result(
            error,
            Some(ToolErrorInfo {
                name: "AbortError".into(),
                code: if exec.body_invoked.load(Ordering::SeqCst) {
                    TOOL_ABORTED
                } else {
                    TOOL_ABORTED_BEFORE_DISPATCH
                }
                .into(),
                reason: None,
            }),
        )
    }

    /// Run post-execute when required, apply finalization, and publish the
    /// frozen durable projection of the authoritative result.
    pub async fn complete(
        &self,
        exec: ToolRunContext,
        outcome: ScheduledToolDispatch,
    ) -> ToolExecutionResult {
        let result = match outcome {
            ScheduledToolDispatch::FinalResult { result } => {
                return self.finish(&exec, result).await;
            }
            ScheduledToolDispatch::PostResult { result } => result,
        };

        let projected = match self.project_result_content(&exec, result) {
            Ok(result) => result,
            Err(error) => return self.finish(&exec, tool_error_result(error, None)).await,
        };
        let post_result = match self.post_execute(&exec, projected).await {
            Ok(result) => result,
            Err(error) => return self.finish(&exec, tool_error_result(error, None)).await,
        };
        self.finish(
            &exec,
            if self.caller_cancelled(&exec) && !post_result.is_error {
                self.cancellation_result(&exec, Some(&post_result))
            } else {
                post_result
            },
        )
        .await
    }

    fn project_result_content(
        &self,
        exec: &ToolRunContext,
        result: ToolExecutionResult,
    ) -> Result<ToolExecutionResult, HarnessError> {
        let projector = exec
            .content_projector
            .lock()
            .expect("execution content projector poisoned")
            .take();
        let Some(projector) = projector else {
            return Ok(result);
        };
        match projector(exec, &result)? {
            Some(content) => {
                let mut projected = result;
                projected.content = content;
                Ok(self.mark_canonical(exec, self.materialize_final_result(projected)))
            }
            None => Ok(result),
        }
    }

    async fn post_execute(
        &self,
        exec: &ToolRunContext,
        result: ToolExecutionResult,
    ) -> Result<ToolExecutionResult, HarnessError> {
        let input = PostExecuteInput {
            exec: exec.clone(),
            result: result.clone(),
        };
        let decision = self.run_post_execute(&input).await?;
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
                    error: Some(super::contracts::ToolFailure { message, info }),
                    content: feedback,
                    meta: None,
                    additional_contexts,
                    concludes_turn: None,
                    canonical_token: None,
                };
                blocked = self.materialize_final_result(blocked);
                Ok(self.mark_canonical(exec, blocked))
            }
            PostToolDecision::Accept {
                content,
                value,
                additional_contexts,
            } => {
                if content.is_some() && value.is_some() {
                    return Err(HarnessError::type_error(
                        "tools/post-execute accept decision cannot replace both value and content",
                    ));
                }
                let mut contexts = result.additional_contexts.clone();
                contexts.extend(additional_contexts);
                if let Some(value) = value {
                    if result.is_error {
                        return Err(HarnessError::type_error(
                            "tools/post-execute cannot replace the value of a failed result",
                        ));
                    }
                    let Some(tool) = self.resolve_execution(
                        &exec.name,
                        exec.agent.as_deref(),
                        exec.parent.is_some(),
                        exec.tool_set.as_ref(),
                    ) else {
                        return Err(tool_not_found_error(&exec.name, None));
                    };
                    let mut replaced = self.create_success_result(exec, &tool, value)?;
                    if !contexts.is_empty() {
                        replaced.additional_contexts = contexts;
                    }
                    return Ok(self.mark_canonical(exec, replaced));
                }
                let mut accepted = result;
                if let Some(content) = content {
                    accepted.content = content;
                }
                if !contexts.is_empty() {
                    accepted.additional_contexts = contexts;
                }
                Ok(self.mark_canonical(exec, accepted))
            }
        }
    }

    async fn finish(
        &self,
        exec: &ToolRunContext,
        result: ToolExecutionResult,
    ) -> ToolExecutionResult {
        let materialized = self.materialize_final_result(result);
        let final_result = match self.apply_final_content(exec, materialized) {
            Ok(result) => self.materialize_final_result(result),
            Err(error) => self.materialize_final_result(tool_error_result(error, None)),
        };
        self.notify_result(exec, &final_result);
        final_result
    }

    fn apply_final_content(
        &self,
        exec: &ToolRunContext,
        result: ToolExecutionResult,
    ) -> Result<ToolExecutionResult, HarnessError> {
        let finalizer = exec
            .content_finalizer
            .lock()
            .expect("execution content finalizer poisoned")
            .clone();
        let Some(finalizer) = finalizer else {
            return Ok(result);
        };
        match finalizer(exec, &result)? {
            Some(content) => {
                let mut finalized = result;
                finalized.content = content;
                Ok(finalized)
            }
            None => Ok(result),
        }
    }

    fn notify_result(&self, exec: &ToolRunContext, result: &ToolExecutionResult) {
        let observers = self
            .result_observers
            .lock()
            .expect("tool result observers poisoned")
            .clone();
        for observer in observers {
            let tool_name = exec.name.clone();
            let call_id = exec.call_id.clone();
            let returned = catch_unwind(AssertUnwindSafe(|| observer.observe(exec, result)));
            match returned {
                Ok(observation) => {
                    dsh_prelude::tokio::spawn(async move {
                        if let Err(error) = observation.await {
                            dsh_prelude::tracing::warn!(
                                "tool \"{}\" ({}): tools/result observer failed: {}",
                                tool_name,
                                call_id,
                                error.message
                            );
                        }
                    });
                }
                Err(_) => {
                    dsh_prelude::tracing::warn!(
                        "tool \"{}\" ({}): tools/result observer panicked",
                        tool_name,
                        call_id
                    );
                }
            }
        }
    }

    async fn service_ask(
        &self,
        exec: &ToolRunContext,
        ask: &PreToolDecision,
    ) -> Result<ToolAskResolution, HarnessError> {
        let PreToolDecision::Ask {
            reason,
            display_reason,
        } = ask
        else {
            unreachable!("service_ask requires an ask decision")
        };
        let approval = self
            .approval
            .lock()
            .expect("approval service poisoned")
            .clone();
        let Some(approval) = approval else {
            return Ok(ToolAskResolution {
                decision: approval_denial(
                    reason.clone().unwrap_or_else(|| {
                        format!(
                            "tool \"{}\" requires approval (not yet supported)",
                            exec.name
                        )
                    }),
                    APPROVAL_UNAVAILABLE,
                ),
                approval_cancelled: false,
            });
        };
        let Some(agent) = exec.agent.clone() else {
            return Ok(ToolAskResolution {
                decision: approval_denial(
                    format!(
                        "tool \"{}\" requires approval, but the call has no agent to route it through",
                        exec.name
                    ),
                    APPROVAL_UNAVAILABLE,
                ),
                approval_cancelled: false,
            });
        };
        let outcome = approval
            .request(ApprovalRequest {
                agent,
                tool_name: exec.name.clone(),
                call_id: exec.call_id.clone(),
                reason: reason.clone(),
                display_reason: display_reason.clone(),
                signal: exec.signal(),
            })
            .await?;
        Ok(match outcome {
            ApprovalOutcome::AllowedOnce => ToolAskResolution {
                decision: PreToolDecision::Allow,
                approval_cancelled: false,
            },
            ApprovalOutcome::Rejected => ToolAskResolution {
                decision: approval_denial(
                    format!("the user rejected tool \"{}\"", exec.name),
                    APPROVAL_REJECTED,
                ),
                approval_cancelled: false,
            },
            ApprovalOutcome::Cancelled => ToolAskResolution {
                decision: approval_denial(
                    format!("approval for tool \"{}\" was cancelled", exec.name),
                    APPROVAL_CANCELLED,
                ),
                approval_cancelled: true,
            },
            ApprovalOutcome::Unavailable => ToolAskResolution {
                decision: approval_denial(
                    format!(
                        "tool \"{}\" requires approval, but no approval channel is available",
                        exec.name
                    ),
                    APPROVAL_UNAVAILABLE,
                ),
                approval_cancelled: false,
            },
        })
    }

    fn check_guards(&self, exec: &ToolRunContext) -> Option<ToolGuardDenial> {
        self.guards
            .lock()
            .expect("tool guards poisoned")
            .iter()
            .find_map(|guard| guard.check(exec))
    }

    fn mark_canonical(
        &self,
        exec: &ToolRunContext,
        mut result: ToolExecutionResult,
    ) -> ToolExecutionResult {
        result.canonical_token = Some(exec.token);
        result
    }

    fn create_success_result(
        &self,
        exec: &ToolRunContext,
        tool: &ToolDefinition,
        value: Value,
    ) -> Result<ToolExecutionResult, HarnessError> {
        let violations = validate_json_schema_value(&tool.output.schema, &value, "value");
        if !violations.is_empty() {
            return Err(tool_output_error(&tool.name, &violations));
        }
        let content = (tool.output.render)(&exec.arguments, &value)
            .map_err(|error| projection_error(&tool.name, "render", error))?;
        let meta = match &tool.output.presentation_meta {
            Some(projector) => Some(
                projector(&exec.arguments, &value)
                    .map_err(|error| projection_error(&tool.name, "presentationMeta", error))?,
            ),
            None => None,
        };
        let mut result = ToolExecutionResult::success(value, content);
        result.meta = meta;
        if exec.concludes_turn() {
            result.concludes_turn = Some(true);
        }
        Ok(self.mark_canonical(exec, self.materialize_final_result(result)))
    }

    fn normalize_dispatch_result(
        &self,
        exec: &ToolRunContext,
        result: ToolExecutionResult,
    ) -> Result<ToolExecutionResult, HarnessError> {
        if result.canonical_token == Some(exec.token) {
            return Ok(result);
        }
        if result.is_error {
            let mut normalized = ToolExecutionResult {
                is_error: true,
                value: None,
                error: result.error,
                content: result.content,
                meta: result.meta,
                additional_contexts: result.additional_contexts,
                concludes_turn: None,
                canonical_token: None,
            };
            normalized = self.materialize_final_result(normalized);
            return Ok(self.mark_canonical(exec, normalized));
        }
        let Some(tool) = self.resolve_execution(
            &exec.name,
            exec.agent.as_deref(),
            exec.parent.is_some(),
            exec.tool_set.as_ref(),
        ) else {
            return Err(tool_not_found_error(&exec.name, None));
        };
        let Some(value) = result.value.clone() else {
            return Err(HarnessError::type_error(
                "successful tool execution result must carry a canonical value",
            ));
        };
        let mut normalized = self.create_success_result(exec, &tool, value)?;
        if !result.additional_contexts.is_empty() {
            normalized.additional_contexts = result.additional_contexts;
        }
        Ok(self.mark_canonical(exec, normalized))
    }

    fn materialize_final_result(&self, mut result: ToolExecutionResult) -> ToolExecutionResult {
        if !result.is_error {
            result.error = None;
        } else {
            result.value = None;
            result.concludes_turn = None;
        }
        result
    }
}

enum CreateExecution {
    Ready(ToolRunContext),
    FinalResult {
        exec: ToolRunContext,
        result: ToolExecutionResult,
    },
}

fn projection_error(tool_name: &str, projector: &str, error: HarnessError) -> HarnessError {
    tool_output_error(
        tool_name,
        &[format!(
            "output.{projector} failed: {}",
            tool_error_message(&error)
        )],
    )
}

/// Best-effort human-readable message from a structured thrown value.
pub fn tool_error_message(error: &HarnessError) -> String {
    error.message.clone()
}

fn failure_message_from_content(content: &[ContentBlock]) -> String {
    let text = content
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text, .. } => text.clone(),
            ContentBlock::Reasoning { .. } => "[reasoning content]".to_owned(),
            ContentBlock::Image { .. } => "[image content]".to_owned(),
            ContentBlock::File { .. } => "[file content]".to_owned(),
            ContentBlock::ToolCall { .. } => "[tool-call content]".to_owned(),
            ContentBlock::ToolAddition { .. } => "[tool-addition content]".to_owned(),
            ContentBlock::ToolRemoval { .. } => "[tool-removal content]".to_owned(),
            ContentBlock::Other(value) => format!(
                "[{} content]",
                value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
            ),
        })
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        "tool result blocked by post-execute policy".into()
    } else {
        text
    }
}

fn approval_denial(reason: String, code: &str) -> PreToolDecision {
    PreToolDecision::Deny {
        reason,
        info: Some(ToolErrorInfo {
            name: APPROVAL_ERROR_NAME.into(),
            code: code.into(),
            reason: None,
        }),
    }
}

fn is_unclassified_cancellation(error: &HarnessError, signal: &ToolSignal) -> bool {
    if error.info().is_some() {
        return false;
    }
    if signal.reason().as_ref() == Some(error) {
        return true;
    }
    error.name.as_deref() == Some("AbortError")
}

pub fn tool_error_result(error: HarnessError, info: Option<ToolErrorInfo>) -> ToolExecutionResult {
    let info = info.or_else(|| error.info());
    ToolExecutionResult::failure(error.message.clone(), info)
}

/// Canonical result when cancellation supersedes success after body invocation.
pub fn tool_aborted_result(prior: Option<&ToolExecutionResult>) -> ToolExecutionResult {
    let mut result = ToolExecutionResult::failure(
        "tool call aborted",
        Some(ToolErrorInfo {
            name: "AbortError".into(),
            code: TOOL_ABORTED.into(),
            reason: None,
        }),
    );
    if let Some(prior) = prior {
        result.additional_contexts = prior.additional_contexts.clone();
    }
    result
}

/// Canonical result when cancellation prevents tool body invocation.
pub fn tool_aborted_before_dispatch_result(
    prior: Option<&ToolExecutionResult>,
) -> ToolExecutionResult {
    let mut result = ToolExecutionResult::failure(
        "tool call aborted before dispatch",
        Some(ToolErrorInfo {
            name: "AbortError".into(),
            code: TOOL_ABORTED_BEFORE_DISPATCH.into(),
            reason: None,
        }),
    );
    if let Some(prior) = prior {
        result.additional_contexts = prior.additional_contexts.clone();
    }
    result
}

struct FusedToolSignal {
    signal: ToolSignal,
    task: Option<JoinHandle<()>>,
}

impl FusedToolSignal {
    fn dispose(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Drop for FusedToolSignal {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Fuse caller and wrapper cancellation for one dispatch scope. The relay task
/// is aborted when the body settles, matching listener cleanup in the oracle.
fn fuse_tool_signals(caller: &ToolSignal, wrapper: &ToolSignal) -> FusedToolSignal {
    if caller.same_as(wrapper) {
        return FusedToolSignal {
            signal: caller.clone(),
            task: None,
        };
    }
    let signal = ToolSignal::new();
    if wrapper.aborted() {
        if let Some(reason) = wrapper.reason() {
            signal.abort(reason);
        }
        return FusedToolSignal { signal, task: None };
    }
    if caller.aborted() {
        if let Some(reason) = caller.reason() {
            signal.abort(reason);
        }
        return FusedToolSignal { signal, task: None };
    }
    let caller_task = caller.clone();
    let wrapper_task = wrapper.clone();
    let fused_caller = signal.clone();
    let fused_wrapper = signal.clone();
    let task = dsh_prelude::tokio::spawn(async move {
        dsh_prelude::tokio::select! {
            _ = caller_task.wait() => {
                if let Some(reason) = caller_task.reason() {
                    fused_caller.abort(reason);
                }
            }
            _ = wrapper_task.wait() => {
                if let Some(reason) = wrapper_task.reason() {
                    fused_wrapper.abort(reason);
                }
            }
        }
    });
    FusedToolSignal {
        signal,
        task: Some(task),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u022b::contracts::{ToolOutputDefinition, UserMessage};
    use dsh_prelude::serde_json::json;

    struct DenyGuard;
    impl ToolGuard for DenyGuard {
        fn check(&self, _exec: &ToolRunContext) -> Option<ToolGuardDenial> {
            Some(ToolGuardDenial {
                reason: "denied by guard".into(),
                info: None,
            })
        }
    }

    fn echo_tool() -> Arc<ToolDefinition> {
        Arc::new(ToolDefinition {
            name: "echo".into(),
            description: "Echo".into(),
            parameters: json!({"type":"object"})
                .as_object()
                .expect("parameters object")
                .clone(),
            defer_loading: None,
            timeout_ms: None,
            output: ToolOutputDefinition {
                schema: json!({"type":"string"}),
                render: Arc::new(|_args, value| {
                    Ok(vec![ContentBlock::text_block(
                        value.as_str().unwrap_or_default().to_owned(),
                    )])
                }),
                presentation_meta: None,
            },
            execute: Arc::new(
                |args, _exec| -> BoxFuture<'static, Result<Value, HarnessError>> {
                    Box::pin(
                        async move { Ok(args.get("text").cloned().unwrap_or_else(|| json!(""))) },
                    )
                },
            ),
            project_content: None,
            finalize_content: None,
            is_concurrency_safe: None,
            present_call: None,
            present_result: None,
        })
    }

    #[dsh_prelude::tokio::test]
    async fn executes_success_through_the_three_stages() {
        let pipeline = ToolExecutionPipeline::new(ResolvedToolSet::new([echo_tool()]));
        let input =
            ToolExecutionInput::root("call-1", "echo", json!({"text":"hello"}), ToolSignal::new());
        let preparation = pipeline.prepare(input).await;
        let ScheduledToolPreparation::Dispatch { exec } = preparation else {
            panic!("expected dispatch")
        };
        let dispatched = pipeline.dispatch(exec.clone()).await;
        let result = pipeline.complete(exec, dispatched).await;
        assert!(!result.is_error);
        assert_eq!(result.value, Some(json!("hello")));
        assert_eq!(
            dsh_prelude::serde_json::to_value(&result.content[0]).unwrap(),
            json!({"type":"text","text":"hello"})
        );
    }

    #[dsh_prelude::tokio::test]
    async fn guard_denial_is_post_execute_result() {
        let pipeline = ToolExecutionPipeline::new(ResolvedToolSet::new([echo_tool()]));
        pipeline.add_guard(Arc::new(DenyGuard));
        let input =
            ToolExecutionInput::root("call-1", "echo", json!({"text":"hello"}), ToolSignal::new());
        let preparation = pipeline.prepare(input).await;
        let ScheduledToolPreparation::PostResult { exec, result } = preparation else {
            panic!("expected post result")
        };
        let result = pipeline
            .complete(exec, ScheduledToolDispatch::PostResult { result })
            .await;
        assert!(result.is_error);
        assert_eq!(result.error.unwrap().message, "denied by guard");
        assert_eq!(
            dsh_prelude::serde_json::to_value(&result.content[0]).unwrap(),
            json!({"type":"text","text":"Error: denied by guard"})
        );
    }

    struct PendingObserver;

    impl ToolResultObserver for PendingObserver {
        fn observe(
            &self,
            _exec: &ToolRunContext,
            _result: &ToolExecutionResult,
        ) -> BoxFuture<'static, Result<(), HarnessError>> {
            Box::pin(async move { std::future::pending::<Result<(), HarnessError>>().await })
        }
    }

    #[dsh_prelude::tokio::test]
    async fn result_observers_do_not_block_authoritative_completion() {
        let pipeline = ToolExecutionPipeline::new(ResolvedToolSet::new([echo_tool()]));
        pipeline.add_result_observer(Arc::new(PendingObserver));
        let input =
            ToolExecutionInput::root("call-1", "echo", json!({"text":"hello"}), ToolSignal::new());
        let preparation = pipeline.prepare(input).await;
        let ScheduledToolPreparation::Dispatch { exec } = preparation else {
            panic!("expected dispatch")
        };
        let dispatched = pipeline.dispatch(exec.clone()).await;
        let completed = dsh_prelude::tokio::time::timeout(
            std::time::Duration::from_millis(50),
            pipeline.complete(exec, dispatched),
        )
        .await
        .expect("completion must not await a pending observer");
        assert!(!completed.is_error);
    }

    #[dsh_prelude::tokio::test]
    async fn pre_cancellation_uses_before_dispatch_identity() {
        let pipeline = ToolExecutionPipeline::new(ResolvedToolSet::new([echo_tool()]));
        let signal = ToolSignal::new_aborted(HarnessError::abort("aborted", TOOL_ABORTED));
        let input = ToolExecutionInput::root("call-1", "echo", json!({}), signal);
        let preparation = pipeline.prepare(input).await;
        let ScheduledToolPreparation::FinalResult { exec, result } = preparation else {
            panic!("expected final result")
        };
        let result = pipeline
            .complete(exec, ScheduledToolDispatch::FinalResult { result })
            .await;
        assert!(result.is_error);
        assert_eq!(
            result.error.unwrap().info.unwrap().code,
            TOOL_ABORTED_BEFORE_DISPATCH
        );
        assert_eq!(
            dsh_prelude::serde_json::to_value(&result.content[0]).unwrap(),
            json!({"type":"text","text":"Error: tool call aborted before dispatch"})
        );
    }

    #[test]
    fn content_blocks_use_the_canonical_lossless_llm_data_plane() {
        let wire = json!({
            "type": "text",
            "text": "hello",
            "providerTrace": { "id": "trace-1" }
        });
        let block: ContentBlock =
            dsh_prelude::serde_json::from_value(wire.clone()).expect("decode content block");

        assert!(matches!(block, ContentBlock::Text { .. }));
        assert_eq!(
            dsh_prelude::serde_json::to_value(block).expect("encode content block"),
            wire
        );
    }

    #[test]
    fn deferred_contexts_use_the_canonical_session_user_message() {
        let message = UserMessage::new(
            "message-1".into(),
            vec![ContentBlock::text_block("deferred context")],
            dsh_llm_llm::units::u085b::MessageSource::user(),
        );

        let wire = dsh_prelude::serde_json::to_value(&message).expect("encode user message");
        assert_eq!(wire.get("role"), Some(&json!("user")));
        assert_eq!(wire.pointer("/content/0/type"), Some(&json!("text")));
    }
}
