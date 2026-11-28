//! Core tool registry, schema projection, execution pipeline, guards,
//! approval integration, and batch scheduler.
//!
//! Ported from `packages/core/tools/src/{contracts,error-codes,events,executor,json-schema,pipeline,batch,presentation,schema,index}.ts`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::futures::StreamExt;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value, json};

pub mod json_schema;
pub mod presentation;
pub mod schema;

pub use json_schema::{
    JsonSchemaError, UNSUPPORTED_SCHEMA, assert_object_json_schema, assert_supported_json_schema,
    validate_json_schema_value,
};
pub use presentation::{
    DiffCallView, DiffResultView, FileDiff, FileLocation, GenericCallView, GenericResultView,
    ReadFileLine, ReadResultView, SearchFileMatches, SearchLineMatch, SearchMatchesResultView,
    SearchPathsResultView, SearchResultView, TerminalCallView, TerminalResultView, ToolCallKind,
    ToolCallView, ToolResultView, WebFetchResultView, WebResultView, WebSearchResultView,
    WebSource,
};
pub use schema::{
    ToolArgsError, parameter_schema_spec_to_json_schema, project_tool_schema, validate_args,
    validate_args_or_error, value_schema_spec_to_json_schema,
};

/// Canonical tool error codes (`packages/core/tools/src/error-codes.ts`).
pub mod error_codes {
    pub const UNKNOWN_TOOL: &str = "UNKNOWN_TOOL";
    pub const INVALID_ARGUMENTS: &str = "INVALID_ARGUMENTS";
    pub const TOOL_DENIED: &str = "TOOL_DENIED";
    pub const TOOL_CANCELLED: &str = "TOOL_CANCELLED";
    pub const ABORTED_BEFORE_DISPATCH: &str = "ABORTED_BEFORE_DISPATCH";
    pub const TOOL_EXECUTION_FAILED: &str = "TOOL_EXECUTION_FAILED";
    pub const TOOL_ACTIVATION_FAILED: &str = "TOOL_ACTIVATION_FAILED";
    pub const TOOL_BLOCKED_POST_EXECUTE: &str = "TOOL_BLOCKED_POST_EXECUTE";
    pub const TOOL_NOT_STARTED: &str = "TOOL_NOT_STARTED";
    pub const TOOL_OUTCOME_UNKNOWN: &str = "TOOL_OUTCOME_UNKNOWN";
}

/// Scheduling mode for a tool call within a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum ToolExecutionMode {
    #[default]
    Parallel,
    Exclusive,
}

/// Model-facing JSON schema declaration of a tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defer_loading: Option<bool>,
}

/// Closed union returned by `tools/pre-execute` waterfall listeners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum PreToolDecision {
    Allow,
    Deny {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        info: Option<Value>,
    },
    Cancel,
    Ask {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_reason: Option<String>,
    },
}

/// Closed union returned by `tools/post-execute` waterfall listeners.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum PostToolDecision {
    Accept {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    Block {
        feedback: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        info: Option<Value>,
    },
}

/// Approval resolution outcome from `ctx.approval`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum ApprovalOutcome {
    AllowedOnce,
    Rejected,
    Cancelled,
}

/// Structured tool error metadata attached to a failed `ToolExecutionOutcome`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolFailure {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Final settled outcome of executing one tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolExecutionOutcome {
    pub call_id: String,
    pub tool_name: String,
    pub is_error: bool,
    pub content: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_contexts: Vec<String>,
    #[serde(default)]
    pub conclude_turn: bool,
}

impl ToolExecutionOutcome {
    pub fn ok(call_id: impl Into<String>, tool_name: impl Into<String>, content: Value) -> Self {
        Self {
            call_id: call_id.into(),
            tool_name: tool_name.into(),
            is_error: false,
            content,
            error: None,
            meta: None,
            additional_contexts: Vec::new(),
            conclude_turn: false,
        }
    }

