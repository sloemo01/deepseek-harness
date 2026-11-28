//! Canonical composition seam for `tool-todo`.

use std::sync::Arc;

use dsh_core_tools::units::u022a::{ToolRegistration, ToolRegistry};
use dsh_core_tools::units::u022b::presentation::{GenericCallView, ToolCallView};
use dsh_core_tools::units::u022b::{
    ContentBlock, DefineToolOptions, HarnessError, ToolDefinition, ToolSchema, define_tool,
    tool_args_error,
};
use dsh_prelude::serde_json::{Value, json};

use super::errors::ToolContextUnavailableError;
use super::tool::TodoWriteOutput;
use super::tool::{
    Config, TOOL_NAME, TodoWriteArgs, describe, output_schema_spec, parameter_schema_spec,
    to_todo_list,
};
use super::types::TodoItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoWriteAction {
    Set,
    Add,
    Complete,
}

impl TodoWriteAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::Add => "add",
            Self::Complete => "complete",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodosState {
    pub todos: Vec<TodoItem>,
    pub last_action: Option<TodoWriteAction>,
}

#[derive(Debug, Clone)]
pub struct TodosProjectionRegistration {
    pub key: String,
    pub state_version: u32,
    pub summary_included: bool,
}

impl Default for TodosProjectionRegistration {
    fn default() -> Self {
        Self {
            key: "todos".into(),
            state_version: 2,
            summary_included: false,
        }
    }
}

impl TodosProjectionRegistration {
    pub fn init(&self) -> Option<TodosState> {
        None
    }

