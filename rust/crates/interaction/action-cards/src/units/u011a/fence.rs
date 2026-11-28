//! Find the fenced blocks of answer text that offer action cards.
//! Port of `packages/interaction/action-cards/src/fence.ts`.
//!
//! Regexes mirror the JavaScript originals; `\d` and `\w` are written as
//! explicit ASCII classes because JavaScript treats them as ASCII-only while
//! the `regex` crate defaults to Unicode-aware classes.

use regex::Regex;
use std::sync::LazyLock;

use crate::units::u011a::types::ACTION_CARD_FENCE_LANGUAGE;

/// Up to three spaces, optionally the marker of the list item the fence
/// starts, then the fence and its info string.
static OPENING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^( {0,3})((?:[-+*]|[0-9]{1,9}[.)]) {1,4})?(`{3,}|~{3,})(.*)$").unwrap()
});

/// An open fence: its closing line, its content indentation and, for a card
/// block, the content read so far.
struct OpenFence {
    closing: Regex,
    outdent: Regex,
    content: Option<Vec<String>>,
}

/// Lowercased leading ASCII letters, digits, `_` and `-` of an info string's
/// first word.
fn language_of(info: &str) -> String {
    let trimmed = info.trim();
    let end = trimmed
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(trimmed.len());
    trimmed[..end].to_lowercase()
}

/// The fence a line opens, or none when the line opens none.
fn opened(line: &str) -> Option<OpenFence> {
    let opening = OPENING.captures(line)?;
    let indent = opening.get(1).map_or("", |m| m.as_str());
    let item = opening.get(2).map(|m| m.as_str());
    let marker = opening.get(3).map_or("", |m| m.as_str());
    let info = opening.get(4).map_or("", |m| m.as_str());
    if marker.starts_with('`') && info.contains('`') {
        return None;
    }
    // In a list item, content lines and the closing line are indented from the
    // item's content column.
    let width = indent.len() + item.map_or(0, str::len);
    let closing_indent = if item.is_none() { 0 } else { width } + 3;
    let marker_char = marker.chars().next()?;
    Some(OpenFence {
        closing: Regex::new(&format!(
            "^ {{0,{closing_indent}}}{marker_char}{{{},}}[ \\t]*$",
            marker.len()
        ))
        .ok()?,
        outdent: Regex::new(&format!("^ {{0,{width}}}")).ok()?,
        content: if language_of(info) == ACTION_CARD_FENCE_LANGUAGE {
            Some(Vec::new())
        } else {
            None
        },
    })
}

/// Contents of the fenced code blocks whose language is `action-card`, in text
/// order. A fence opens with at least three backticks or tildes after at most
/// three spaces, optionally preceded by the marker of the list item it starts.
/// It closes at a line of the same character at least as long, indented at
/// most three spaces past the list item's content column or, outside a list
/// item, the line start; an unclosed fence runs to the end of the text.
/// Content lines lose up to the opening's indentation, marker included.
/// Fences in block quotes or indented four or more spaces are not read.
pub fn action_card_fences(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut fence: Option<OpenFence> = None;
    for line in text
        .split(|c| c == '\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
    {
        match &mut fence {
            None => fence = opened(line),
            Some(open) if open.closing.is_match(line) => {
                if let Some(content) = open.content.take() {
                    found.push(content.join("\n"));
                }
                fence = None;
            }
            Some(open) => {
                if let Some(content) = &mut open.content {
                    content.push(open.outdent.replace(line, "").into_owned());
                }
            }
        }
    }
    if let Some(open) = fence
        && let Some(content) = open.content
    {
        found.push(content.join("\n"));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fences(text: &str) -> Vec<String> {
        action_card_fences(text)
    }

    #[test]
    fn reads_top_level_fences_of_either_marker_in_text_order() {
        assert_eq!(
            fences("Answer.\n\n```action-card\n{\"a\":1}\n```\n"),
            ["{\"a\":1}"]
        );
        assert_eq!(
            fences("x\n~~~~ Action-Card extra words\n{\"b\":2}\n~~~~\nafter"),
            ["{\"b\":2}"]
        );
        assert_eq!(
            fences("```action-card{\"c\":3}\n{\"c\":3}\n```"),
            ["{\"c\":3}"]
        );
        assert_eq!(fences("```action-card\r\n{\"d\":4}\r\n```"), ["{\"d\":4}"]);
        assert_eq!(
            fences("```action-card\n1\n```\ntext\n```action-card\n2\n```"),
            ["1", "2"]
        );
    }

    #[test]
    fn removes_opening_indentation_and_runs_unclosed_fence_to_end() {
        assert_eq!(
            fences("  ```action-card\n  {\"a\":1}\n    {\"b\":2}\n   ```"),
            ["{\"a\":1}\n  {\"b\":2}"]
        );
        assert_eq!(
            fences("text\n```action-card\n{\"open\":true}"),
            ["{\"open\":true}"]
        );
        assert_eq!(
            fences("````action-card\n{\"a\":1}\n```\n````"),
            ["{\"a\":1}\n```"]
        );
    }

    #[test]
    fn reads_fences_in_list_items() {
        assert_eq!(
            fences("- ```json\n  {\"a\":1}\n  ```\n\nText.\n\n```action-card\n{\"b\":2}\n```"),
            ["{\"b\":2}"]
        );
        assert_eq!(
            fences("10. ```action-card\n    {\"c\":3}\n       ```\nafter"),
            ["{\"c\":3}"]
        );
        assert_eq!(
            fences("- ```action-card\n  {\"d\":4}\n      ```\n  ```"),
            ["{\"d\":4}\n    ```"]
        );
        assert_eq!(
            fences("1. Step\n   ```action-card\n   {\"e\":5}\n   ```"),
            ["{\"e\":5}"]
        );
    }

    #[test]
    fn skips_other_languages_nesting_quotes_deep_indent_and_backtick_info() {
        assert!(fences("No card here.").is_empty());
        assert!(fences("action-card mentioned in prose only").is_empty());
        assert!(fences("```json\n{\"action-card\":true}\n```").is_empty());
        assert!(fences("```action-cards\n{}\n```").is_empty());
        assert!(fences("````md\n```action-card\n{\"e\":5}\n```\n````").is_empty());
        assert!(fences("    ```action-card\n    {\"f\":6}\n    ```").is_empty());
        assert!(
            fences("- Item\n  - Nested\n    ```action-card\n    {\"f\":6}\n    ```").is_empty()
        );
        assert!(fences("> ```action-card\n> {\"h\":8}\n> ```").is_empty());
        assert!(fences("```action-card `x`\n{\"g\":7}\n```").is_empty());
    }
}
