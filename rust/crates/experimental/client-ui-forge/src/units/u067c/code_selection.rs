//! Side-aware code selection extraction.
//!
//! Browser selection ranges are replaced by an explicit `CodeFragment` facade: GPUI render adapters
//! supply the fragments intersected by the native selection and their partial text. Ordering,
//! filtering, empty-line retention, and newline joining match the TypeScript exactly.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeSide {
    L,
    R,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeSelection {
    pub side: CodeSide,
    pub from: u32,
    pub to: u32,
    pub text: String,
}

/// Native result of walking from a pointer/selection anchor to its closest `[data-review-code]`.
/// Render adapters construct this after their own hit test; `inside_root` is the DOM
/// `root.contains(code)` condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeHit {
    pub inside_root: bool,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

/// Find the side where a text selection begins; unified context belongs to the new side.
pub fn code_side_at(hit: Option<CodeHit>) -> Option<CodeSide> {
    let hit = hit?;
    if !hit.inside_root {
        return None;
    }
    Some(if hit.new_line.is_none() {
        CodeSide::L
    } else {
        CodeSide::R
    })
}

/// One intersected code fragment on the selected side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeFragment {
    pub line: u32,
    pub text: String,
    /// Whether the complete rendered code line was empty; empty selections of such lines still
    /// contribute a row, exactly as `text !== '' || code.textContent === ''` does.
    pub rendered_empty: bool,
}

/// Read only fragments of the selected side, retaining partial first and last lines for copy.
pub fn read_code_selection(side: CodeSide, fragments: &[CodeFragment]) -> Option<CodeSelection> {
    let fragments: Vec<&CodeFragment> = fragments
        .iter()
        .filter(|fragment| !fragment.text.is_empty() || fragment.rendered_empty)
        .collect();
    let first = fragments.first()?;
    let last = fragments.last()?;
    Some(CodeSelection {
        side,
        from: first.line,
        to: last.line,
        text: fragments
            .iter()
            .map(|fragment| fragment.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unified_context_is_new_side_and_outside_is_none() {
        assert_eq!(code_side_at(None), None);
        assert_eq!(
            code_side_at(Some(CodeHit {
                inside_root: false,
                old_line: None,
                new_line: Some(1)
            })),
            None
        );
        assert_eq!(
            code_side_at(Some(CodeHit {
                inside_root: true,
                old_line: Some(1),
                new_line: None
            })),
            Some(CodeSide::L)
        );
        assert_eq!(
            code_side_at(Some(CodeHit {
                inside_root: true,
                old_line: None,
                new_line: Some(1)
            })),
            Some(CodeSide::R)
        );
    }

    #[test]
    fn joins_selected_lines_and_retains_empty_rendered_lines() {
        let selection = read_code_selection(
            CodeSide::R,
            &[
                CodeFragment {
                    line: 2,
                    text: "a".into(),
                    rendered_empty: false,
                },
                CodeFragment {
                    line: 3,
                    text: String::new(),
                    rendered_empty: true,
                },
                CodeFragment {
                    line: 4,
                    text: "z".into(),
                    rendered_empty: false,
                },
            ],
        )
        .unwrap();
        assert_eq!(
            (selection.from, selection.to, selection.text.as_str()),
            (2, 4, "a\n\nz")
        );
    }
}
