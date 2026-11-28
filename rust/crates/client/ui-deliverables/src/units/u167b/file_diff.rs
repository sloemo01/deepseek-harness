//! The file comparison view, ported from `client/FileDiff.tsx` and
//! `client/FileDiff.module.css`.
//!
//! Behavior ported in the shared implementation this boundary re-exports:
//!
//! - Unified rows pair numbered deletion/addition lines with their intra-line
//!   highlight spans; split rows place deletions left and additions right
//!   with blank padding cells, and hunk headers span both layouts.
//! - Overlong comparisons truncate at [`MAX_RENDERED_LINES`] = 5000 rendered
//!   lines and draw the truncation notice.
//! - `missing`, `error`, and `loading` states draw their localized status
//!   lines; only the error state offers the retry button, matching the
//!   store's sole retryable state.
//! - Wrap mode toggles line wrapping versus horizontal scroll; split mode
//!   toggles the two-column layout. Scroll positions are independent per
//!   layout, exactly the oracle's scroll-region structure.

pub use crate::units::u167a::diff::{
    ChangesDiffState, DiffHighlighter, DiffRow, DiffRowKind, FileDiffView, HighlightSpan,
    HunkHighlights, MAX_RENDERED_LINES, Retry, SplitCell, SplitRow, hunk_header, hunk_highlights,
    hunk_rows, rendered_hunks, split_row_kind, split_rows,
};
