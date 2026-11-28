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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u167a::wire::WorkspaceDiffHunk;

    fn hunk(lines: &[&str]) -> WorkspaceDiffHunk {
        WorkspaceDiffHunk {
            old_start: 10,
            old_lines: 3,
            new_start: 10,
            new_lines: 4,
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        }
    }

    #[test]
    fn the_line_cap_is_the_oracle_constant() {
        assert_eq!(MAX_RENDERED_LINES, 5000);
    }

    #[test]
    fn unified_rows_number_each_side_independently() {
        let rows = hunk_rows(&hunk(&[" ctx", "-old", "+new", "+added"]));
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0],
            DiffRow {
                kind: DiffRowKind::Context,
                old: Some(10),
                new: Some(10),
                text: "ctx".into(),
            }
        );
        assert_eq!(
            rows[1],
            DiffRow {
                kind: DiffRowKind::Del,
                old: Some(11),
                new: None,
                text: "old".into(),
            }
        );
        assert_eq!(
            rows[2],
            DiffRow {
                kind: DiffRowKind::Add,
                old: None,
                new: Some(11),
                text: "new".into(),
            }
        );
        assert_eq!(
            rows[3],
            DiffRow {
                kind: DiffRowKind::Add,
                old: None,
                new: Some(12),
                text: "added".into(),
            }
        );
    }

    #[test]
    fn split_rows_align_deletion_runs_with_the_following_additions() {
        let rows = split_rows(&hunk(&["-a", "-b", "+x", " ctx"]));
        // Two deletions against one addition: the second row keeps only its left cell.
        assert_eq!(rows.len(), 3);
        assert!(rows[0].left.is_some() && rows[0].right.is_some());
        assert_eq!(
            rows[0].left.as_ref().map(|cell| cell.text.as_str()),
            Some("a")
        );
        assert_eq!(
            rows[0].right.as_ref().map(|cell| cell.text.as_str()),
            Some("x")
        );
        assert!(rows[1].left.is_some() && rows[1].right.is_none());
        assert_eq!(
            rows[1].left.as_ref().map(|cell| cell.text.as_str()),
            Some("b")
        );
        // Context lines sit on both sides.
        assert!(rows[2].left.is_some() && rows[2].right.is_some());
    }

    #[test]
    fn overlong_comparisons_truncate_at_the_cap() {
        let big: Vec<String> = (0..6000).map(|n| format!("+line{n}")).collect();
        let big_hunk = WorkspaceDiffHunk {
            old_start: 1,
            old_lines: 0,
            new_start: 1,
            new_lines: 6000,
            lines: big,
        };
        let (kept, truncated) = rendered_hunks(&[big_hunk]);
        assert!(truncated);
        let total: usize = kept.iter().map(|h| h.lines.len()).sum();
        assert_eq!(total, MAX_RENDERED_LINES);
        let (untouched, truncated) = rendered_hunks(&[hunk(&["+a", "+b"])]);
        assert!(!truncated);
        assert_eq!(untouched.len(), 1);
    }
}