    pub fn err(
        call_id: impl Into<String>,
        tool_name: impl Into<String>,
        code: &str,
        message: impl Into<String>,
    ) -> Self {
        let message = message.into();
        Self {
            call_id: call_id.into(),
            tool_name: tool_name.into(),
            is_error: true,
            content: json!([{ "type": "text", "text": message }]),
            error: Some(ToolFailure {
                message,
                code: Some(code.to_owned()),
                reason: None,
            }),
            meta: None,
            additional_contexts: Vec::new(),
            conclude_turn: false,
        }
    }

    pub fn aborted_before_dispatch(
        call_id: impl Into<String>,
        tool_name: impl Into<String>,
    ) -> Self {
        Self::err(
            call_id,
            tool_name,
            error_codes::ABORTED_BEFORE_DISPATCH,
            "Error: tool call aborted before dispatch",
        )
    }
}

/// Incoming model tool call request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolCallRequest {
    pub call_id: String,
    pub name: String,
    pub raw_arguments: String,
}

/// Execution handler for a registered tool.
#[async_trait]
pub trait ToolHandler: Send + Sync {
    fn schema(&self) -> ToolSchema;

    /// Pure classifier for overlap with sibling tool calls. Only an exact
    /// `true` opts in; omission, invalid arguments, and panics are exclusive,
    /// mirroring `ToolDefinition.isConcurrencySafe` in the TypeScript oracle.
    fn is_concurrency_safe(&self, _args: &Value) -> bool {
        false
    }

    async fn execute(&self, call_id: &str, args: Value) -> ToolExecutionOutcome;
}

/// Monotonic deny-only guard evaluated after pre-execute and approval.
#[async_trait]
pub trait ToolGuard: Send + Sync {
    async fn check(&self, tool_name: &str, args: &Value) -> Option<String>;
}

/// Narrow facade for `ctx.approval`.
#[async_trait]
pub trait ApprovalFacade: Send + Sync {
    async fn request_approval(
        &self,
        tool_name: &str,
        call_id: &str,
        reason: Option<&str>,
    ) -> ApprovalOutcome;
}

/// Narrow facade for pre-execute policy hooks.
#[async_trait]
pub trait PreExecuteHook: Send + Sync {
    async fn pre_execute(&self, tool_name: &str, call_id: &str, args: &Value) -> PreToolDecision;
}

/// Narrow facade for post-execute hooks.
#[async_trait]
pub trait PostExecuteHook: Send + Sync {
    async fn post_execute(
        &self,
        tool_name: &str,
        call_id: &str,
        outcome: &ToolExecutionOutcome,
    ) -> PostToolDecision;
}

/// Frozen per-step resolved tool set.
#[derive(Clone)]
pub struct ResolvedToolSet {
    tools: HashMap<String, Arc<dyn ToolHandler>>,
    order: Vec<String>,
}

impl ResolvedToolSet {
    pub fn schemas(&self) -> Vec<ToolSchema> {
        self.order
            .iter()
            .filter_map(|name| self.tools.get(name).map(|t| t.schema()))
            .collect()
    }

    pub fn known_names(&self) -> Vec<String> {
        self.order.clone()
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn ToolHandler>> {
        self.tools.get(name).cloned()
    }
}

/// Tool registry owning registered tools, guards, and pipeline hooks.
#[derive(Clone, Default)]
pub struct ToolRegistry {
    tools: Arc<RwLock<Vec<(String, Arc<dyn ToolHandler>)>>>,
    guards: Arc<RwLock<Vec<Arc<dyn ToolGuard>>>>,
    pre_hooks: Arc<RwLock<Vec<Arc<dyn PreExecuteHook>>>>,
    post_hooks: Arc<RwLock<Vec<Arc<dyn PostExecuteHook>>>>,
    approval: Arc<RwLock<Option<Arc<dyn ApprovalFacade>>>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, handler: Arc<dyn ToolHandler>) -> Result<(), String> {
        let name = handler.schema().name;
        let mut guard = self.tools.write().expect("tool registry lock poisoned");
        if guard.iter().any(|(n, _)| n == &name) {
            return Err(format!("duplicate tool registration: {name}"));
        }
        guard.push((name, handler));
        Ok(())
    }

