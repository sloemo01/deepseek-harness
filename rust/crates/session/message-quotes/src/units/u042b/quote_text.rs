//! Explicit blockquote recognition and decoding for quote presentation.
//!
//! Port of `packages/session/message-quotes/src/client/quote-text.ts`. The
//! oracle operates on UTF-16 text; this port uses Rust `&str` byte offsets,
//! which are the native text unit of the GPUI rewrite. The recognition and
//! decoding semantics — including JavaScript multiline `^` line-start rules
//! (`\n`, `\r`, `\u{2028}`, `\u{2029}`) and the fact that line content stops
//! only at `\r`/`\n` — are reproduced exactly.

/// A byte position at the start of a line under JavaScript's multiline rules:
/// the start of the text, or the position after `\n`, `\r`, `\u{2028}`, or
/// `\u{2029}`.
fn is_line_start(text: &str, pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    let mut chars = text[..pos].chars();
    matches!(
        chars.next_back(),
        Some('\n' | '\r' | '\u{2028}' | '\u{2029}')
    )
}

/// Consume ` {0,3}>` at `pos`; returns the position after `>`.
fn quote_marker(text: &str, mut pos: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut spaces = 0;
    while pos < bytes.len() && bytes[pos] == b' ' && spaces < 3 {
        pos += 1;
        spaces += 1;
    }
    if bytes.get(pos) == Some(&b'>') {
        Some(pos + 1)
    } else {
        None
    }
}

/// Consume `[^\r\n]*`: every byte that is neither `\r` nor `\n` (multibyte
/// characters included, exactly like the JavaScript character class).
fn consume_content(text: &str, mut pos: usize) -> usize {
    let bytes = text.as_bytes();
    while pos < bytes.len() && bytes[pos] != b'\r' && bytes[pos] != b'\n' {
        pos += 1;
    }
    pos
}

/// Attempt the oracle regex `^ {0,3}>[^\r\n]*(?:\r?\n {0,3}>[^\r\n]*)*` at a
/// line-start position. Returns the end offset of the match.
fn match_quote_at(text: &str, pos: usize) -> Option<usize> {
    let mut end = consume_content(text, quote_marker(text, pos)?);
    // Greedily extend with continuation lines joined by `\r?\n`.
    loop {
        let bytes = text.as_bytes();
        let mut next = end;
        if bytes.get(next) == Some(&b'\r') {
            next += 1;
        }
        if bytes.get(next) != Some(&b'\n') {
            break;
        }
        next += 1;
        let Some(after_marker) = quote_marker(text, next) else {
            break;
        };
        end = consume_content(text, after_marker);
    }
    Some(end)
}

/// Remove one blockquote marker from each explicitly quoted line.
///
/// Port of `quoteTextOf`: line endings are normalized (`\r\n` and lone `\r`
/// become `\n`), then one marker `^ {0,3}>[ \t]?` is stripped per line.
pub fn quote_text_of(text: &str) -> String {
    // `\r\n?` → `\n`: CRLF pairs and lone carriage returns both become LF.
    let mut normalized = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            normalized.push('\n');
        } else {
            normalized.push(c);
        }
    }
    // Strip ` {0,3}>[ \t]?` at every JavaScript-multiline line start.
    let mut out = String::with_capacity(normalized.len());
    let mut pos = 0;
    let bytes = normalized.as_bytes();
    let len = bytes.len();
    let mut at_line_start = true;
    while pos < len {
        if at_line_start {
            let mut spaces = 0;
            let mut probe = pos;
            while probe < len && bytes[probe] == b' ' && spaces < 3 {
                probe += 1;
                spaces += 1;
            }
            if bytes.get(probe) == Some(&b'>') {
                probe += 1;
                if matches!(bytes.get(probe), Some(b' ' | b'\t')) {
                    probe += 1;
                }
                pos = probe;
            }
            at_line_start = false;
        }
        // Copy one character; a following position is a line start when the
        // copied character is a JavaScript line terminator.
        let c = normalized[pos..].chars().next().expect("pos is a boundary");
        out.push(c);
        pos += c.len_utf8();
        if matches!(c, '\n' | '\u{2028}' | '\u{2029}') {
            at_line_start = true;
        }
    }
    out
}

