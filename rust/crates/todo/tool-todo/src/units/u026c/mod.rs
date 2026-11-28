//! Migration unit `u026c`: the `todo_write` tool and `todos` session
//! projection of `packages/todo/tool-todo` (`client.ts`, `index.ts`,
//! `types.ts`), ported to native Rust.
//!
//! Model-facing whole-list replacement. Each call appends a `todo/write`
//! snapshot to the calling agent's session; replay is last-write-wins, and UIs
//! render from session events. A non-agent caller has no owning list and is
//! rejected.
//!
//! The oracle's `./client` half-entry is a pure re-export of `./types`; in
//! Rust both host and client consumers share [`types`] directly, which keeps
//! the same zero-duplication single-source projection.
//!
//! Layout:
//! - [`types`] — `TodoItem`/`TodoStatus`, the `todo/write` payload, and the
//!   projection key constants.
//! - [`tool`] — the `todo_write` definition: configuration, model-facing
//!   description, authored schema specs, value validation, execution, Native
//!   render, and call presentation.
//! - [`projection`] — the `todos` projection fold, wire validation, and
//!   registration constants.
//! - [`errors`] — the exact `ToolArgsError`/`ToolContextUnavailableError`
//!   contract (cross-lane facade; see module docs).
//! - [`facade`] — the narrow registry seams and the plugin activation.

pub mod errors;
pub mod facade;
pub mod projection;
pub mod tool;
pub mod types;

pub use errors::{
    INVALID_ARGS_CODE, TOOL_CONTEXT_UNAVAILABLE_CODE, TodoWriteError, ToolArgsError,
    ToolContextUnavailableError,
};
pub use facade::{
    SessionProjectionsFacade, TodoWriteAction, TodosProjectionRegistration, TodosState, apply,
    todo_tool_definition, todo_tool_schema,
};
pub use tool::{
    Config, INJECT, PLUGIN_NAME, TOOL_NAME, TodoArgItem, TodoCounts, TodoWriteArgs,
    TodoWriteOutput, TodoWriteSession, describe, execute, output_schema_spec,
    parameter_schema_spec, present_call, to_todo_list,
};
pub use types::{TODO_WRITE_EVENT, TODOS_PROJECTION_KEY, TodoItem, TodoStatus, TodoWriteData};