    pub fn unregister(&self, name: &str) -> bool {
        let mut guard = self.tools.write().expect("tool registry lock poisoned");
        let before = guard.len();
        guard.retain(|(n, _)| n != name);
        guard.len() != before
    }

    pub fn add_guard(&self, guard_impl: Arc<dyn ToolGuard>) {
        self.guards
            .write()
            .expect("guards lock poisoned")
            .push(guard_impl);
    }

    pub fn add_pre_hook(&self, hook: Arc<dyn PreExecuteHook>) {
        self.pre_hooks
            .write()
            .expect("pre_hooks lock poisoned")
            .push(hook);
    }

    pub fn add_post_hook(&self, hook: Arc<dyn PostExecuteHook>) {
        self.post_hooks
            .write()
            .expect("post_hooks lock poisoned")
            .push(hook);
    }

    pub fn set_approval(&self, approval: Option<Arc<dyn ApprovalFacade>>) {
        *self.approval.write().expect("approval lock poisoned") = approval;
    }

    /// Resolve a frozen tool set for one proposed step.
    pub fn resolve(&self, allowed_names: Option<&HashSet<String>>) -> ResolvedToolSet {
        let guard = self.tools.read().expect("tool registry lock poisoned");
        let mut tools = HashMap::new();
        let mut order = Vec::new();
        for (name, handler) in guard.iter() {
            if let Some(filter) = allowed_names
                && !filter.contains(name)
            {
                continue;
            }
            order.push(name.clone());
            tools.insert(name.clone(), handler.clone());
        }
        ResolvedToolSet { tools, order }
    }

    /// Execute one tool call through the full pipeline:
    /// parse args -> pre-execute -> approval -> guards -> body -> post-execute.
    pub async fn execute_one(
        &self,
        tool_set: &ResolvedToolSet,
        call: &ToolCallRequest,
        aborted: bool,
    ) -> ToolExecutionOutcome {
        if aborted {
            return ToolExecutionOutcome::aborted_before_dispatch(&call.call_id, &call.name);
        }
        let Some(handler) = tool_set.get(&call.name) else {
            return ToolExecutionOutcome::err(
                &call.call_id,
                &call.name,
                error_codes::UNKNOWN_TOOL,
                format!("Unknown tool: {}", call.name),
            );
        };
        let parsed: Value = match serde_json::from_str(&call.raw_arguments) {
            Ok(v) => v,
            Err(err) => {
                return ToolExecutionOutcome::err(
                    &call.call_id,
                    &call.name,
                    error_codes::INVALID_ARGUMENTS,
                    format!("Invalid tool arguments JSON: {err}"),
                );
            }
        };

        let pre_hooks = self.pre_hooks.read().expect("pre_hooks poisoned").clone();
        for hook in pre_hooks {
            match hook.pre_execute(&call.name, &call.call_id, &parsed).await {
                PreToolDecision::Allow => {}
                PreToolDecision::Deny { reason, .. } => {
                    return ToolExecutionOutcome::err(
                        &call.call_id,
                        &call.name,
                        error_codes::TOOL_DENIED,
                        reason,
                    );
                }
                PreToolDecision::Cancel => {
                    return ToolExecutionOutcome::err(
                        &call.call_id,
                        &call.name,
                        error_codes::TOOL_CANCELLED,
                        "Tool call cancelled",
                    );
                }
                PreToolDecision::Ask { reason, .. } => {
                    let approval = self.approval.read().expect("approval poisoned").clone();
                    let Some(approval) = approval else {
                        return ToolExecutionOutcome::err(
                            &call.call_id,
                            &call.name,
                            error_codes::TOOL_DENIED,
                            "Approval required but no approval service is available",
                        );
                    };
                    match approval
                        .request_approval(&call.name, &call.call_id, reason.as_deref())
                        .await
                    {
                        ApprovalOutcome::AllowedOnce => {}
                        ApprovalOutcome::Rejected => {
                            return ToolExecutionOutcome::err(
                                &call.call_id,
                                &call.name,
                                error_codes::TOOL_DENIED,
                                "Tool call rejected by user",
                            );
                        }
                        ApprovalOutcome::Cancelled => {
                            return ToolExecutionOutcome::err(
                                &call.call_id,
                                &call.name,
                                error_codes::TOOL_CANCELLED,
                                "Tool approval cancelled",
                            );
                        }
                    }
                }
            }
        }

        let guards = self.guards.read().expect("guards poisoned").clone();
        for g in guards {
            if let Some(reason) = g.check(&call.name, &parsed).await {
                return ToolExecutionOutcome::err(
                    &call.call_id,
                    &call.name,
                    error_codes::TOOL_DENIED,
                    reason,
                );
            }
        }

        let mut outcome = handler.execute(&call.call_id, parsed).await;

        let post_hooks = self.post_hooks.read().expect("post_hooks poisoned").clone();
        for hook in post_hooks {
            match hook.post_execute(&call.name, &call.call_id, &outcome).await {
                PostToolDecision::Accept { content, .. } => {
                    if let Some(c) = content {
                        outcome.content = c;
                    }
                }
                PostToolDecision::Block { feedback, .. } => {
                    outcome = ToolExecutionOutcome::err(
                        &call.call_id,
                        &call.name,
                        error_codes::TOOL_BLOCKED_POST_EXECUTE,
                        feedback,
                    );
                    break;
                }
            }
        }

        outcome
    }

