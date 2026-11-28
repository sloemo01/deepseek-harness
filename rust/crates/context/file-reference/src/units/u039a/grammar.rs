//! Browser-safe `@file` token grammar shared by terminal and web clients.
//!
//! Rust port of `packages/context/file-reference/src/grammar.ts`. The
//! JavaScript regexes `(?:^|\s)(@"([^"]*))$` and `(?:^|\s)(@([^\s]*))$` are
//! reproduced with equivalent boundary scanning over the text before the
//! cursor; `\s` with the `u` flag corresponds to Unicode whitespace, matching
//! [`char::is_whitespace`].

use super::types::{ActiveAtToken, FileReferenceCandidate, FileReferenceKind};

/// Extract an `@path` or `@"path with spaces` token at the cursor. An `@`
/// inside another token, such as an email address, is not a completion
/// trigger.
pub fn active_at_token(line: &str, cursor_col: usize) -> Option<ActiveAtToken> {
    let before_cursor: String = line.chars().take(cursor_col).collect();
    if let Some(token) = scan_quoted(&before_cursor) {
        return Some(token);
    }
    scan_plain(&before_cursor)
}

/// Leftmost match of `(?:^|\s)(@"([^"]*))$`: after the last `"` in the text,
/// the first `@"` at a token boundary opens a quote that runs to the cursor.
fn scan_quoted(before_cursor: &str) -> Option<ActiveAtToken> {
    // Leftmost regex semantics: scan `@"` openings at token boundaries in
    // order; the first opening whose tail to the cursor holds no `"` matches.
    for (absolute, ch) in before_cursor.char_indices() {
        if ch != '@' {
            continue;
        }
        let at_boundary = absolute == 0
            || before_cursor[..absolute]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        if !at_boundary {
            continue;
        }
        let rest = &before_cursor[absolute..];
        if let Some(query) = rest.strip_prefix("@\"") {
            if !query.contains('"') {
                return Some(ActiveAtToken {
                    prefix: rest.to_string(),
                    query: query.to_string(),
                    quoted: true,
                });
            }
        }
    }
    None
}

/// Match of `(?:^|\s)(@([^\s]*))$`: only the region after the last whitespace
/// can reach the end without whitespace, and `@` must lead that region.
fn scan_plain(before_cursor: &str) -> Option<ActiveAtToken> {
    let token_start = before_cursor
        .char_indices()
        .filter(|(_, ch)| char::is_whitespace(*ch))
        .map(|(index, ch)| index + ch.len_utf8())
        .last()
        .unwrap_or(0);
    let rest = &before_cursor[token_start..];
    let query = rest.strip_prefix('@')?;
    if query.contains(char::is_whitespace) {
        return None;
    }
    Some(ActiveAtToken {
        prefix: rest.to_string(),
        query: query.to_string(),
        quoted: false,
    })
}

/// Whether a character is in `[\u0000-\u001f\u007f-\u009f"]`.
fn is_unrepresentable(ch: char) -> bool {
    matches!(ch, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '"')
}

/// Format a selected path as prompt text. Whitespace uses the quoted
/// `@"path"` grammar; a quoted directory keeps that quote open after its
/// trailing slash so completion can descend another level.
///
/// Returns `None` for a path the editor grammar cannot represent safely.
pub fn format_file_mention(
    candidate: &FileReferenceCandidate,
    preserve_quote: bool,
) -> Option<String> {
    let path = match candidate.kind {
        FileReferenceKind::Directory => format!("{}/", candidate.path),
        FileReferenceKind::File => candidate.path.clone(),
    };
    if path.chars().any(is_unrepresentable) {
        return None;
    }
    let quoted = preserve_quote || path.chars().any(char::is_whitespace);
    if !quoted {
        return Some(format!("@{path}"));
    }
    match candidate.kind {
        FileReferenceKind::Directory => Some(format!("@\"{path}")),
        FileReferenceKind::File => Some(format!("@\"{path}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(line: &str) -> Option<ActiveAtToken> {
        active_at_token(line, line.chars().count())
    }

    #[test]
    fn plain_token_at_end() {
        let found = token("hello @src/ma").expect("token");
        assert_eq!(found.prefix, "@src/ma");
        assert_eq!(found.query, "src/ma");
        assert!(!found.quoted);
    }

    #[test]
    fn quoted_token_with_spaces() {
        let found = token("hello @\"my docs/fi").expect("token");
        assert_eq!(found.prefix, "@\"my docs/fi");
        assert_eq!(found.query, "my docs/fi");
        assert!(found.quoted);
    }

    #[test]
    fn email_is_not_a_trigger() {
        assert!(token("mail user@example").is_none());
    }

    #[test]
    fn closed_quote_is_not_active() {
        assert!(token("open @\"done\" now").is_none());
    }

    #[test]
    fn mention_formatting() {
        let file = FileReferenceCandidate {
            path: "a b.txt".to_string(),
            kind: FileReferenceKind::File,
        };
        assert_eq!(
            format_file_mention(&file, false).as_deref(),
            Some("@\"a b.txt\"")
        );
        let dir = FileReferenceCandidate {
            path: "plain".to_string(),
            kind: FileReferenceKind::Directory,
        };
        assert_eq!(format_file_mention(&dir, false).as_deref(), Some("@plain/"));
        assert_eq!(
            format_file_mention(&dir, true).as_deref(),
            Some("@\"plain/")
        );
        let bad = FileReferenceCandidate {
            path: "bad\u{7}".to_string(),
            kind: FileReferenceKind::File,
        };
        assert!(format_file_mention(&bad, false).is_none());
    }

    #[test]
    fn cursor_column_limits_scan() {
        assert!(active_at_token("@abc @def", 4).is_some_and(|t| t.query == "abc"));
    }
}
