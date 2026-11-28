//! Title text normalization and UTF-8-safe truncation.
//!
//! Rust port of `packages/session/session-title/src/normalize.ts`. The
//! JavaScript regex passes are reproduced byte-for-byte in output semantics:
//! OSC sequences (including unterminated tails), CSI sequences, remaining
//! two-byte ESC sequences, non-whitespace C0/C1 controls, directional and
//! invisible controls, then whitespace collapse and trim.

/// Reject an invalid public text limit.
fn assert_positive_integer(name: &str, value: usize) {
    if value == 0 {
        panic!("{name} must be a positive integer");
    }
}

/// Whether the character is a non-whitespace C0/C1 control per
/// `[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F]`.
fn is_control_character(ch: char) -> bool {
    matches!(ch, '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}')
}

/// Directional and invisible controls per
/// `[\u200B\u200E\u200F\u202A-\u202E\u2060-\u2064\u2066-\u206F\uFEFF]`.
fn is_directional_control(ch: char) -> bool {
    matches!(ch,
        '\u{200b}' | '\u{200e}' | '\u{200f}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206f}'
        | '\u{feff}'
    )
}

/// Strip one escape-sequence class starting at `input[start]`; returns the
/// end index of the sequence when one matches.
fn scan_osc(input: &str, start: usize) -> Option<usize> {
    // (?:\u001B\]|\u009D)(?:(?!\u0007|\u001B\\)[\s\S])*(?:\u0007|\u001B\\|$)
    let rest = &input[start..];
    let body_start = if rest.starts_with('\u{1b}') && rest[1..].starts_with(']') {
        start + 2
    } else if rest.starts_with('\u{9d}') {
        start + '\u{9d}'.len_utf8()
    } else {
        return None;
    };
    let bytes = input.as_bytes();
    let mut index = body_start;
    while index < input.len() {
        // BEL terminates.
        if bytes[index] == 0x07 {
            return Some(index + 1);
        }
        // ESC \ terminates.
        if bytes[index] == 0x1b && index + 1 < input.len() && bytes[index + 1] == b'\\' {
            return Some(index + 2);
        }
        // Otherwise consume one char; the negative lookahead only excludes
        // the two terminators, already handled above.
        let ch = input[index..].chars().next()?;
        index += ch.len_utf8();
    }
    // Unterminated tail consumes to end.
    Some(input.len())
}

fn scan_csi(input: &str, start: usize) -> Option<usize> {
    // (?:\u001B\[|\u009B)[0-?]*[ -/]*[@-~]
    let rest = &input[start..];
    let mut index = if rest.starts_with('\u{1b}') && rest[1..].starts_with('[') {
        start + 2
    } else if rest.starts_with('\u{9b}') {
        start + '\u{9b}'.len_utf8()
    } else {
        return None;
    };
    let bytes = input.as_bytes();
    while index < input.len() && (0x30..=0x3f).contains(&bytes[index]) {
        index += 1;
    }
    while index < input.len() && (0x20..=0x2f).contains(&bytes[index]) {
        index += 1;
    }
    if index < input.len() && (0x40..=0x7e).contains(&bytes[index]) {
        return Some(index + 1);
    }
    // No final byte: the regex matches nothing at this start.
    None
}

fn scan_esc(input: &str, start: usize) -> Option<usize> {
    // \u001B[@-_]
    let bytes = input.as_bytes();
    if bytes[start] != 0x1b || start + 1 >= input.len() {
        return None;
    }
    if (b'@'..=b'_').contains(&bytes[start + 1]) {
        // Careful: ESC [ and ESC ] are CSI/OSC openers handled first by the
        // replacement order, but as a standalone class ESC[ matches here too.
        Some(start + 2)
    } else {
        None
    }
}