    fn execution_mode_for(
        &self,
        tool_set: &ResolvedToolSet,
        call: &ToolCallRequest,
    ) -> ToolExecutionMode {
        let Ok(args) = serde_json::from_str::<Value>(&call.raw_arguments) else {
            return ToolExecutionMode::Exclusive;
        };
        let Some(handler) = tool_set.get(&call.name) else {
            return ToolExecutionMode::Exclusive;
        };
        let safe = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            handler.is_concurrency_safe(&args)
        }))
        .unwrap_or(false);
        if safe {
            ToolExecutionMode::Parallel
        } else {
            ToolExecutionMode::Exclusive
        }
    }

    /// Execute a batch of tool calls in model order, collecting FIFO
    /// `additional_contexts` and tracking whether any successful call requested
    /// `conclude_turn`. Contiguous calls whose handlers explicitly opt in through
    /// `is_concurrency_safe` overlap up to `max_parallel`; all other calls are
    /// exclusive ordering barriers. Results always commit in model order.
    pub async fn execute_batch_with_limit(
        &self,
        tool_set: &ResolvedToolSet,
        calls: &[ToolCallRequest],
        is_aborted: impl Fn() -> bool,
        max_parallel: usize,
    ) -> ToolBatchResult {
        let mut results = Vec::with_capacity(calls.len());
        let mut additional_contexts = Vec::new();
        let mut concluded = false;
        let max_parallel = max_parallel.max(1);

        let record = |outcome: ToolExecutionOutcome,
                      results: &mut Vec<ToolExecutionOutcome>,
                      additional_contexts: &mut Vec<String>,
                      concluded: &mut bool| {
            if !outcome.is_error && outcome.conclude_turn {
                *concluded = true;
            }
            additional_contexts.extend(outcome.additional_contexts.clone());
            results.push(outcome);
        };

        let mut index = 0;
        while index < calls.len() {
            let mode = self.execution_mode_for(tool_set, &calls[index]);
            if mode == ToolExecutionMode::Exclusive {
                let outcome = self
                    .execute_one(tool_set, &calls[index], is_aborted())
                    .await;
                record(
                    outcome,
                    &mut results,
                    &mut additional_contexts,
                    &mut concluded,
                );
                index += 1;
                continue;
            }

            let start = index;
            index += 1;
            while index < calls.len()
                && self.execution_mode_for(tool_set, &calls[index]) == ToolExecutionMode::Parallel
            {
                index += 1;
            }
            let group = &calls[start..index];
            let outcomes: Vec<ToolExecutionOutcome> = dsh_prelude::futures::stream::iter(
                group
                    .iter()
                    .map(|call| self.execute_one(tool_set, call, is_aborted())),
            )
            .buffered(max_parallel)
            .collect()
            .await;
            for outcome in outcomes {
                record(
                    outcome,
                    &mut results,
                    &mut additional_contexts,
                    &mut concluded,
                );
            }
        }

        ToolBatchResult {
            results,
            additional_contexts,
            concluded,
        }
    }

    /// Execute a batch with the executor default parallel budget.
    pub async fn execute_batch(
        &self,
        tool_set: &ResolvedToolSet,
        calls: &[ToolCallRequest],
        is_aborted: impl Fn() -> bool,
    ) -> ToolBatchResult {
        self.execute_batch_with_limit(tool_set, calls, is_aborted, 10)
            .await
    }
}

