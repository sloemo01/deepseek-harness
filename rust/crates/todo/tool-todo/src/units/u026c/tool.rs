//! The `todo_write` model-facing tool, ported from
//! `packages/todo/tool-todo/src/index.ts`.
//!
//! Model-facing whole-list replacement. Each call appends a `todo/write`
//! snapshot to the calling agent's session; replay is last-write-wins, and UIs
//! render from session events. A non-agent caller has no owning list and is
//! rejected.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

use super::errors::{TodoWriteError, ToolArgsError, ToolContextUnavailableError};
use super::types::{TodoItem, TodoStatus};

/// The plugin's registration name (`name` in the oracle).
pub const PLUGIN_NAME: &str = "tool-todo";

/// The plugin's injection declarations, in oracle order (`inject`).
pub const INJECT: [&str; 2] = ["tools", "sessionProjections"];

/// The registered tool name.
pub const TOOL_NAME: &str = "todo_write";

/// Model-facing todo tool configuration.
///
/// Mirrors the oracle's schemastery `z.object({ allowParallelInProgress:
/// z.boolean().required() })`: the field is a required deployment choice, so
/// deserialization fails loud when it is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Required deployment choice for whether several todos may be
    /// `in_progress` at once. True suits agents that run work concurrently —
    /// subagents, background commands, workflow fan-out — and the description
    /// then instructs the model to mark every actively worked task. False
    /// restores the single-active discipline: the description asks for exactly
    /// one, and a call marking more is rejected.
    pub allow_parallel_in_progress: bool,
}

const DESCRIPTION_HEAD: &str = "Record and update a task list to plan multi-step work and show \
     progress; skip it for trivial single-step tasks. Add one todo per concrete step before you \
     start. ";

const DESCRIPTION_PARALLEL: &str = "While work remains, keep the todos being worked on \
     `in_progress`, several only when work runs in parallel. ";

const DESCRIPTION_SINGLE: &str = "While work remains, keep exactly one todo `in_progress`. ";

const DESCRIPTION_TAIL: &str = "Mark each todo `completed` as soon as it is done.";

/// The model-facing description for one activation. The active-status clause
/// is the only part that varies, because it is the only instruction the
/// parallel policy changes.
pub fn describe(allow_parallel: bool) -> String {
    let mut out = String::from(DESCRIPTION_HEAD);
    out.push_str(if allow_parallel {
        DESCRIPTION_PARALLEL
    } else {
        DESCRIPTION_SINGLE
    });
    out.push_str(DESCRIPTION_TAIL);
    out
}

/// The parameter schema spec exactly as authored in the oracle, in the
/// `dsh-tools` `ParameterSchemaSpec` shorthand tree.
///
/// CROSS-LANE FACADE: compilation of this shorthand into the enforced raw JSON
/// Schema subset (`parameterSchemaSpecToJsonSchema`) is owned by
/// `dsh-core-tools` (lanes `u022a`/`u022b`). This unit publishes the authored
/// spec tree; the registry facade in `facade.rs` is the seam where the shared
/// compiler plugs in.
pub fn parameter_schema_spec() -> Value {
    json!({
        "todos": {
            "type": "array",
            "required": true,
            "description": "The COMPLETE task list, replacing any previous list.",
            "items": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "content": {
                        "type": "string",
                        "required": true,
                        "description": "What the task is — a short imperative line.",
                    },
                    "status": {
                        "type": "string",
                        "required": true,
                        "enum": ["pending", "in_progress", "completed"],
                        "description": "pending (not started) | in_progress (now) | completed (done).",
                    },
                },
            },
        },
    })
}

/// The output value schema spec exactly as authored in the oracle
/// (`output.schema`), in the same shorthand tree form.
pub fn output_schema_spec() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "todos": {
                "type": "array",
                "required": true,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        "content": { "type": "string", "required": true },
                        "status": {
                            "type": "string",
                            "required": true,
                            "enum": ["pending", "in_progress", "completed"],
                        },
                    },
                },
            },
            "counts": {
                "type": "object",
                "additionalProperties": false,
                "required": true,
                "properties": {
                    "pending": { "type": "integer", "required": true },
                    "inProgress": { "type": "integer", "required": true },
                    "completed": { "type": "integer", "required": true },
                },
            },
        },
    })
}

/// One model-supplied todo argument entry, after the registry's schema pass
/// has enforced the status enum and rejected unknown item keys. This is the
/// typed args shape `InferArgs` produces in the oracle; parsing model JSON
/// into it is the parser boundary of this crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoArgItem {
    pub content: String,
    pub status: TodoStatus,
}

/// The typed `todos` argument object of one `todo_write` call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoWriteArgs {
    pub todos: Vec<TodoArgItem>,
}

