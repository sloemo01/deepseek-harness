//! Semantic draft snapshots shared by storage, programmatic input, and editor restoration.

use dsh_prelude::serde_json::Value;

use super::draft_editor::{
    DraftCommand, DraftInput, DraftQuote, DraftReference, DraftSnapshot, Occurrence,
};

/// Number of UTF-16 code units in a Rust string. Draft offsets are persisted
/// in these units because the original editor is a browser text document.
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Slice by UTF-16 code-unit offsets, returning owned valid UTF-8. Offsets
/// inside a surrogate pair are invalid editor data and therefore yield `None`.
pub fn utf16_slice(text: &str, start: usize, end: usize) -> Option<String> {
    if start > end || end > utf16_len(text) {
        return None;
    }
    let mut out = String::new();
    let mut position = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        let next = position + width;
        if next > start && position < end {
            if position < start || next > end {
                return None;
            }
            out.push(ch);
        }
        position = next;
        if position >= end {
            break;
        }
    }
    Some(out)
}

/// Project selected visible text as an ordinary Markdown blockquote.
pub fn format_quote_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(|line| format!("> {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Copy input into the semantic draft representation without editor identities.
pub fn resolve_draft_input(input: &DraftInput) -> DraftSnapshot {
    match input {
        DraftInput::Text(text) => DraftSnapshot {
            text: text.clone(),
            references: Vec::new(),
            command: None,
            quotes: None,
        },
        DraftInput::Snapshot(snapshot) => DraftSnapshot {
            text: snapshot.text.clone(),
            references: snapshot.references.iter().map(copy_reference).collect(),
            command: snapshot.command.as_ref().map(|command| DraftCommand {
                token: command.token.clone(),
            }),
            quotes: snapshot.quotes.as_ref().map(|quotes| quotes.clone()),
        },
    }
}

/// Decode persisted drafts, accepting the earlier plain-string representation.
/// Invalid or non-conforming data is discarded rather than partially restored.
pub fn parse_stored_draft(value: &Value) -> Option<DraftSnapshot> {
    if let Some(text) = value.as_str() {
        return Some(resolve_draft_input(&DraftInput::Text(text.to_owned())));
    }
    let snapshot: DraftSnapshot = dsh_prelude::serde_json::from_value(value.clone()).ok()?;
    validate_draft_snapshot(&snapshot).then_some(snapshot)
}

/// Validate the persisted span invariants enforced by the TypeScript zod schema.
pub fn validate_draft_snapshot(draft: &DraftSnapshot) -> bool {
    let spelling = draft
        .command
        .as_ref()
        .map(|command| command.token.trim_end());
    if let Some(spelling) = spelling {
        let mut chars = spelling.chars();
        if chars.next() != Some('/') || chars.next().is_none_or(char::is_whitespace) {
            return false;
        }
        if !draft.text.starts_with(spelling) {
            return false;
        }
    }

    let mut end = spelling.map_or(0, utf16_len);
    for reference in &draft.references {
        if reference.length == 0
            || reference.offset < end
            || reference.length != utf16_len(&reference.clipboard_text)
        {
            return false;
        }
        end = reference.offset + reference.length;
        if end > utf16_len(&draft.text)
            || utf16_slice(&draft.text, reference.offset, end).as_deref()
                != Some(reference.clipboard_text.as_str())
        {
            return false;
        }
    }

    for quote in draft.quotes.as_deref().unwrap_or(&[]) {
        let formatted = format_quote_text(&quote.text);
        if quote.length == 0
            || quote.text.trim().is_empty()
            || quote.length != utf16_len(&formatted)
            || utf16_slice(&draft.text, quote.offset, quote.offset + quote.length).as_deref()
                != Some(formatted.as_str())
        {
            return false;
        }
    }

    end = spelling.map_or(0, utf16_len);
    let mut spans: Vec<(usize, usize)> = draft
        .references
        .iter()
        .map(|reference| (reference.offset, reference.length))
        .chain(
            draft
                .quotes
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|quote| (quote.offset, quote.length)),
        )
        .collect();
    spans.sort_unstable();
    for (offset, length) in spans {
        if offset < end {
            return false;
        }
        end = offset + length;
        if end > utf16_len(&draft.text) {
            return false;
        }
    }
    true
}

/// Export reference identities without editor-local occurrence ids.
pub fn snapshot_draft(
    text: impl Into<String>,
    occurrences: &[Occurrence],
    command_token: Option<&str>,
    quotes: &[DraftQuote],
) -> DraftSnapshot {
    DraftSnapshot {
        text: text.into(),
        references: occurrences
            .iter()
            .map(|occurrence| copy_reference(&occurrence.draft_reference()))
            .collect(),
        command: command_token.map(|token| DraftCommand {
            token: token.to_owned(),
        }),
        quotes: (!quotes.is_empty()).then(|| quotes.to_vec()),
    }
}

fn copy_reference(reference: &DraftReference) -> DraftReference {
    reference.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    use crate::units::u117a::draft_editor::ReferenceAppearance;

    #[test]
    fn quote_format_normalizes_line_endings_and_prefixes_every_line() {
        assert_eq!(format_quote_text("a\r\nb\rc"), "> a\n> b\n> c");
    }

    #[test]
    fn utf16_positions_count_astral_pairs_like_the_browser() {
        assert_eq!(utf16_len("a🐳b"), 4);
        assert_eq!(utf16_slice("a🐳b", 1, 3).as_deref(), Some("🐳"));
        assert_eq!(utf16_slice("a🐳b", 1, 2), None);
    }

    #[test]
    fn parses_legacy_string_drafts() {
        let draft = parse_stored_draft(&json!("hello")).unwrap();
        assert_eq!(draft.text, "hello");
        assert!(draft.references.is_empty());
    }

    #[test]
    fn rejects_overlapping_reference_spans() {
        let reference = DraftReference {
            source: "file".into(),
            ref_id: "a".into(),
            offset: 0,
            length: 2,
            label: "a".into(),
            appearance: Some(ReferenceAppearance::File),
            clipboard_text: "/a".into(),
            invalid: None,
        };
        let mut second = reference.clone();
        second.offset = 1;
        let snapshot = DraftSnapshot {
            text: "/a/a".into(),
            references: vec![reference, second],
            command: None,
            quotes: None,
        };
        assert!(!validate_draft_snapshot(&snapshot));
    }
}
