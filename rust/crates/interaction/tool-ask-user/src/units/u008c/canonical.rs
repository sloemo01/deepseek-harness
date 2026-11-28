//! Canonical `dsh-core-tools` binding for `ask_user_question`.

use std::sync::Arc;

use dsh_core_tools::units::u022a::{ToolRegistration, ToolRegistry as CanonicalRegistry};
use dsh_core_tools::units::u022b::{
    ContentBlock as CanonicalContentBlock, DefineToolOptions, HarnessError,
    ToolDefinition as CanonicalToolDefinition, define_tool,
};
use facade::{
    AgentHandle, CancellationToken, ToolCallId, ToolDefinition as LegacyDefinition, ToolError,
    ToolExecution,
};

use super::*;

struct AbortJoinOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortJoinOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn canonical_error(error: ToolError) -> HarnessError {
    match error {
        ToolError::Args(error) => dsh_core_tools::units::u022b::ToolArgsError::new(error.0).into(),
        ToolError::ContextUnavailable(error) => {
            dsh_core_tools::units::u022b::ToolContextUnavailableError::new(error.0).into()
        }
        ToolError::Service(error) => {
            HarnessError::harness(error.to_string(), "USER_QUESTIONS_ERROR")
        }
    }
}

/// Re-home one behavior-preserving legacy definition onto the canonical tool
/// wire: schema compilation, argument validation, execution context, content
/// blocks, registration, and result rendering are all owned by core-tools.
pub fn canonical_definition(
    definition: LegacyDefinition,
) -> Result<CanonicalToolDefinition, HarnessError> {
    let legacy_execute = definition.execute;
    let legacy_render = definition.render;
    define_tool(DefineToolOptions {
        name: definition.name.to_string(),
        description: definition.description,
        parameters: definition.parameters,
        output_schema: definition.output_schema,
        render: Arc::new(move |args, value| {
            Ok((legacy_render)(args, value)
                .into_iter()
                .map(|block| match block {
                    facade::ContentBlock::Text(text) => CanonicalContentBlock::text_block(text),
                })
                .collect())
        }),
        presentation_meta: None,
        defer_loading: None,
        timeout_ms: None,
        is_concurrency_safe: Some(Arc::new(|_| false)),
        execute: Arc::new(move |args, exec| {
            let legacy_execute = legacy_execute.clone();
            Box::pin(async move {
                let local_signal = CancellationToken::new();
                let canonical_signal = exec.signal();
                let relay = if canonical_signal.aborted() {
                    local_signal.cancel();
                    None
                } else {
                    let local_signal_clone = local_signal.clone();
                    Some(tokio::spawn(async move {
                        canonical_signal.wait().await;
                        local_signal_clone.cancel();
                    }))
                };
                let _relay_cleanup = relay.map(AbortJoinOnDrop);
                let local_exec = ToolExecution {
                    agent: exec
                        .agent
                        .clone()
                        .map(|agent| AgentHandle(agent as Arc<dyn std::any::Any + Send + Sync>)),
                    call_id: ToolCallId(exec.call_id.clone()),
                    signal: local_signal,
                };
                (legacy_execute)(args, &local_exec)
                    .await
                    .map_err(canonical_error)
            })
        }),
        project_content: None,
        finalize_content: None,
        present_call: None,
        present_result: None,
    })
}

/// Register the configured tool on the canonical registry.
pub fn apply_canonical(
    registry: &CanonicalRegistry,
    user_questions: Arc<dyn facade::UserQuestions>,
    config: &Config,
) -> Result<ToolRegistration, ApplyError> {
    config.validate().map_err(ApplyError::Config)?;
    let local = match config.mode {
        Mode::Legacy => legacy::legacy_tool_definition(user_questions),
        Mode::Timed => timed::timed_tool_definition(user_questions, config.timeout)
            .map_err(ApplyError::Timeout)?,
    };
    let definition = canonical_definition(local).map_err(|error| {
        ApplyError::Timeout(ToolError::Service(dsh_prelude::anyhow::anyhow!(
            error.to_string()
        )))
    })?;
    registry.register(Arc::new(definition)).map_err(|error| {
        ApplyError::Timeout(ToolError::Service(dsh_prelude::anyhow::anyhow!(
            error.to_string()
        )))
    })
}