/// Validate the value constraints the parameter schema spec can't express and
/// build the canonical [`TodoItem`] list: trimmed non-empty unique content,
/// and at most one `in_progress` item unless the deployment allows parallel
/// work.
///
/// Exact oracle violation strings (`toTodoList` in the oracle):
/// - `todos[{index}].content must be a non-empty string`
/// - `todos[{index}].content duplicates {JSON.stringify(content)}`
/// - `at most one task may be in_progress (got {active})`
pub fn to_todo_list(
    raw: &[TodoArgItem],
    allow_parallel: bool,
) -> Result<Vec<TodoItem>, ToolArgsError> {
    let mut todos: Vec<TodoItem> = Vec::with_capacity(raw.len());
    let mut seen: Vec<&str> = Vec::with_capacity(raw.len());
    let mut active = 0usize;
    for (index, item) in raw.iter().enumerate() {
        let content = item.content.trim();
        if content.is_empty() {
            return Err(ToolArgsError::new(vec![format!(
                "todos[{index}].content must be a non-empty string"
            )]));
        }
        if seen.contains(&content) {
            // JSON.stringify of the offending content, matching the oracle's
            // quoting and escaping exactly.
            let quoted = dsh_prelude::serde_json::to_string(content)
                .unwrap_or_else(|_| "\"<unrepresentable>\"".into());
            return Err(ToolArgsError::new(vec![format!(
                "todos[{index}].content duplicates {quoted}"
            )]));
        }
        seen.push(content);
        if item.status == TodoStatus::InProgress {
            active += 1;
        }
        todos.push(TodoItem {
            content: content.to_owned(),
            status: item.status,
        });
    }
    if !allow_parallel && active > 1 {
        return Err(ToolArgsError::new(vec![format!(
            "at most one task may be in_progress (got {active})"
        )]));
    }
    Ok(todos)
}

/// Per-status counts of one canonical list, keyed with the exact output wire
/// spellings (`pending`, `inProgress`, `completed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoCounts {
    pub pending: u64,
    #[serde(rename = "inProgress")]
    pub in_progress: u64,
    pub completed: u64,
}

/// The canonical output value of one successful `todo_write` call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TodoWriteOutput {
    pub todos: Vec<TodoItem>,
    pub counts: TodoCounts,
}

impl TodoWriteOutput {
    /// Build the canonical output value of one canonical list, counting each
    /// status exactly as the oracle does.
    pub fn from_todos(todos: &[TodoItem]) -> Self {
        let count = |status: TodoStatus| todos.iter().filter(|t| t.status == status).count() as u64;
        TodoWriteOutput {
            todos: todos.to_vec(),
            counts: TodoCounts {
                pending: count(TodoStatus::Pending),
                in_progress: count(TodoStatus::InProgress),
                completed: count(TodoStatus::Completed),
            },
        }
    }

    /// The model-facing Native render of one validated output value: a single
    /// text content block, verbatim from the oracle's `output.render`.
    pub fn render_text(&self) -> String {
        format!(
            "Updated todo list: {} pending, {} in progress, {} completed.",
            self.counts.pending, self.counts.in_progress, self.counts.completed
        )
    }

    /// The render as one content block value (`{type: 'text', text}`).
    pub fn render_blocks(&self) -> Value {
        json!([{ "type": "text", "text": self.render_text() }])
    }
}

/// The execution context the oracle reads (`exec.agent`): whether the call has
/// an owning agent session to append to.
///
/// CROSS-LANE FACADE: the real `ToolRunContext` and `Agent`/`Session` types
/// are owned by `dsh-core-tools` and `dsh-core-agent` lanes. This narrow port
/// captures exactly the capability `todo_write` consumes: appending one
/// `todo/write` event payload to the owning agent session.
pub trait TodoWriteSession {
    /// Append one `todo/write` event carrying this whole-list snapshot to the
    /// owning agent's session. Implementations route to
    /// `agent.session.append('todo/write', { todos })`.
    fn append_todo_write(&mut self, todos: &[TodoItem]);
}

/// Execute one schema-validated `todo_write` call.
///
/// Order of failure matches the oracle: argument value validation first
/// (`toTodoList`), then the owning-agent requirement
/// (`ToolContextUnavailableError` — the list is per-agent-session state; a
/// non-agent caller has nowhere to write it, so reject rather than silently
/// no-op), then the append, then the canonical output value.
pub fn execute(
    args: &TodoWriteArgs,
    allow_parallel: bool,
    session: Option<&mut dyn TodoWriteSession>,
) -> Result<TodoWriteOutput, TodoWriteError> {
    let todos = to_todo_list(&args.todos, allow_parallel)?;
    let Some(session) = session else {
        return Err(ToolContextUnavailableError::new(
            "todo_write requires an owning agent session",
        )
        .into());
    };
    session.append_todo_write(&todos);
    Ok(TodoWriteOutput::from_todos(&todos))
}

