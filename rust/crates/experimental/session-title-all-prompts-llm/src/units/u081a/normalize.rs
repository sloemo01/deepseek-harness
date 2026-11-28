//! Cross-lane facade: UTF-8-safe session-title normalization.
//!
//! This module mirrors `normalizeSessionTitle` / `truncateTitleUtf8` /
//! `cleanTitleText` from `packages/session/session-title/src/normalize.ts`
//! (owned by migration unit `u037c` of crate `dsh-session-session-title`,
//! still a placeholder at the time of writing). It exists so this unit can
//! reproduce the exact sanitization behavior of the TypeScript oracle; the
//! integrator should replace these functions with the real cross-crate
//! dependency once `u037c` lands. Behavior, regexes, and error strings are
//! ported verbatim.

/// Maximum byte budget used by this provider when normalizing model output,
/// mirroring `Number.MAX_SAFE_INTEGER` in the oracle: effectively unlimited.
pub const MAX_SAFE_INTEGER_BYTES: usize = 9_007_199_254_740_991;

fn is_control_character(c: char) -> bool {
    // [\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F]
    matches!(c as u32,
        0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F..=0x9F)
}

fn is_directional_control(c: char) -> bool {
    // [\u200B\u200E\u200F\u202A-\u202E\u2060-\u2064\u2066-\u206F\uFEFF]
    matches!(c as u32,
        0x200B | 0x200E | 0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF)
}

const ESC: char = '\u{1B}';

/// Remove one OSC sequence starting at `chars[start]`, returning the index
/// after the sequence, or `None` when `chars[start]` does not open one.
/// Mirrors `/(?:\u001B\]|\u009D)(?:(?!\u0007|\u001B\\)[\s\S])*(?:\u0007|\u001B\\|$)/u`:
/// the body stops before the terminator, and an unterminated tail consumes
/// the rest of the input.
fn strip_osc(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let opens = (chars[i] == ESC && chars.get(i + 1) == Some(&']')) || chars[i] == '\u{9D}';
        if !opens {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += if chars[i] == '\u{9D}' { 1 } else { 2 };
        // Consume the body until BEL, ESC \, or end of input. The tempered
        // body also stops before any terminator prefix; because a lone ESC
        // not followed by '\\' cannot start a terminator, it remains body.
        while i < chars.len() {
            if chars[i] == '\u{7}' {
                i += 1;
                break;
            }
            if chars[i] == ESC && chars.get(i + 1) == Some(&'\\') {
                i += 2;
                break;
            }
            i += 1;
        }
    }
    out
}

/// Remove CSI sequences, mirroring `/(?:\u001B\[|\u009B)[0-?]*[ -/]*[@-~]/u`.
fn strip_csi(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let opens = (chars[i] == ESC && chars.get(i + 1) == Some(&'[')) || chars[i] == '\u{9B}';
        if !opens {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut j = i + if chars[i] == '\u{9B}' { 1 } else { 2 };
        // [0-?]* — parameter bytes 0x30-0x3F.
        while let Some(&c) = chars.get(j) {
            if matches!(c as u32, 0x30..=0x3F) {
                j += 1;
            } else {
                break;
            }
        }
        // [ -/]* — intermediate bytes 0x20-0x2F.
        while let Some(&c) = chars.get(j) {
            if matches!(c as u32, 0x20..=0x2F) {
                j += 1;
            } else {
                break;
            }
        }
        // [@-~] — final byte 0x40-0x7E; without it the sequence does not
        // match and the opener stays literal.
        if let Some(&c) = chars.get(j) {
            if matches!(c as u32, 0x40..=0x7E) {
                i = j + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Remove remaining two-byte ESC sequences, mirroring `/\u001B[@-_]/u`.
fn strip_esc(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ESC
            && let Some(&next) = chars.get(i + 1)
            && matches!(next as u32, 0x40..=0x5F)
        {
            i += 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Remove controls and produce one trimmed, whitespace-normalized line.
/// Exact port of `cleanTitleText` in the oracle: the strip order is
/// semantic because later passes see the output of earlier ones.
fn clean_title_text(input: &str) -> String {
    let no_osc = strip_osc(input);
    let no_csi = strip_csi(&no_osc);
    let no_esc = strip_esc(&no_csi);
    let no_control: String = no_esc
        .chars()
        .filter(|&c| !is_control_character(c))
        .collect();
    let no_directional: String = no_control
        .chars()
        .filter(|&c| !is_directional_control(c))
        .collect();
    // /\s+/gu -> ' ' then trim(). JavaScript unicode \s and Rust
    // char::is_whitespace both follow the White_Space property.
    let mut collapsed = String::with_capacity(no_directional.len());
    let mut in_whitespace = false;
    for c in no_directional.chars() {
        if c.is_whitespace() {
            in_whitespace = true;
        } else {
            if in_whitespace && !collapsed.is_empty() {
                collapsed.push(' ');
            }
            collapsed.push(c);
            in_whitespace = false;
        }
    }
    collapsed
}

/// Truncate a string to a UTF-8 byte budget without splitting a Unicode
/// code point. Exact port of `truncateTitleUtf8` in the oracle.
pub fn truncate_title_utf8(input: &str, max_bytes: usize) -> String {
    assert!(max_bytes > 0, "maxBytes must be a positive integer");
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut used = 0;
    let mut output = String::new();
    for character in input.chars() {
        let bytes = character.len_utf8();
        if used + bytes > max_bytes {
            break;
        }
        output.push(character);
        used += bytes;
    }
    output
}

/// Normalize one accepted session title and enforce its UTF-8 byte budget.
/// Exact port of `normalizeSessionTitle` in the oracle.
pub fn normalize_session_title(input: &str, max_bytes: usize) -> String {
    let truncated = truncate_title_utf8(&clean_title_text(input), max_bytes);
    truncated.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_and_collapses_whitespace() {
        assert_eq!(
            normalize_session_title("\u{1B}[31mRed\u{1B}[0m  title\nhere", 1024),
            "Red title here"
        );
    }

    #[test]
    fn strips_osc_sequence() {
        assert_eq!(
            normalize_session_title("\u{1B}]0;window title\u{7}real", 1024),
            "real"
        );
        assert_eq!(
            normalize_session_title("\u{1B}]8;;x\u{1B}\\link", 1024),
            "link"
        );
    }

    #[test]
    fn removes_directional_and_control_chars() {
        assert_eq!(normalize_session_title("a\u{202E}b\u{0}c", 1024), "abc");
    }

    #[test]
    fn truncates_without_splitting_codepoints() {
        // 'é' is two UTF-8 bytes; a budget of 4 keeps "ab" plus nothing.
        assert_eq!(normalize_session_title("abécd", 3), "ab");
        assert_eq!(normalize_session_title("abécd", 4), "abé");
    }

    #[test]
    fn trim_end_after_truncation() {
        assert_eq!(normalize_session_title("abc   ", 4), "abc");
    }
}