/// Settled result of one tool batch.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolBatchResult {
    pub results: Vec<ToolExecutionOutcome>,
    pub additional_contexts: Vec<String>,
    pub concluded: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct AddTool;

    #[async_trait]
    impl ToolHandler for AddTool {
        fn schema(&self) -> ToolSchema {
            ToolSchema {
                name: "add".into(),
                description: "Add two numbers".into(),
                parameters: json!({ "type": "object" }),
                defer_loading: None,
            }
        }

        async fn execute(&self, call_id: &str, args: Value) -> ToolExecutionOutcome {
            let a = args["a"].as_i64().unwrap_or(0);
            let b = args["b"].as_i64().unwrap_or(0);
            ToolExecutionOutcome::ok(call_id, "add", json!(a + b))
        }
    }

    struct DenyNegativeGuard;

    #[async_trait]
    impl ToolGuard for DenyNegativeGuard {
        async fn check(&self, _tool_name: &str, args: &Value) -> Option<String> {
            if args["a"].as_i64().unwrap_or(0) < 0 {
                Some("negative inputs denied".into())
            } else {
                None
            }
        }
    }

    #[test]
    fn pipeline_executes_guards_and_aborted_before_dispatch() {
        let rt = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let reg = ToolRegistry::new();
            reg.register(Arc::new(AddTool)).unwrap();
            reg.add_guard(Arc::new(DenyNegativeGuard));
            let set = reg.resolve(None);

            let ok = reg
                .execute_one(
                    &set,
                    &ToolCallRequest {
                        call_id: "1".into(),
                        name: "add".into(),
                        raw_arguments: r#"{"a":2,"b":3}"#.into(),
                    },
                    false,
                )
                .await;
            assert!(!ok.is_error);
            assert_eq!(ok.content, json!(5));

            let denied = reg
                .execute_one(
                    &set,
                    &ToolCallRequest {
                        call_id: "2".into(),
                        name: "add".into(),
                        raw_arguments: r#"{"a":-1,"b":3}"#.into(),
                    },
                    false,
                )
                .await;
            assert!(denied.is_error);
            assert_eq!(
                denied.error.as_ref().and_then(|e| e.code.as_deref()),
                Some(error_codes::TOOL_DENIED)
            );

            let aborted = reg
                .execute_one(
                    &set,
                    &ToolCallRequest {
                        call_id: "3".into(),
                        name: "add".into(),
                        raw_arguments: "{}".into(),
                    },
                    true,
                )
                .await;
            assert!(aborted.is_error);
            assert_eq!(
                aborted.error.as_ref().and_then(|e| e.code.as_deref()),
                Some(error_codes::ABORTED_BEFORE_DISPATCH)
            );
        });
    }
}
