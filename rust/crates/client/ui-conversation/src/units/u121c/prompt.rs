//! Semantic draft prompt serialization, including Markdown quote boundaries.

use std::future::Future;

use crate::units::u117a::draft::{format_quote_text, utf16_slice};
use crate::units::u117a::draft_editor::DraftSnapshot;

const QUOTE_SEPARATOR: &str = "\n\n";

#[derive(Clone, Debug, PartialEq, Eq)]
enum DraftToken {
    Text(String),
    Quote(String),
}

#[derive(Clone, Debug)]
struct DraftSpan {
    offset: usize,
    length: usize,
    token: DraftToken,
}

fn push_text(tokens: &mut Vec<DraftToken>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(DraftToken::Text(last)) = tokens.last_mut() {
        last.push_str(text);
    } else {
        tokens.push(DraftToken::Text(text.to_owned()));
    }
}

fn normalize_quote_boundaries(tokens: Vec<DraftToken>) -> Vec<DraftToken> {
    let mut normalized: Vec<DraftToken> = Vec::new();
    for token in tokens {
        if let DraftToken::Text(text) = token {
            push_text(&mut normalized, &text);
            continue;
        }
        if let Some(DraftToken::Text(previous)) = normalized.last_mut() {
            let trimmed = previous.trim_end().to_owned();
            *previous = trimmed;
            if !previous.is_empty() {
                previous.push_str(QUOTE_SEPARATOR);
            }
        }
        if matches!(normalized.last(), Some(DraftToken::Text(text)) if text.is_empty()) {
            normalized.pop();
        }
        if matches!(normalized.last(), Some(DraftToken::Quote(_))) {
            normalized.push(DraftToken::Text(QUOTE_SEPARATOR.to_owned()));
        }
        normalized.push(token);
    }

    for index in 0..normalized.len() {
        if !matches!(normalized[index], DraftToken::Quote(_)) {
            continue;
        }
        let Some(DraftToken::Text(next_text)) = normalized.get(index + 1).cloned() else {
            continue;
        };
        if next_text == QUOTE_SEPARATOR
            && matches!(normalized.get(index + 2), Some(DraftToken::Quote(_)))
        {
            continue;
        }
        let trimmed = next_text.trim_start().to_owned();
        let replacement = if trimmed.is_empty() {
            trimmed
        } else {
            format!("{QUOTE_SEPARATOR}{trimmed}")
        };
        normalized[index + 1] = DraftToken::Text(replacement);
    }
    normalized
        .into_iter()
        .filter(|token| match token {
            DraftToken::Quote(_) => true,
            DraftToken::Text(text) => !text.is_empty(),
        })
        .collect()
}

fn slice(text: &str, start: usize, end: usize) -> String {
    utf16_slice(text, start, end).unwrap_or_default()
}

fn build(draft: &DraftSnapshot, references: Vec<DraftSpan>) -> String {
    let mut spans = references;
    if let Some(quotes) = &draft.quotes {
        spans.extend(quotes.iter().map(|quote| DraftSpan {
            offset: quote.offset,
            length: quote.length,
            token: DraftToken::Quote(quote.text.clone()),
        }));
    }
    spans.sort_by_key(|span| span.offset);
    let mut tokens = Vec::new();
    let mut cursor = 0;
    for span in spans {
        push_text(&mut tokens, &slice(&draft.text, cursor, span.offset));
        match span.token {
            DraftToken::Text(text) => push_text(&mut tokens, &text),
            quote @ DraftToken::Quote(_) => tokens.push(quote),
        }
        cursor = span.offset + span.length;
    }
    push_text(
        &mut tokens,
        &slice(&draft.text, cursor, utf16_len(&draft.text)),
    );
    if let Some(DraftToken::Text(first)) = tokens.first_mut() {
        *first = first.trim_start().to_owned();
    }
    if let Some(DraftToken::Text(last)) = tokens.last_mut() {
        *last = last.trim_end().to_owned();
    }
    normalize_quote_boundaries(tokens)
        .into_iter()
        .map(|token| match token {
            DraftToken::Quote(text) => format_quote_text(&text),
            DraftToken::Text(text) => text,
        })
        .collect()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Serialize a draft whose reference serialization is synchronous.
///
/// This is the chip-free fast path and the native adapter's testable core of
/// the TypeScript sync-or-promise union.
pub fn serialize_draft_prompt_with(
    draft: &DraftSnapshot,
    serialize_reference: impl Fn(&str, &str) -> String,
) -> String {
    let references = draft
        .references
        .iter()
        .map(|reference| DraftSpan {
            offset: reference.offset,
            length: reference.length,
            token: DraftToken::Text(serialize_reference(&reference.source, &reference.ref_id)),
        })
        .collect();
    build(draft, references)
}

/// Serialize a draft whose reference serializers are asynchronous owner codecs.
pub async fn serialize_draft_prompt_async<Fut>(
    draft: &DraftSnapshot,
    serialize_reference: impl Fn(&str, &str) -> Fut,
) -> String
where
    Fut: Future<Output = String>,
{
    let mut references = Vec::with_capacity(draft.references.len());
    for reference in &draft.references {
        let text = serialize_reference(&reference.source, &reference.ref_id).await;
        references.push(DraftSpan {
            offset: reference.offset,
            length: reference.length,
            token: DraftToken::Text(text),
        });
    }
    build(draft, references)
}

/// Serialize a draft with no references; exactly the synchronous oracle fast path.
pub fn serialize_reference_free_draft(draft: &DraftSnapshot) -> String {
    build(draft, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u117a::draft_editor::{DraftQuote, DraftReference};

    #[test]
    fn serializes_reference_outside_quote_as_markdown() {
        let quote = "/review @literal";
        let quoted = format_quote_text(quote);
        let draft = DraftSnapshot {
            text: format!("@session {quoted}"),
            references: vec![DraftReference {
                source: "session".into(),
                ref_id: "id".into(),
                offset: 0,
                length: 8,
                label: "Session".into(),
                appearance: None,
                clipboard_text: "@session".into(),
                invalid: None,
            }],
            command: None,
            quotes: Some(vec![DraftQuote {
                offset: 9,
                length: utf16_len(&quoted),
                text: quote.into(),
                summary: None,
            }]),
        };
        let prompt = serialize_draft_prompt_with(&draft, |source, reference| {
            assert_eq!((source, reference), ("session", "id"));
            "@[Session](dsh-session:id)".into()
        });
        assert_eq!(prompt, format!("@[Session](dsh-session:id)\n\n{quoted}"));
    }

    #[test]
    fn adjacent_quotes_have_exactly_one_blank_line() {
        let draft = DraftSnapshot {
            text: "> a\n\n> b".into(),
            references: vec![],
            command: None,
            quotes: Some(vec![
                DraftQuote {
                    offset: 0,
                    length: 3,
                    text: "a".into(),
                    summary: None,
                },
                DraftQuote {
                    offset: 5,
                    length: 3,
                    text: "b".into(),
                    summary: None,
                },
            ]),
        };
        assert_eq!(serialize_reference_free_draft(&draft), "> a\n\n> b");
    }

    #[test]
    fn text_around_quotes_is_trimmed_and_separated() {
        let draft = DraftSnapshot {
            text: " hello  > quote  world  ".into(),
            references: vec![],
            command: None,
            quotes: Some(vec![DraftQuote {
                offset: 8,
                length: 7,
                text: "quote".into(),
                summary: None,
            }]),
        };
        assert_eq!(
            serialize_reference_free_draft(&draft),
            "hello\n\n> quote\n\nworld"
        );
    }
}
