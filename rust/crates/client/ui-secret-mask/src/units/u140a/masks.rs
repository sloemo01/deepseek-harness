//! Display forms of credential ranges. Every mark replaces one hidden code
//! point; line breaks stay in place.
//!
//! Ported from `packages/client/ui-secret-mask/src/client/credential-masks.ts`.
//! The TypeScript class owns shared 4096-mark strings so one slice can serve a
//! whole mask; the port allocates the repeated marks instead, which is the
//! same externally visible output. The TypeScript `lines`/`range` split is a
//! performance-only distinction with identical output, so the port keeps one
//! implementation.

use super::formats::{ADDRESS, KEY_BLOCK, PREFIXED};

/// Character that replaces each hidden credential character in `masked`.
pub const MASK: char = '*';
/// Leading characters of a prefixed key left readable: the provider prefix and little else.
pub const VISIBLE_PREFIX: usize = 8;

fn marks(count: usize) -> String {
    MASK.to_string().repeat(count)
}

/// `text[start, end)` with every character except line breaks replaced; a
/// surrogate pair is one character in the TypeScript original, which a Rust
/// `char` matches exactly (a scalar value is one code point).
fn range_mask(text: &str, start: usize, end: usize) -> String {
    let mut masked = String::new();
    let mut count = 0;
    for ch in text[start..end].chars() {
        if ch == '\n' || ch == '\r' {
            masked.push_str(&marks(count));
            masked.push(ch);
            count = 0;
            continue;
        }
        count += 1;
    }
    masked + &marks(count)
}

/// Keep the `BEGIN` line, the `END` line when present, and every line break; a
/// block written on one line is masked whole.
fn key_block_mask(text: &str, start: usize, end: usize) -> String {
    let bytes = text.as_bytes();
    let mut body_start = start;
    for index in start..end {
        if bytes[index] == b'\n' {
            body_start = index + 1;
            break;
        }
    }
    let mut body_end = end;
    const END_PREFIX: &str = "-----END";
    // The backward scan starts at `end - '\n-----END'.len()`, so a match's
    // newline and its END text both fit inside the range — exactly the
    // TypeScript loop bound.
    let scan_len = 1 + END_PREFIX.len();
    if end >= scan_len {
        let mut index = end - scan_len;
        loop {
            if index < body_start {
                break;
            }
            if bytes[index] == b'\n' && text[index + 1..].starts_with(END_PREFIX) {
                body_end = index;
                break;
            }
            if index == 0 {
                break;
            }
            index -= 1;
        }
    }
    format!(
        "{}{}{}",
        &text[start..body_start],
        range_mask(text, body_start, body_end),
        &text[body_end..end]
    )
}

/// The display form of `text[start, end)`, whose earliest candidate has `kind`.
///
/// * `text` — the complete original text.
/// * `kind` — the literal kind of the range's earliest candidate.
/// * `plain` — the range holds only prefixed-format characters: ASCII without line breaks.
/// * `start`/`end` — byte offsets of the range. (The TypeScript original uses
///   UTF-16 code unit offsets; both describe the same logical spans.)
///
/// Returns the mask; line breaks stay in place, one mark per code point.
pub fn masked(text: &str, kind: u8, plain: bool, start: usize, end: usize) -> String {
    if kind == ADDRESS {
        return range_mask(text, start, end);
    }
    if kind == PREFIXED {
        let prefix = &text[start..start + VISIBLE_PREFIX];
        return format!(
            "{}{}",
            prefix,
            if plain {
                marks(end - start - VISIBLE_PREFIX)
            } else {
                range_mask(text, start + VISIBLE_PREFIX, end)
            }
        );
    }
    debug_assert_eq!(kind, KEY_BLOCK);
    key_block_mask(text, start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stars(count: usize) -> String {
        "*".repeat(count)
    }

    #[test]
    fn prefixed_keys_keep_eight_readable_characters() {
        let key = format!("sk-{}", "0123456789abcdef".repeat(2));
        assert_eq!(
            masked(&key, PREFIXED, true, 0, key.len()),
            format!("{}{}", &key[..8], stars(27))
        );
    }

    #[test]
    fn address_passwords_are_masked_completely() {
        assert_eq!(masked("p4ss-W0rd", ADDRESS, false, 0, 9), stars(9));
    }

    #[test]
    fn one_mark_per_code_point_across_line_breaks() {
        let text = "a🐋\r\nb";
        assert_eq!(masked(text, ADDRESS, false, 0, text.len()), "**\r\n*");
    }

    #[test]
    fn key_block_keeps_boundary_lines_and_breaks() {
        let block = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk\nAAAAB3NzaC1yc2E=\n-----END OPENSSH PRIVATE KEY-----";
        let begin = "-----BEGIN OPENSSH PRIVATE KEY-----";
        let end = "-----END OPENSSH PRIVATE KEY-----";
        assert_eq!(
            masked(block, KEY_BLOCK, false, 0, block.len()),
            format!("{}\n{}\n{}\n{}", begin, stars(15), stars(16), end)
        );
    }

    #[test]
    fn key_block_with_crlf_keeps_carriage_returns() {
        let block = "-----BEGIN PRIVATE KEY-----\r\nMIIEvQIBADANBgkq\r\n-----END PRIVATE KEY-----";
        let begin = "-----BEGIN PRIVATE KEY-----";
        let end = "-----END PRIVATE KEY-----";
        assert_eq!(
            masked(block, KEY_BLOCK, false, 0, block.len()),
            format!("{}\r\n{}\r\n{}", begin, stars(16), end)
        );
    }

    #[test]
    fn one_line_key_block_is_masked_whole() {
        let block = "-----BEGIN PRIVATE KEY-----MIIEvQIBADANBgkq-----END PRIVATE KEY-----";
        assert_eq!(
            masked(block, KEY_BLOCK, false, 0, block.len()),
            stars(block.len())
        );
    }

    #[test]
    fn key_block_cut_off_before_the_last_line() {
        let begin = "-----BEGIN RSA PRIVATE KEY-----";
        let text = format!("{}\nMIIEowIBAAKCAQEA", begin);
        assert_eq!(
            masked(&text, KEY_BLOCK, false, 0, text.len()),
            format!("{}\n{}", begin, stars(16))
        );
    }

    #[test]
    fn empty_body_key_block_masks_the_end_line() {
        // No newline inside the body precedes the END line, so it is not a line to keep.
        let block = "-----BEGIN PRIVATE KEY-----\n-----END PRIVATE KEY-----";
        let begin = "-----BEGIN PRIVATE KEY-----";
        assert_eq!(
            masked(block, KEY_BLOCK, false, 0, block.len()),
            format!("{}\n{}", begin, stars("-----END PRIVATE KEY-----".len()))
        );
    }

    #[test]
    fn non_plain_prefixed_ranges_keep_line_breaks() {
        let key = format!("sk-{}", "0123456789abcdef0123");
        let block = "-----BEGIN RSA PRIVATE KEY-----\r\nMIIE\r\n-----END RSA PRIVATE KEY-----";
        let text = format!("{}{}", key, block);
        let tail: String = text[8..]
            .split("\r\n")
            .map(|line| stars(line.chars().count()))
            .collect::<Vec<_>>()
            .join("\r\n");
        assert_eq!(
            masked(&text, PREFIXED, false, 0, text.len()),
            format!("{}{}", &text[..8], tail)
        );
    }
}
