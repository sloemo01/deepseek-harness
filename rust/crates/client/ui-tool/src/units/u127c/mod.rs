//! Platform-neutral terminal, todo, generic-row, and web-card models.

pub mod row;
pub mod terminal;
pub mod todo;
pub mod web;

pub use row::{
    FILE_TARGET_MOVE, FILE_TARGET_SEPARATOR, ImageFormatter, PatchOperation, PatchOperationKind,
    ToolRowFileTarget, ToolRowModel, classify_tool, derive_auto_review_denial, format_tool_body,
    parse_patch_operations, result_text, tool_row_model, tool_title_key,
};
pub use terminal::{
    LocalizedTerminalCardModel, TerminalBlockLabels, TerminalCardModel, TerminalCardProps,
    TerminalCopy, is_background_shell_call, is_settled_persistent_shell_call,
    is_spilled_shell_call, localize_terminal_card_model, normalize_segments, resolve_terminal_cwd,
    terminal_block_labels, terminal_card_model, terminal_exit_label, terminal_failed,
};
pub use todo::{
    TodoBaseline, TodoDiffResult, TodoHistory, TodoItem, TodoProjectionEvent, project_todo_history,
    todo_diff_model,
};
pub use web::{WebCardModel, WebSource, web_card_model, web_fetch_href};