    pub fn apply(&self, state: Option<TodosState>, payload: &Value) -> TodosState {
        let todos = payload
            .get("todos")
            .and_then(Value::as_array)
            .map(|raw| {
                raw.iter()
                    .filter_map(|value| {
                        dsh_prelude::serde_json::from_value::<TodoItem>(value.clone()).ok()
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        match payload
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("set")
        {
            "add" => {
                let mut state = state.unwrap_or(TodosState {
                    todos: Vec::new(),
                    last_action: None,
                });
                state.todos.extend(todos);
                state.last_action = Some(TodoWriteAction::Add);
                state
            }
            "complete" => {
                let mut state = state.unwrap_or(TodosState {
                    todos: Vec::new(),
                    last_action: None,
                });
                for completed in todos {
                    if let Some(existing) = state
                        .todos
                        .iter_mut()
                        .find(|item| item.content == completed.content)
                    {
                        *existing = completed;
                    }
                }
                state.last_action = Some(TodoWriteAction::Complete);
                state
            }
            _ => TodosState {
                todos,
                last_action: Some(TodoWriteAction::Set),
            },
        }
    }
}

pub trait SessionProjectionsFacade {
    fn register_todos(&mut self, registration: TodosProjectionRegistration);
}

/// Build the canonical model-facing `todo_write` tool.
pub fn todo_tool_definition(config: Config) -> Result<ToolDefinition, HarnessError> {
    let allow_parallel = config.allow_parallel_in_progress;
    define_tool(DefineToolOptions {
        name: TOOL_NAME.to_string(),
        description: describe(allow_parallel),
        parameters: parameter_schema_spec(),
        output_schema: output_schema_spec(),
        render: Arc::new(move |_args, value| {
            let pending = value
                .pointer("/counts/pending")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let in_progress = value
                .pointer("/counts/inProgress")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let completed = value
                .pointer("/counts/completed")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            Ok(vec![ContentBlock::Text {
                text: format!(
                    "Updated todo list: {pending} pending, {in_progress} in progress, {completed} completed."
                ),
            }])
        }),
        execute: Arc::new(move |args, exec| {
            Box::pin(async move {
                let typed: TodoWriteArgs = dsh_prelude::serde_json::from_value(args)
                    .map_err(|error| tool_args_error(&[error.to_string()]))?;
                let todos: Vec<TodoItem> =
                    to_todo_list(&typed.todos, allow_parallel).map_err(HarnessError::from)?;
                let agent = exec.agent.clone().ok_or_else(|| {
                    HarnessError::from(ToolContextUnavailableError::new(
                        "todo_write requires an owning agent session",
                    ))
                })?;
                agent
                    .append_event("todo/write", json!({ "todos": &todos }))
                    .map_err(|error| {
                        HarnessError::harness(error.to_string(), "SESSION_APPEND_FAILED")
                    })?;
                Ok::<_, HarnessError>(
                    dsh_prelude::serde_json::to_value(TodoWriteOutput::from_todos(&todos))
                        .expect("todo output is serializable"),
                )
            })
        }),
        timeout_ms: None,
        presentation_meta: None,
        defer_loading: None,
        is_concurrency_safe: Some(Arc::new(|_| false)),
        project_content: None,
        finalize_content: None,
        present_call: Some(Arc::new(|args| {
            let count = args
                .get("todos")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            Some(ToolCallView::Generic(GenericCallView {
                title: format!("Update todo list ({count} items)"),
                ..GenericCallView::default()
            }))
        })),
        present_result: None,
    })
}

/// Register the `todos` projection unit and canonical `todo_write` tool, in
/// the oracle's projection-first order.
pub fn apply(
    tools: &ToolRegistry,
    projections: &mut dyn SessionProjectionsFacade,
    config: Config,
) -> Result<ToolRegistration, HarnessError> {
    projections.register_todos(TodosProjectionRegistration::default());
    tools.register(Arc::new(todo_tool_definition(config)?))
}

/// Canonical schema projection retained for snapshot consumers.
pub fn todo_tool_schema(config: Config) -> Result<ToolSchema, HarnessError> {
    Ok(todo_tool_definition(config)?.schema())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::Agent;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_session::units::u023a::LiveSession;
    use dsh_core_tools::units::u022b::{ToolExecutionInput, ToolSignal};
    use dsh_prelude::serde_json::json;

    #[derive(Default)]
    struct RecordingProjections {
        projection: Option<TodosProjectionRegistration>,
    }

    impl SessionProjectionsFacade for RecordingProjections {
        fn register_todos(&mut self, registration: TodosProjectionRegistration) {
            self.projection = Some(registration);
        }
    }

    fn input(agent: Option<Arc<Agent>>) -> ToolExecutionInput {
        let mut input = ToolExecutionInput::root(
            "call-1",
            TOOL_NAME,
            json!({
                "todos": [{"content":"finish migration","status":"in_progress"}]
            }),
            ToolSignal::new(),
        );
        input.agent = agent;
        input
    }

    fn agent() -> Arc<Agent> {
        let session =
            LiveSession::new(SessionHeader::new(SessionId::from("s1"), 1), Vec::new()).unwrap();
        Agent::compose(session, AgentOptions::default()).unwrap()
    }

    #[test]
    fn projection_registration_projects_oracle_events() {
        let registration = TodosProjectionRegistration::default();
        assert_eq!(registration.key, "todos");
        assert_eq!(registration.state_version, 2);
        let state = registration.apply(
            None,
            &json!({"todos":[{"content":"x","status":"pending"}],"action":"set"}),
        );
        assert_eq!(state.todos[0].content, "x");
        assert_eq!(state.last_action, Some(TodoWriteAction::Set));
    }

    #[tokio::test]
    async fn canonical_registration_composes_with_a_real_agent() {
        let registry = ToolRegistry::new();
        let mut projections = RecordingProjections::default();
        let registration = apply(
            &registry,
            &mut projections,
            Config {
                allow_parallel_in_progress: false,
            },
        )
        .unwrap();
        assert!(projections.projection.is_some());
        assert_eq!(registration.definition().name, TOOL_NAME);
        assert!(
            registration
                .definition()
                .description
                .contains("exactly one todo")
        );

        let agent = agent();
        let result = registry.execute_input(input(Some(agent.clone()))).await;
        assert!(!result.is_error, "{:?}", result.error);
        let output = result.value.unwrap();
        assert_eq!(output["counts"]["inProgress"], json!(1));
        assert_eq!(agent.session().events()[0].kind, "todo/write");
    }

    #[tokio::test]
    async fn non_agent_execution_is_the_oracle_context_failure() {
        let registry = ToolRegistry::new();
        let _registration = registry
            .register(Arc::new(
                todo_tool_definition(Config {
                    allow_parallel_in_progress: true,
                })
                .unwrap(),
            ))
            .unwrap();
        let result = registry.execute_input(input(None)).await;
        let error = result.error.unwrap();
        let info = error.info.unwrap();
        assert_eq!(info.name, "ToolContextUnavailableError");
        assert_eq!(info.code, "TOOL_CONTEXT_UNAVAILABLE");
        assert_eq!(error.message, "todo_write requires an owning agent session");
    }
}
