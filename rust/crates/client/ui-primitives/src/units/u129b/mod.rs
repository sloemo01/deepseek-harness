//! Terminal display, ANSI parsing, tooltips, and code-file classification.

pub mod ansi;
pub mod code_file_types;
pub mod terminal;
pub mod tooltip;

pub use ansi::{AnsiLine, AnsiSpan, AnsiStyle, parse_ansi_lines};
pub use code_file_types::{
    CodeFileType, FileTypeProjectContext, classify_code_file_type, is_code_file_type,
    is_link_code_extension,
};
pub use terminal::{
    DEFAULT_TERMINAL_MAX_LINES, HeadTailCap, TerminalBlockLabels, TerminalBlockProps,
    TerminalBlockView, TerminalRunState, TerminalRunStatus, TerminalSnapshot, head_tail_cap,
    prompt_label, run_state, status_text, terminal_lines_empty, terminal_snapshot,
    visible_terminal_lines,
};
pub use tooltip::{
    TooltipAlign, TooltipAnchor, TooltipLabel, TooltipModel, TooltipPlacement,
    TooltipPlacementInput, TooltipSide, TooltipSuppression, TooltipView, place_tooltip,
};
