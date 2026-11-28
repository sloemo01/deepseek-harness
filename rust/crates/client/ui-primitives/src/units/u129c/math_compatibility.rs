//! Backslash-delimited TeX compatibility scanning.
//!
//! Markdown's upstream math grammar handles `$`/`$$`. This module is the native
//! seam for the singleton micromark extension's externally visible additions:
//! `\(...\)` inline math and `\[...\]` display math. Scanner semantics avoid
//! escaping the first delimiter's backslash and only recognize unescaped
//! closers.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Kind of a compatibility math construct.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompatibilityMathKind {
    Inline,
    Display,
}

/// A complete `\(...\)` or `\[...\]` construct in source text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityMathSpan {
    pub kind: CompatibilityMathKind,
    pub start: usize,
    pub end: usize,
    pub value_start: usize,
    pub value_end: usize,
    pub value: String,
}

/// The singleton extension surface. `flow` and `text` mirror micromark's two
/// tokenizer namespaces; native markdown integration consumes the scanner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MathCompatibility {
    pub flow: &'static str,
    pub text: &'static str,
}

static MATH_COMPATIBILITY: MathCompatibility = MathCompatibility {
    flow: "mathCompatibilityFlow",
    text: "mathCompatibilityText",
};

/// Return the compatibility extension singleton, matching `mathCompatibility()`.
pub fn math_compatibility() -> &'static MathCompatibility {
    &MATH_COMPATIBILITY
}

fn preceding_backslashes(bytes: &[u8], index: usize) -> usize {
    let mut count = 0;
    let mut cursor = index;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        count += 1;
        cursor -= 1;
    }
    count
}

fn escaped(bytes: &[u8], index: usize) -> bool {
    preceding_backslashes(bytes, index) % 2 == 1
}

fn is_compatibility_open(bytes: &[u8], index: usize, close: u8) -> bool {
    bytes.get(index) == Some(&b'\\')
        && bytes.get(index + 1) == Some(&close)
        && preceding_backslashes(bytes, index) % 2 == 0
}

/// Scan one source string for complete compatibility constructs. Incomplete
/// candidates are ignored in linear time; malformed input never forces rescan.
pub fn scan_math_compatibility(text: &str) -> Vec<CompatibilityMathSpan> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut index = 0;
    while index + 1 < bytes.len() {
        let (kind, close) = if is_compatibility_open(bytes, index, b'(') {
            (CompatibilityMathKind::Inline, b')')
        } else if is_compatibility_open(bytes, index, b'[') {
            (CompatibilityMathKind::Display, b']')
        } else {
            index += 1;
            continue;
        };
        let mut cursor = index + 2;
        let mut closing = None;
        while cursor + 1 < bytes.len() {
            if bytes[cursor] == b'\\' && bytes[cursor + 1] == close && !escaped(bytes, cursor) {
                closing = Some(cursor);
                break;
            }
            cursor += 1;
        }
        let Some(close_index) = closing else {
            index += 2;
            continue;
        };
        spans.push(CompatibilityMathSpan {
            kind,
            start: index,
            end: close_index + 2,
            value_start: index + 2,
            value_end: close_index,
            value: text[index + 2..close_index].to_string(),
        });
        index = close_index + 2;
    }
    spans
}

/// Whether a position is inside a fenced code body according to a simple
/// markdown fence walk. Integration uses this to keep TeX-looking fenced code
/// literal without coupling the scanner to a particular mdast implementation.
pub fn fenced_code_positions(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut open: Option<(char, usize, usize)> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start_matches(|character| character == ' ' || character == '\t');
        let marker = trimmed.chars().next();
        let run = trimmed
            .chars()
            .take_while(|character| Some(*character) == marker && matches!(character, '`' | '~'))
            .count();
        if run >= 3 {
            let marker = marker.unwrap_or('`');
            if let Some((open_marker, open_run, start)) = open {
                if marker == open_marker && run >= open_run {
                    ranges.push((start, offset + line.len()));
                    open = None;
                }
            } else {
                open = Some((marker, run, offset));
            }
        }
        offset += line.len();
    }
    ranges
}

/// Scan complete constructs outside fenced code ranges.
pub fn scan_math_outside_fences(text: &str) -> Vec<CompatibilityMathSpan> {
    let fences = fenced_code_positions(text);
    scan_math_compatibility(text)
        .into_iter()
        .filter(|span| {
            !fences
                .iter()
                .any(|(start, end)| span.start >= *start && span.end <= *end)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_complete_backslash_constructs() {
        let spans = scan_math_compatibility(r"\(x\) and \[y\]");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].kind, CompatibilityMathKind::Inline);
        assert_eq!(spans[0].value, "x");
        assert_eq!(spans[1].kind, CompatibilityMathKind::Display);
        assert_eq!(spans[1].value, "y");
    }

    #[test]
    fn ignores_incomplete_and_escaped_openers() {
        assert!(scan_math_compatibility(r"\(\theta").is_empty());
        assert!(scan_math_compatibility(r"\\(x\)").is_empty());
    }

    #[test]
    fn ignores_closers_after_escaped_backslashes() {
        assert!(scan_math_compatibility(r"\(a\\)").is_empty());
        let complete = scan_math_compatibility(r"\(a\\\)");
        assert_eq!(complete.len(), 1);
        assert_eq!(complete[0].value, r"a\\");
    }

    #[test]
    fn singleton_has_flow_and_text_namespaces() {
        let first = math_compatibility();
        assert_eq!(first.flow, "mathCompatibilityFlow");
        assert_eq!(first.text, "mathCompatibilityText");
        assert!(std::ptr::eq(first, math_compatibility()));
    }
}
