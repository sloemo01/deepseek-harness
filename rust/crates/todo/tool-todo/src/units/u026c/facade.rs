//! Cross-lane service facades and the plugin activation (`apply` in the
//! oracle's `packages/todo/tool-todo/src/index.ts`).
//!
//! CROSS-LANE FACADES: the oracle injects `tools` and `sessionProjections`,
//! whose Rust counterparts (`dsh-core-tools` units `u022a`/`u022b` and
//! `dsh-session-session-projection` unit `u038a`) are still placeholders owned
//! by other lanes. The traits below are the narrowest seam this plugin
//! consumes. When those lanes land, the integrator should replace these traits
//! with adapters onto the real service types — the registration payloads
//! ([`TodoToolDefinition`], [`TodosProjectionRegistration`]) already carry the
//! complete oracle-authored data, so the adapter is mechanical.

use dsh_prelude::serde_json::Value;

use super::projection::{self, STATE_VERSION, SUMMARY_INCLUDED, TodosState};
use super::tool::{
    Config, TOOL_NAME, TodoWriteArgs, TodoWriteSession, describe, execute, output_schema_spec,
    parameter_schema_spec, present_call,
};
use super::types::TODOS_PROJECTION_KEY;

/// Everything the `tools` registry needs to install `todo_write`, captured
/// once per activation.
///
/// The registry owns shorthand-schema compilation, argument validation,
/// execution-pipeline concerns, and disposal; this definition is the authored
/// payload it consumes.
#[derive(Debug, Clone)]
pub struct TodoToolDefinition {
    /// `todo_write`.
    pub name: &'static str,
    /// The model-facing description for this activation's parallel policy.
    pub description: String,
    /// The authored `ParameterSchemaSpec` shorthand tree.
    pub parameters: Value,
    /// The authored output `ValueSchemaSpec` shorthand tree.
    pub output_schema: Value,
    /// This activation's parallel-in-progress policy, closing over `execute`.
    pub allow_parallel_in_progress: bool,
}

impl TodoToolDefinition {
    /// Build the definition for one deployment config.
    pub fn new(config: Config) -> Self {
        Self {
            name: TOOL_NAME,
            description: describe(config.allow_parallel_in_progress),
            parameters: parameter_schema_spec(),
            output_schema: output_schema_spec(),
            allow_parallel_in_progress: config.allow_parallel_in_progress,
        }
    }

    /// Execute one schema-validated call, exactly as the oracle's `execute`.
    pub fn execute(
        &self,
        args: &TodoWriteArgs,
        session: Option<&mut dyn TodoWriteSession>,
    ) -> Result<super::tool::TodoWriteOutput, super::errors::TodoWriteError> {
        execute(args, self.allow_parallel_in_progress, session)
    }

    /// The oracle's `presentCall` for one call.
    pub fn present_call(&self, args: &TodoWriteArgs) -> Value {
        present_call(args)
    }
}

/// Everything the `sessionProjections` registry needs to install the `todos`
/// projection unit. `state_version` and the summary exclusion are part of the
/// persisted/replay contract.
#[derive(Debug, Clone, Copy)]
pub struct TodosProjectionRegistration {
    /// `todos`.
    pub key: &'static str,
    /// `2` in the oracle.
    pub state_version: u32,
    /// `false`: excluded from Session summary payloads.
    pub summary_included: bool,
}

impl Default for TodosProjectionRegistration {
    fn default() -> Self {
        Self {
            key: TODOS_PROJECTION_KEY,
            state_version: STATE_VERSION,
            summary_included: SUMMARY_INCLUDED,
        }
    }
}

impl TodosProjectionRegistration {
    /// `init`: `None` before the first write.
    pub fn init(&self) -> TodosState {
        projection::init()
    }

    /// One fold step; see [`projection::apply`].
    pub fn apply(
        &self,
        state: TodosState,
        event_type: &str,
        data: &Value,
    ) -> Result<TodosState, dsh_prelude::serde_json::Error> {
        projection::apply(state, event_type, data)
    }

    /// `wire.view`: the identity projection.
    pub fn view(&self, state: &TodosState) -> TodosState {
        projection::view(state)
    }
}

/// The narrowest `tools` registry seam this plugin consumes
/// (`ctx.tools.register` in the oracle).
pub trait ToolsRegistryFacade {
    /// Install the `todo_write` definition. Registration is an effect: the
    /// returned token stands for the registration's lifetime, and dropping or
    /// disposing it unregisters the tool, mirroring the oracle registry's
    /// disposer semantics.
    fn register_todo_write(&mut self, definition: TodoToolDefinition);
}

/// The narrowest `sessionProjections` seam this plugin consumes
/// (`ctx.sessionProjections.register` in the oracle).
pub trait SessionProjectionsFacade {
    /// Install the `todos` projection unit.
    fn register_todos(&mut self, registration: TodosProjectionRegistration);
}

/// The plugin activation: register the `todos` projection unit and the
/// `todo_write` tool, in the oracle's order (projection first, tool second).
pub fn apply(
    tools: &mut dyn ToolsRegistryFacade,
    projections: &mut dyn SessionProjectionsFacade,
    config: Config,
) {
    projections.register_todos(TodosProjectionRegistration::default());
    tools.register_todo_write(TodoToolDefinition::new(config));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct RecordingTools {
        tool: Option<TodoToolDefinition>,
    }

    impl ToolsRegistryFacade for RecordingTools {
        fn register_todo_write(&mut self, definition: TodoToolDefinition) {
            self.tool = Some(definition);
        }
    }

    #[derive(Default)]
    struct RecordingProjections {
        projection: Option<TodosProjectionRegistration>,
    }

    impl SessionProjectionsFacade for RecordingProjections {
        fn register_todos(&mut self, registration: TodosProjectionRegistration) {
            self.projection = Some(registration);
        }
    }

    #[test]
    fn apply_registers_projection_then_tool_with_oracle_payloads() {
        let mut tools = RecordingTools::default();
        let mut projections = RecordingProjections::default();
        apply(
            &mut tools,
            &mut projections,
            Config {
                allow_parallel_in_progress: false,
            },
        );
        let projection = projections.projection.unwrap();
        assert_eq!(projection.key, "todos");
        assert_eq!(projection.state_version, 2);
        assert!(!projection.summary_included);
        assert_eq!(projection.init(), None);
        let tool = tools.tool.unwrap();
        assert_eq!(tool.name, "todo_write");
        assert!(
            tool.description
                .contains("keep exactly one todo `in_progress`")
        );
        assert_eq!(tool.parameters["todos"]["type"], "array");
        assert_eq!(
            tool.parameters["todos"]["items"]["properties"]["status"]["enum"],
            dsh_prelude::serde_json::json!(["pending", "in_progress", "completed"])
        );
        assert_eq!(tool.output_schema["type"], "object");
    }
}
