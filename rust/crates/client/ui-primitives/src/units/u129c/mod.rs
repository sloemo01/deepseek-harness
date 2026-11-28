//! Incremental markdown blocks, math compatibility, settings forms, and code blocks.

pub mod code_block;
pub mod incremental;
pub mod math_compatibility;
pub mod settings_form;

pub use code_block::{
    CodeBlockProps, CodeBlockSnapshot, CodeBlockView, CodeHighlighter, CodeToolbarLabels,
    DiffFence, DiffRow, DiffRowKind, HighlightSpan, PlainCodeHighlighter, code_block_snapshot,
    is_diff_content, is_diff_fence_language, parse_diff_fence,
};
pub use incremental::{
    IncrementalBlocks, IncrementalMarkdownParser, MarkdownNode, MarkdownPoint, MarkdownPosition,
    MarkdownRoot, PositionedBlock, UNSTABLE_TAIL_BLOCKS, advance_point, block_key,
    committable_line_prefix_length, contains_closing_fence, line_terminator_end,
    trailing_line_terminator,
};
pub use math_compatibility::{
    CompatibilityMathKind, CompatibilityMathSpan, MathCompatibility, fenced_code_positions,
    math_compatibility, scan_math_compatibility, scan_math_outside_fences,
};
pub use settings_form::{
    SettingsFieldSpec, SettingsFieldState, SettingsFieldWrite, SettingsFormActions,
    SettingsFormModel, SettingsFormPathOp, SettingsFormScope, SettingsFormScopeSnapshot,
    SettingsFormShell, SettingsFormStatus, SettingsSecretSpec, SnapshotStore,
    settings_number_field, settings_text_field,
};