/// Remove controls and produce one trimmed, whitespace-normalized line.
fn clean_title_text(input: &str) -> String {
    // Single pass applying OSC, then CSI, then ESC at each position, mirroring
    // the ordered global replacements of the TypeScript implementation.
    let mut output = String::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input.as_bytes()[index] == 0x1b
            || input[index..].starts_with('\u{9d}')
            || input[index..].starts_with('\u{9b}')
        {
            if let Some(end) = scan_osc(input, index) {
                index = end;
                continue;
            }
            if let Some(end) = scan_csi(input, index) {
                index = end;
                continue;
            }
            if let Some(end) = scan_esc(input, index) {
                index = end;
                continue;
            }
        }
        let ch = input[index..]
            .chars()
            .next()
            .expect("in-bounds char boundary");
        index += ch.len_utf8();
        if is_control_character(ch) || is_directional_control(ch) {
            continue;
        }
        output.push(ch);
    }
    // \s+ collapse to single spaces, then trim.
    let mut collapsed = String::with_capacity(output.len());
    let mut in_whitespace = false;
    for ch in output.trim().chars() {
        if ch.is_whitespace() {
            if !in_whitespace {
                collapsed.push(' ');
                in_whitespace = true;
            }
        } else {
            collapsed.push(ch);
            in_whitespace = false;
        }
    }
    collapsed.trim().to_string()
}

fn utf8_len(ch: char) -> usize {
    ch.len_utf8()
}

/// Truncate a string to a UTF-8 byte budget without splitting a Unicode
/// code point. Returns the longest leading code-point prefix within budget.
pub fn truncate_title_utf8(input: &str, max_bytes: usize) -> String {
    assert_positive_integer("maxBytes", max_bytes);
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut used = 0;
    let mut output = String::new();
    for character in input.chars() {
        let bytes = utf8_len(character);
        if used + bytes > max_bytes {
            break;
        }
        output.push(character);
        used += bytes;
    }
    output
}

/// Normalize one accepted session title and enforce its UTF-8 byte budget.
/// Returns a terminal-safe one-line title, possibly empty after sanitization.
pub fn normalize_session_title(input: &str, max_bytes: usize) -> String {
    truncate_title_utf8(&clean_title_text(input), max_bytes)
        .trim_end()
        .to_string()
}

/// Derive the deterministic first-prompt fallback: the normalized leading
/// words within both limits.
pub fn fallback_session_title(input: &str, max_words: usize, max_bytes: usize) -> String {
    assert_positive_integer("maxWords", max_words);
    let cleaned = clean_title_text(input);
    let words: Vec<&str> = cleaned
        .split(' ')
        .filter(|word| !word.is_empty())
        .take(max_words)
        .collect();
    truncate_title_utf8(&words.join(" "), max_bytes)
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_and_controls() {
        assert_eq!(
            normalize_session_title("\u{1b}[31mRed\u{1b}[0m Title", 1024),
            "Red Title"
        );
        assert_eq!(normalize_session_title("a\u{7}b", 1024), "ab");
        assert_eq!(
            normalize_session_title("  spaced   out  ", 1024),
            "spaced out"
        );
        assert_eq!(
            normalize_session_title("\u{1b}]0;window title\u{7}real", 1024),
            "real"
        );
        assert_eq!(normalize_session_title("\u{1b}]8;;link", 1024), "");
    }

    #[test]
    fn utf8_budget_never_splits_codepoints() {
        let title = "aé漢";
        assert_eq!(truncate_title_utf8(title, 1), "a");
        assert_eq!(truncate_title_utf8(title, 2), "a");
        assert_eq!(truncate_title_utf8(title, 3), "aé");
        assert_eq!(truncate_title_utf8(title, 5), "aé");
        assert_eq!(truncate_title_utf8(title, 6), "aé漢");
    }

    #[test]
    fn fallback_takes_leading_words() {
        assert_eq!(
            fallback_session_title("one two three four", 2, 1024),
            "one two"
        );
        assert_eq!(fallback_session_title("one two three", 5, 4), "one");
    }
}