/// The presentation of one `todo_write` call, verbatim from the oracle's
/// `presentCall`: a generic card titled `Update todo list`, of kind `other`,
/// carrying the raw `todos` argument as its input.
pub fn present_call(args: &TodoWriteArgs) -> Value {
    json!({
        "card": "generic",
        "title": "Update todo list",
        "kind": "other",
        "rawInput": dsh_prelude::serde_json::to_value(&args.todos)
            .expect("TodoArgItem serialization is infallible"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::to_value;

    fn item(content: &str, status: TodoStatus) -> TodoArgItem {
        TodoArgItem {
            content: content.into(),
            status,
        }
    }

    #[test]
    fn description_matches_the_oracle_verbatim() {
        assert_eq!(
            describe(false),
            "Record and update a task list to plan multi-step work and show progress; skip it \
             for trivial single-step tasks. Add one todo per concrete step before you start. \
             While work remains, keep exactly one todo `in_progress`. Mark each todo `completed` \
             as soon as it is done."
        );
        assert_eq!(
            describe(true),
            "Record and update a task list to plan multi-step work and show progress; skip it \
             for trivial single-step tasks. Add one todo per concrete step before you start. \
             While work remains, keep the todos being worked on `in_progress`, several only when \
             work runs in parallel. Mark each todo `completed` as soon as it is done."
        );
    }

    #[test]
    fn trims_content_and_counts_statuses() {
        let raw = vec![
            item("  write tests  ", TodoStatus::Completed),
            item("run them", TodoStatus::InProgress),
            item("fix failures", TodoStatus::Pending),
        ];
        let todos = to_todo_list(&raw, false).unwrap();
        assert_eq!(todos[0].content, "write tests");
        let out = TodoWriteOutput::from_todos(&todos);
        assert_eq!(out.counts.pending, 1);
        assert_eq!(out.counts.in_progress, 1);
        assert_eq!(out.counts.completed, 1);
        assert_eq!(
            out.render_text(),
            "Updated todo list: 1 pending, 1 in progress, 1 completed."
        );
        assert_eq!(
            out.render_blocks(),
            json!([{"type": "text", "text": "Updated todo list: 1 pending, 1 in progress, 1 completed."}])
        );
    }

    #[test]
    fn rejects_empty_whitespace_only_content() {
        let err = to_todo_list(&[item("   ", TodoStatus::Pending)], false).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid arguments: todos[0].content must be a non-empty string"
        );
    }

    #[test]
    fn rejects_duplicate_trimmed_content_with_json_quoted_message() {
        let raw = vec![
            item("dup", TodoStatus::Pending),
            item("  dup ", TodoStatus::Completed),
        ];
        let err = to_todo_list(&raw, false).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid arguments: todos[1].content duplicates \"dup\""
        );
    }

    #[test]
    fn single_active_discipline_rejects_parallel_marks() {
        let raw = vec![
            item("a", TodoStatus::InProgress),
            item("b", TodoStatus::InProgress),
        ];
        let err = to_todo_list(&raw, false).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid arguments: at most one task may be in_progress (got 2)"
        );
        assert!(to_todo_list(&raw, true).is_ok());
    }

    struct RecordingSession {
        writes: Vec<Vec<TodoItem>>,
    }

    impl TodoWriteSession for RecordingSession {
        fn append_todo_write(&mut self, todos: &[TodoItem]) {
            self.writes.push(todos.to_vec());
        }
    }

    #[test]
    fn execute_appends_then_returns_canonical_output() {
        let mut session = RecordingSession { writes: vec![] };
        let args = TodoWriteArgs {
            todos: vec![item("ship it", TodoStatus::InProgress)],
        };
        let out = execute(&args, false, Some(&mut session)).unwrap();
        assert_eq!(session.writes.len(), 1);
        assert_eq!(session.writes[0][0].content, "ship it");
        assert_eq!(out.todos, session.writes[0]);
        let wire = to_value(&out).unwrap();
        assert_eq!(
            wire,
            json!({
                "todos": [{"content": "ship it", "status": "in_progress"}],
                "counts": {"pending": 0, "inProgress": 1, "completed": 0},
            })
        );
    }

    #[test]
    fn execute_rejects_caller_without_agent_session() {
        let args = TodoWriteArgs {
            todos: vec![item("ship it", TodoStatus::Pending)],
        };
        let err = execute(&args, false, None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "todo_write requires an owning agent session"
        );
        assert_eq!(err.error_name(), "ToolContextUnavailableError");
        assert_eq!(err.code(), "TOOL_CONTEXT_UNAVAILABLE");
    }

    #[test]
    fn args_errors_precede_the_agent_check() {
        let args = TodoWriteArgs {
            todos: vec![item(" ", TodoStatus::Pending)],
        };
        let err = execute(&args, false, None).unwrap_err();
        assert_eq!(err.error_name(), "ToolArgsError");
    }

    #[test]
    fn present_call_matches_the_oracle() {
        let args = TodoWriteArgs {
            todos: vec![item("ship it", TodoStatus::Pending)],
        };
        assert_eq!(
            present_call(&args),
            json!({
                "card": "generic",
                "title": "Update todo list",
                "kind": "other",
                "rawInput": [{"content": "ship it", "status": "pending"}],
            })
        );
    }

    #[test]
    fn config_requires_the_parallel_choice() {
        let parsed: Config =
            dsh_prelude::serde_json::from_value(json!({"allowParallelInProgress": true})).unwrap();
        assert!(parsed.allow_parallel_in_progress);
        assert!(
            dsh_prelude::serde_json::from_value::<Config>(json!({})).is_err(),
            "missing allowParallelInProgress must fail loud"
        );
    }
}