/// One blockquote span in the original text, excluding its trailing line break.
///
/// Offsets are UTF-8 byte positions; the oracle's UTF-16 units never escape
/// the original package because consumers only slice the same text with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageQuoteRange {
    pub start: usize,
    pub end: usize,
}

/// Recognize consecutive explicitly marked Markdown blockquote lines.
///
/// Port of `messageQuoteRanges`: ordered nonblank quote spans; inline
/// greater-than signs remain ordinary text. Spans whose decoded text is blank
/// are dropped after matching, exactly like the oracle's `trim() !== ''` gate.
pub fn message_quote_ranges(text: &str) -> Vec<MessageQuoteRange> {
    let mut ranges = Vec::new();
    let mut scan = 0;
    let len = text.len();
    while scan <= len {
        if scan < len && is_line_start(text, scan) {
            if let Some(end) = match_quote_at(text, scan) {
                if end > scan {
                    if !quote_text_of(&text[scan..end]).trim().is_empty() {
                        ranges.push(MessageQuoteRange { start: scan, end });
                    }
                    scan = end;
                    continue;
                }
            }
        }
        // Advance one character (the regex engine advances one UTF-16 unit,
        // but a match attempt only ever succeeds at a line start, so stepping
        // by whole characters cannot skip or duplicate a match).
        match text[scan..].chars().next() {
            Some(c) => scan += c.len_utf8(),
            None => break,
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(text: &str) -> Vec<(usize, usize, &str)> {
        message_quote_ranges(text)
            .iter()
            .map(|r| (r.start, r.end, &text[r.start..r.end]))
            .collect()
    }

    #[test]
    fn recognizes_simple_quote_lines() {
        assert_eq!(ranges("> hello"), vec![(0, 7, "> hello")]);
        assert_eq!(ranges("before\n> hello"), vec![(7, 14, "> hello")]);
        assert_eq!(ranges("hello > not a quote"), vec![]);
        assert_eq!(ranges("   > spaced"), vec![(0, 11, "   > spaced")]);
        // Four leading spaces are a code block, not a quote.
        assert_eq!(ranges("    > code"), vec![]);
    }

    #[test]
    fn joins_consecutive_quote_lines() {
        let text = "> a\n> b\n> c";
        assert_eq!(ranges(text), vec![(0, 11, "> a\n> b\n> c")]);
        let crlf = "> a\r\n> b";
        assert_eq!(ranges(crlf), vec![(0, 8, "> a\r\n> b")]);
        // A lone `\r` does not join quote lines in the oracle regex, but the
        // position after it is still a JavaScript-multiline line start.
        let lone_cr = "> a\r> b";
        assert_eq!(ranges(lone_cr), vec![(0, 3, "> a"), (4, 7, "> b")]);
    }

    #[test]
    fn drops_blank_quotes() {
        assert_eq!(ranges(">\n> \n>  \t"), vec![]);
        // A blank quote line inside a nonblank run is still part of the span.
        let text = "> a\n>\n> b";
        assert_eq!(ranges(text), vec![(0, 9, "> a\n>\n> b")]);
    }

    #[test]
    fn stops_at_unquoted_lines() {
        let text = "> a\nplain\n> b";
        assert_eq!(ranges(text), vec![(0, 3, "> a"), (10, 13, "> b")]);
    }

    #[test]
    fn end_excludes_trailing_line_break() {
        let text = "> a\nnext";
        assert_eq!(ranges(text), vec![(0, 3, "> a")]);
    }

    #[test]
    fn decodes_markers_and_line_endings() {
        assert_eq!(quote_text_of("> a\n>   b"), "a\n  b");
        assert_eq!(quote_text_of(">a"), "a");
        assert_eq!(quote_text_of("  >\t x"), " x");
        assert_eq!(quote_text_of("> a\r\n> b"), "a\nb");
        assert_eq!(quote_text_of("> a\r> b"), "a\nb");
        // Only one space or tab after `>` is stripped.
        assert_eq!(quote_text_of(">  two"), " two");
        // Lines without a marker survive untouched after normalization.
        assert_eq!(quote_text_of("> a\nplain"), "a\nplain");
    }

    #[test]
    fn multibyte_content_offsets() {
        let text = "> héllo\n> 世界";
        let found = message_quote_ranges(text);
        assert_eq!(found.len(), 1);
        assert_eq!(&text[found[0].start..found[0].end], text);
        assert_eq!(quote_text_of(text), "héllo\n世界");
    }
}
