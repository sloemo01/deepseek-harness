//! Prefix-pruned, linear credential scanning that allocates nothing until it
//! returns a node.
//!
//! Ported from `packages/client/ui-secret-mask/src/client/credential-scanner.ts`.
//!
//! The TypeScript original scans with a sticky literal-only regex and memoizes
//! run ends, digits, and key-block ends per text as a performance measure; the
//! memo never changes results. This port scans bytes directly — every matched
//! literal and every class-relevant character is ASCII, and ASCII bytes never
//! occur inside a multi-byte UTF-8 sequence, so byte comparisons are exact —
//! and re-measures runs instead of memoizing them. Offsets are byte offsets
//! into the Rust string; the TypeScript original uses UTF-16 code units, and
//! both describe the same logical spans.

use super::formats::{
    ADDRESS, ALNUM, ALNUM_DASH, BOUNDED, GOOGLE, KEY, KEY_BLOCK, LABEL, LOWER, PASSWORD, PREFIXED,
    RUN, SCHEME, SK, UPPER_ALNUM, USER, WORD,
};
use super::masks;
use super::tables::{FormatTables, format_tables};

/// One recognized credential range: byte offsets into the queried text plus
/// the display form of the range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretNode {
    pub start: usize,
    pub end: usize,
    /// Display form of the original range; line breaks stay in place.
    pub masked: String,
}

/// `\s` above ASCII.
fn is_wide_space(code: u32) -> bool {
    code == 0xa0
        || code == 0x1680
        || (0x2000..=0x200a).contains(&code)
        || code == 0x2028
        || code == 0x2029
        || code == 0x202f
        || code == 0x205f
        || code == 0x3000
        || code == 0xfeff
}

/// One matcher's scanning state. The TypeScript scanner memoizes the last
/// queried text; queries are synchronous and never re-enter. The port is
/// stateless across queries because it does not memoize.
pub struct CredentialScanner {
    tables: &'static FormatTables,
}

impl Default for CredentialScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl CredentialScanner {
    pub fn new() -> Self {
        Self::with_tables(format_tables())
    }

    pub fn with_tables(tables: &'static FormatTables) -> Self {
        Self { tables }
    }

    /// The nearest credential at or after `from`. Overlapping candidates of
    /// any format join the earliest one and take its mask, so no credential is
    /// drawn half masked. Candidates arrive in start order; an address
    /// password waits until the scan passes its start, and no other `://` can
    /// occur before then, because a user name and a password exclude `/`. A
    /// password that starts inside a range also ends inside it: the range
    /// holds the `:` before the password, so it is a key block, whose `END`
    /// line has spaces, or one that runs to the end of the text.
    pub fn match_at(&self, text: &str, from: usize) -> Option<SecretNode> {
        let length = text.len() as isize;
        let mut start: isize = -1;
        let mut end: isize = -1;
        let mut kind = PREFIXED;
        let mut plain = true;
        let mut deferred = self.address_before(text, from);
        let mut position = from;
        while let Some(literal_end) = self.next_literal_end(text, position) {
            let literal = self.literal_ending_at(text, literal_end);
            let at = literal_end - self.tables.literal_length[literal];
            position = literal_end - self.tables.literal_overlap[literal];
            if let Some((deferred_start, deferred_end)) = deferred {
                if deferred_start <= at {
                    if start < 0 {
                        start = deferred_start as isize;
                        end = deferred_end as isize;
                        kind = ADDRESS;
                    } else if deferred_start as isize >= end {
                        break;
                    }
                    deferred = None;
                }
            }
            // A candidate starts at or after its literal, so none past the
            // range reaches it; nothing extends a range to the end.
            if start >= 0 && (at as isize >= end || end == length) {
                break;
            }
            let literal_kind = self.tables.literal_kind[literal];
            if literal_kind == ADDRESS {
                deferred = self.address_password(text, at);
                continue;
            }
            let candidate_end = if literal_kind == KEY_BLOCK {
                self.key_block_end(text, at)
            } else {
                self.prefixed_end(text, literal, at)
            };
            if candidate_end < 0 {
                continue;
            }
            if start < 0 {
                start = at as isize;
                end = candidate_end;
                kind = literal_kind;
                plain = literal_kind == PREFIXED;
            } else if candidate_end > end {
                end = candidate_end;
                if literal_kind != PREFIXED {
                    plain = false;
                }
            }
        }
        if start < 0
            && let Some((deferred_start, deferred_end)) = deferred
        {
            start = deferred_start as isize;
            end = deferred_end as isize;
            kind = ADDRESS;
        }
        if start < 0 {
            return None;
        }
        let (start, end) = (start as usize, end as usize);
        Some(SecretNode {
            start,
            end,
            masked: masks::masked(text, kind, plain, start, end),
        })
    }

    /// End of the next literal occurrence at or after `from`, or none. At any
    /// position at most one literal can match (no literal is a prefix of
    /// another), so scanning positions in order is the alternation's semantics.
    fn next_literal_end(&self, text: &str, from: usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let mut index = from;
        while index < bytes.len() {
            let byte = bytes[index];
            if byte < 128 {
                for &literal in &self.tables.by_first_byte[byte as usize] {
                    if bytes[index..].starts_with(self.tables.literals[literal].as_bytes()) {
                        return Some(index + self.tables.literal_length[literal]);
                    }
                }
            }
            index += 1;
        }
        None
    }

    /// `\w` at `index`; out of range is not a word character. Non-ASCII bytes
    /// are never word characters, exactly like non-ASCII code units.
    fn is_word_at(&self, text: &str, index: isize) -> bool {
        if index < 0 || index as usize >= text.len() {
            return false;
        }
        let code = text.as_bytes()[index as usize];
        code < 128 && (self.tables.classes[code as usize] & WORD) != 0
    }

    /// `[^\s/:@?#]` for one char; non-ASCII chars qualify unless they are wide spaces.
    fn is_user_char(&self, ch: char) -> bool {
        if (ch as u32) < 128 {
            (self.tables.classes[ch as usize] & USER) != 0
        } else {
            !is_wide_space(ch as u32)
        }
    }

    /// `[^\s/@?#]` for one char.
    fn is_password_char(&self, ch: char) -> bool {
        if (ch as u32) < 128 {
            (self.tables.classes[ch as usize] & PASSWORD) != 0
        } else {
            !is_wide_space(ch as u32)
        }
    }

    /// Whether the byte at `index` belongs to a user-name character. For a
    /// multi-byte char every byte decodes back to the same char.
    fn is_user_at(&self, text: &str, index: usize) -> bool {
        match char_containing(text, index) {
            Some(ch) => self.is_user_char(ch),
            None => false,
        }
    }

    /// Index of the literal the prefix scan matched ending at `end`; one
    /// literal sharing the ending matches, so the last needs no check.
    fn literal_ending_at(&self, text: &str, end: usize) -> usize {
        let bytes = text.as_bytes();
        let key = bytes[end - 2] as usize * 128 + bytes[end - 1] as usize;
        let literal = self.tables.ending[key];
        if literal > 0 {
            return literal as usize - 1;
        }
        let shared = self.tables.shared_endings[key]
            .as_ref()
            .expect("shared endings for a matched literal");
        let mut index = 0;
        while index + 1 < shared.len() {
            let candidate = shared[index];
            let length = self.tables.literal_length[candidate];
            // `startsWith` with a negative position reads from zero, exactly
            // like the TypeScript original; the byte comparison needs no char
            // boundary because the literals are ASCII.
            let start = end.saturating_sub(length);
            if starts_with_at(text, start, self.tables.literals[candidate]) {
                break;
            }
            index += 1;
        }
        shared[index]
    }

    /// End of the `[A-Za-z0-9_-]*` run at `start`.
    fn key_run_end(&self, text: &str, start: usize) -> usize {
        self.class_run_end(text, start, KEY)
    }

    /// End of the longest run of `class` (ASCII table bit) at `start`.
    fn class_run_end(&self, text: &str, start: usize, class: u16) -> usize {
        let bytes = text.as_bytes();
        let mut end = start;
        while end < bytes.len() {
            let code = bytes[end];
            if code >= 128 || (self.tables.classes[code as usize] & class) == 0 {
                break;
            }
            end += 1;
        }
        end
    }

    /// End of the user-name or password run at `start`; these classes admit
    /// non-ASCII chars other than wide spaces. A multi-byte char is consumed
    /// whole; a query offset inside one behaves as if it started at the char,
    /// the closest representable analogue of the TypeScript UTF-16 semantics.
    fn char_run_end(&self, text: &str, start: usize, user: bool) -> usize {
        let bytes = text.as_bytes();
        let mut end = start;
        while end < bytes.len() {
            let byte = bytes[end];
            if byte < 128 {
                let member = if user {
                    (self.tables.classes[byte as usize] & USER) != 0
                } else {
                    (self.tables.classes[byte as usize] & PASSWORD) != 0
                };
                if !member {
                    break;
                }
                end += 1;
                continue;
            }
            let Some(ch) = char_containing(text, end) else {
                break;
            };
            let member = if user {
                self.is_user_char(ch)
            } else {
                self.is_password_char(ch)
            };
            if !member {
                break;
            }
            // Advance past the whole char: find its lead byte, then its length.
            let mut lead = end;
            while lead > 0 && (bytes[lead] & 0b1100_0000) == 0b1000_0000 {
                lead -= 1;
            }
            end = lead + ch.len_utf8();
        }
        end
    }

    /// Offset of the first ASCII digit at or after `start`, or the text length.
    fn next_digit(&self, text: &str, start: usize) -> usize {
        let bytes = text.as_bytes();
        let mut index = start;
        while index < bytes.len() {
            if bytes[index].is_ascii_digit() {
                return index;
            }
            index += 1;
        }
        bytes.len()
    }

    /// Offset after `[A-Z0-9 ]{0,40}PRIVATE KEY-----` at `start`, or -1; reads
    /// at most 52 characters.
    fn label_end(&self, text: &str, start: usize) -> isize {
        let bytes = text.as_bytes();
        let limit = bytes.len().min(start + 52);
        let mut index = start;
        while index < limit {
            let code = bytes[index];
            if code >= 128 || (self.tables.classes[code as usize] & LABEL) == 0 {
                break;
            }
            index += 1;
        }
        // "PRIVATE KEY" is label characters and the `-` after it is not, so
        // the run ends right after it.
        let tail = index as isize - "PRIVATE KEY".len() as isize;
        if index < start + 52
            && tail >= start as isize
            && text[tail as usize..].starts_with("PRIVATE KEY-----")
        {
            tail + "PRIVATE KEY-----".len() as isize
        } else {
            -1
        }
    }

    /// End of the `-----BEGIN [A-Z0-9 ]{0,40}PRIVATE KEY-----` block at `at`:
    /// after its first complete `END` line, or the end of the text; -1 for an
    /// invalid header.
    fn key_block_end(&self, text: &str, at: usize) -> isize {
        let header = self.label_end(text, at + "-----BEGIN ".len());
        if header < 0 {
            return -1;
        }
        let header = header as usize;
        let mut search = header;
        while let Some(line) = text[search..].find("-----END ").map(|found| found + search) {
            let end = self.label_end(text, line + "-----END ".len());
            if end >= 0 {
                return end;
            }
            search = line + 1;
        }
        text.len() as isize
    }

    /// Whether `\b[a-z][a-z0-9+.-]{1,15}` ends at `at`; reads at most 17
    /// characters back.
    fn scheme_before(&self, text: &str, at: usize) -> bool {
        let bytes = text.as_bytes();
        let mut start = at as isize - 1;
        while start >= 0 && start >= at as isize - 16 {
            let code = bytes[start as usize];
            let bits = if code < 128 {
                self.tables.classes[code as usize]
            } else {
                0
            };
            if (bits & SCHEME) == 0 {
                return false;
            }
            if (bits & LOWER) != 0 && at as isize - start >= 2 && !self.is_word_at(text, start - 1)
            {
                return true;
            }
            start -= 1;
        }
        false
    }

    /// The password in `\b[a-z][a-z0-9+.-]{1,15}://[^\s/:@?#]{0,256}:[^\s/@?#]+@`
    /// for the `://` at `at`; neither part crosses `?` or `#`, where the
    /// authority ends.
    ///
    /// Returns `(password start, password end)`, or none. The user-name length
    /// cap counts chars; the TypeScript original counts UTF-16 code units,
    /// which differs only for non-BMP user names at the boundary.
    fn address_password(&self, text: &str, at: usize) -> Option<(usize, usize)> {
        if !self.scheme_before(text, at) {
            return None;
        }
        let bytes = text.as_bytes();
        let user_start = at + "://".len();
        let user_end = self.char_run_end(text, user_start, true);
        if text[user_start..user_end].chars().count() > 256 {
            return None;
        }
        if bytes.get(user_end) != Some(&b':') {
            return None;
        }
        let start = user_end + 1;
        let end = self.char_run_end(text, start, false);
        if end == start || bytes.get(end) != Some(&b'@') {
            return None;
        }
        Some((start, end))
    }

    /// The address password at or after `from` whose `://` starts before
    /// `from`, as `address_password` returns it. The walk back over the user
    /// name runs only when a `:`, a password, and `@` follow.
    fn address_before(&self, text: &str, from: usize) -> Option<(usize, usize)> {
        let bytes = text.as_bytes();
        if from < 3 {
            return None;
        }
        // `from` inside the `://`.
        if starts_with_at(text, from - 1, "://") {
            return self.address_password(text, from - 1);
        }
        if starts_with_at(text, from - 2, "://") {
            return self.address_password(text, from - 2);
        }
        let mut index = from as isize - 1;
        let before = bytes[index as usize];
        let password_start;
        if before == b':' {
            // The password starts at `from`, right after the user name's `:`.
            password_start = from;
            index -= 1;
        } else if self.is_user_at(text, index as usize) {
            let user_end = self.char_run_end(text, from, true);
            if bytes.get(user_end) != Some(&b':') {
                return None;
            }
            password_start = user_end + 1;
        } else {
            return if starts_with_at(text, from - 3, "://") {
                self.address_password(text, from - 3)
            } else {
                None
            };
        }
        let password_end = self.char_run_end(text, password_start, false);
        if password_end == password_start || bytes.get(password_end) != Some(&b'@') {
            return None;
        }
        // A user name is at most 256 characters, followed by `:`.
        let lowest = password_start as isize - 258;
        while index >= lowest && index >= 0 && self.is_user_at(text, index as usize) {
            index -= 1;
        }
        if index >= 2 && starts_with_at(text, index as usize - 2, "://") {
            self.address_password(text, index as usize - 2)
        } else {
            None
        }
    }

    /// End of the prefixed credential whose literal starts at `at`, or -1.
    fn prefixed_end(&self, text: &str, literal: usize, at: usize) -> isize {
        if self.is_word_at(text, at as isize - 1) {
            return -1;
        }
        let start = at + self.tables.literal_length[literal];
        let shape = self.tables.literal_shape[literal];
        let min = self.tables.literal_min[literal];
        if shape == SK {
            // `(?=[A-Za-z0-9_-]{0,255}\d)[A-Za-z0-9_-]{20,}`: the next digit
            // rejects a digit-free `sk-` before any run is measured.
            let digit = self.next_digit(text, start);
            if digit - start > 255 {
                return -1;
            }
            let end = self.key_run_end(text, start);
            return if end - start >= min && digit < end {
                end as isize
            } else {
                -1
            };
        }
        let run = self.tables.literal_run[literal];
        let end = if run == KEY {
            self.key_run_end(text, start)
        } else {
            let class = match run {
                ALNUM => ALNUM,
                WORD => WORD,
                ALNUM_DASH => ALNUM_DASH,
                UPPER_ALNUM => UPPER_ALNUM,
                other => other,
            };
            self.class_run_end(text, start, class)
        };
        let length = end - start;
        if length < min {
            return -1;
        }
        if shape == RUN {
            return end as isize;
        }
        if shape == GOOGLE {
            return (start + min) as isize;
        }
        if shape == BOUNDED {
            return if length <= self.tables.literal_max[literal]
                && !self.is_word_at(text, end as isize)
            {
                end as isize
            } else {
                -1
            };
        }
        // `[A-Za-z0-9_-]{8,2048}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}` after `eyJ`.
        if length > self.tables.literal_max[literal] || !starts_with_at(text, end, ".eyJ") {
            return -1;
        }
        let payload_start = end + ".eyJ".len();
        let payload_end = self.key_run_end(text, payload_start);
        if payload_end - payload_start < min || text.as_bytes().get(payload_end) != Some(&b'.') {
            return -1;
        }
        let signature_end = self.key_run_end(text, payload_end + 1);
        if signature_end - (payload_end + 1) >= min {
            signature_end as isize
        } else {
            -1
        }
    }
}

/// `text` starts with the ASCII `pattern` at byte `pos`, without requiring a
/// char boundary (a query offset can land inside a multi-byte char; the
/// comparison is exact because ASCII bytes never occur inside one).
fn starts_with_at(text: &str, pos: usize, pattern: &str) -> bool {
    match text.as_bytes().get(pos..) {
        Some(rest) => rest.starts_with(pattern.as_bytes()),
        None => false,
    }
}

/// The char whose UTF-8 encoding contains byte `index`, or none when out of range.
fn char_containing(text: &str, index: usize) -> Option<char> {
    let bytes = text.as_bytes();
    if index >= bytes.len() {
        return None;
    }
    let byte = bytes[index];
    if byte < 128 {
        return Some(byte as char);
    }
    // Walk back over continuation bytes to the lead byte.
    let mut start = index;
    while start > 0 && (bytes[start] & 0b1100_0000) == 0b1000_0000 {
        start -= 1;
    }
    text[start..].chars().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(length: usize) -> String {
        "0123456789abcdef".repeat(8)[..length].to_string()
    }

    fn mixed(length: usize) -> String {
        "a1B2c3D4e5F6g7H8i9J0".repeat(8)[..length].to_string()
    }

    fn stars(count: usize) -> String {
        "*".repeat(count)
    }

    fn scan(text: &str) -> Vec<(usize, usize)> {
        let scanner = CredentialScanner::new();
        let mut nodes = Vec::new();
        let mut from = 0;
        while let Some(node) = scanner.match_at(text, from) {
            nodes.push((node.start, node.end));
            if node.end <= from {
                break;
            }
            from = node.end;
        }
        nodes
    }

    fn found(text: &str) -> Vec<String> {
        scan(text)
            .iter()
            .map(|&(s, e)| text[s..e].to_string())
            .collect()
    }

    fn masks_of(text: &str) -> Vec<String> {
        let scanner = CredentialScanner::new();
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(node) = scanner.match_at(text, from) {
            out.push(node.masked.clone());
            if node.end <= from {
                break;
            }
            from = node.end;
        }
        out
    }

    #[test]
    fn recognizes_formats_inside_a_sentence() {
        let samples = [
            format!("sk-{}", hex(32)),
            format!("sk-proj-{}", mixed(48)),
            format!("AIza{}", mixed(35)),
            format!("ghp_{}", mixed(36)),
            format!("github_pat_{}_{}", mixed(22), {
                let mut s = String::from("_");
                s.push_str(&mixed(59));
                s
            }),
            format!("glpat-{}", mixed(20)),
            format!("npm_{}", mixed(36)),
            format!("hf_{}", mixed(34)),
            format!("{}{}", "AK", "IAFEDCBA9876543210"),
            format!("{}{}", "AS", "IA0123456789ABCDEF"),
            format!("LTAI{}", mixed(20)),
            format!("AKID{}", mixed(32)),
            format!("xoxb-1234567890-{}", mixed(24)),
            format!("sk_live_{}", mixed(24)),
            format!("rk_test_{}", mixed(24)),
            format!("whsec_{}", mixed(32)),
            format!("eyJ{}.eyJ{}.{}", mixed(17), mixed(30), mixed(43)),
        ];
        for sample in samples {
            let text = format!("用 {} 试试", sample);
            assert_eq!(found(&text), vec![sample.clone()], "sample {sample}");
        }
    }

    #[test]
    fn leaves_non_credentials_alone() {
        for text in [
            "把密码改一下，token 用量也看看，password=hunter2",
            "sk-button-primary-large-rounded",
            "sk-12345",
            &format!("task-{}", hex(32)),
            &hex(40),
            "123e4567-e89b-12d3-a456-426614174000",
        ] {
            assert!(found(text).is_empty(), "text {text}");
        }
    }

    #[test]
    fn leaves_addresses_without_a_password_alone() {
        assert!(
            found("https://example.com:8080/a@b https://user@example.com/x git@github.com:o/r.git")
                .is_empty()
        );
        assert!(found("https://example.com:8443?email=alice@example.org https://example.com:8443#alice@example.org").is_empty());
    }

    #[test]
    fn key_mask_keeps_first_eight_characters() {
        let key = format!("sk-{}", hex(32));
        let text = format!("{}用这个", key);
        assert_eq!(masks_of(&text), vec![format!("{}{}", &key[..8], stars(27))]);
    }

    #[test]
    fn masks_only_the_password_of_an_address() {
        let text = "postgres://admin:p4ss-W0rd@db.internal:5432/app";
        assert_eq!(found(text), vec!["p4ss-W0rd"]);
        assert_eq!(masks_of(text), vec![stars(9)]);
    }

    #[test]
    fn key_as_user_name_and_password_mask_separately() {
        let key = format!("sk-{}", hex(32));
        let text = format!("https://{}:p4ss-W0rd@api.example.com/v1", key);
        assert_eq!(found(&text), vec![key.clone(), "p4ss-W0rd".to_string()]);
        assert_eq!(
            masks_of(&text),
            vec![format!("{}{}", &key[..8], stars(27)), stars(9)]
        );
    }

    #[test]
    fn one_mark_per_code_point_in_a_password() {
        // The TypeScript test adds a lone surrogate as a fourth code point; lone
        // surrogates cannot exist in a Rust string, so only valid scalar values
        // are exercised here — the emoji is one mark.
        assert_eq!(masks_of("postgres://u:p🙂x@db"), vec![stars(3)]);
    }

    #[test]
    fn key_in_user_name_ends_before_password_found_later() {
        let key = format!("sk-{}", hex(32));
        let token = format!("ghp_{}", mixed(36));
        let text = format!("https://{}:p4ss-W0rd@api.example.com {}", key, token);
        assert_eq!(found(&text), vec![key, "p4ss-W0rd".to_string(), token]);
    }

    #[test]
    fn masks_an_address_password_without_a_user_name() {
        assert_eq!(found("redis://:p4ss-W0rd@cache:6379/0"), vec!["p4ss-W0rd"]);
    }

    #[test]
    fn token_as_address_password_masks_completely() {
        let token = format!("ghp_{}", mixed(36));
        let text = format!(
            "git clone https://x-access-token:{}@github.com/o/r.git",
            token
        );
        assert_eq!(found(&text), vec![token.clone()]);
        assert_eq!(masks_of(&text), vec![stars(token.len())]);
    }

    #[test]
    fn overlapping_matches_join_the_earliest() {
        let slack = "xoxb-1234567890-";
        let key = format!("sk-abc_{}", mixed(20));
        let text = format!("{}{} 完", slack, key);
        let joined = format!("{}{}", slack, key);
        assert_eq!(found(&text), vec![joined.clone()]);
        assert_eq!(
            masks_of(&text),
            vec![format!("{}{}", &joined[..8], stars(joined.len() - 8))]
        );
    }

    #[test]
    fn key_block_mask_keeps_first_and_last_lines() {
        let begin = "-----BEGIN OPENSSH PRIVATE KEY-----";
        let end = "-----END OPENSSH PRIVATE KEY-----";
        let block = format!("{}\nb3BlbnNzaC1rZXk\nAAAAB3NzaC1yc2E=\n{}", begin, end);
        let text = format!("私钥在这\n{}\n帮我配一下", block);
        assert_eq!(found(&text), vec![block]);
        assert_eq!(
            masks_of(&text),
            vec![format!("{}\n{}\n{}\n{}", begin, stars(15), stars(16), end)]
        );
    }

    #[test]
    fn key_block_cut_off_before_the_end_line() {
        let begin = "-----BEGIN RSA PRIVATE KEY-----";
        let text = format!("{}\nMIIEowIBAAKCAQEA", begin);
        assert_eq!(found(&text), vec![text.clone()]);
        assert_eq!(masks_of(&text), vec![format!("{}\n{}", begin, stars(16))]);
    }

    #[test]
    fn key_block_found_when_first_dash_ends_a_key_prefix() {
        for prefix in ["sk-", "glpat-", "xoxb-"] {
            let block = format!(
                "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----"
            );
            let text = format!("x{}{}", &prefix[..prefix.len() - 1], block);
            assert_eq!(found(&text), vec![block], "prefix {prefix}");
        }
    }

    #[test]
    fn long_keys_mask_one_mark_per_character() {
        let key = format!("sk-{}{}", hex(16), "a".repeat(500));
        let text = format!("{} 完", key);
        assert_eq!(
            masks_of(&text),
            vec![format!("{}{}", &key[..8], stars(key.len() - 8))]
        );
    }

    #[test]
    fn key_block_starting_inside_a_key_joins() {
        let key = format!("sk-{}", hex(20));
        let block = "-----BEGIN RSA PRIVATE KEY-----\r\nMIIE\r\n-----END RSA PRIVATE KEY-----";
        let text = format!("{}{}", key, block);
        assert_eq!(found(&text), vec![text.clone()]);
        let tail: String = text[8..]
            .split("\r\n")
            .map(|line| stars(line.chars().count()))
            .collect::<Vec<_>>()
            .join("\r\n");
        assert_eq!(masks_of(&text), vec![format!("{}{}", &text[..8], tail)]);
    }

    #[test]
    fn key_block_body_marks_one_per_code_point() {
        // The TypeScript test mixes lone and paired surrogates for eight code
        // points; lone surrogates cannot exist in a Rust string, so the valid
        // scalar values here produce one mark each, the emoji included.
        let begin = "-----BEGIN PRIVATE KEY-----";
        let end = "-----END PRIVATE KEY-----";
        let text = format!("{}\na🙂bcx\n{}", begin, end);
        assert_eq!(
            masks_of(&text),
            vec![format!("{}\n{}\n{}", begin, stars(5), end)]
        );
    }

    #[test]
    fn one_line_key_blocks_mask_whole() {
        let block = "-----BEGIN PRIVATE KEY-----abcd-----END PRIVATE KEY-----";
        let text = format!("{} {} 完", block, block);
        assert_eq!(
            masks_of(&text),
            vec![stars(block.len()), stars(block.len())]
        );
    }

    #[test]
    fn address_inside_a_key_block_is_part_of_the_block() {
        let begin = "-----BEGIN PRIVATE KEY-----";
        let end = "-----END PRIVATE KEY-----";
        let key = format!("sk-{}", hex(32));
        let block = format!("{}\nhttps://u:p4ss@host\n{}\n{}", begin, key, end);
        let text = format!("{}\n用这个", block);
        assert_eq!(found(&text), vec![block]);
    }

    #[test]
    fn address_password_found_from_any_cursor_before_it() {
        for text in ["postgres://admin:p4ss@db", "redis://:p4ss@cache"] {
            let start = text.find("p4ss").unwrap();
            for from in 0..=start {
                let node = CredentialScanner::new().match_at(text, from);
                assert_eq!(
                    node,
                    Some(SecretNode {
                        start,
                        end: start + 4,
                        masked: stars(4)
                    }),
                    "text {text} from {from}"
                );
            }
            assert!(CredentialScanner::new().match_at(text, start + 1).is_none());
        }
    }

    #[test]
    fn jwt_shape() {
        let token = format!("eyJ{}.eyJ{}.{}", mixed(17), mixed(30), mixed(43));
        let text = format!("用 {} 试试", token);
        assert_eq!(found(&text), vec![token]);
    }

    /// Deterministic generator matching the TypeScript equivalence harness.
    struct Generator {
        state: i32,
    }

    impl Generator {
        fn next(&mut self) -> f64 {
            self.state = self.state.wrapping_add(0x6d2b79f5);
            let mut mixed = (self.state ^ (self.state >> 15)).wrapping_mul(1 | self.state);
            mixed = (mixed.wrapping_add((mixed ^ (mixed >> 7)).wrapping_mul(61 | mixed))) ^ mixed;
            ((mixed ^ (mixed >> 14)) as u32) as f64 / 4_294_967_296.0
        }
    }

    fn generated(count: usize, seed: i32, max_fragments: usize) -> Vec<String> {
        let fragments = [
            "sk-",
            "sk_live_",
            "rk_test_",
            "AIza",
            "ghp_",
            "ghs_",
            "github_pat_",
            "glpat-",
            "npm_",
            "hf_",
            "AKIA",
            "ASIA",
            "LTAI",
            "AKID",
            "xoxb-",
            "whsec_",
            "eyJ",
            ".",
            ".eyJ",
            "-----BEGIN ",
            "-----END ",
            " PRIVATE KEY-----",
            "PRIVATE KEY-----",
            "RSA ",
            "://",
            "https",
            "postgres",
            ":",
            "@",
            "/",
            "?",
            "#",
            " ",
            "\n",
            "\r\n",
            "\t",
            "-",
            "_",
            "+",
            "a",
            "Z",
            "0",
            "7",
            "abcdefgh",
            "ABCDEFGH",
            "01234567",
            "a1B2c3D4e5F6g7H8i9J0",
            "\u{7528}",
            "\u{ff1a}",
            "\u{1F642}",
        ];
        let mut random = Generator { state: seed };
        (0..count)
            .map(|_| {
                let length = 1 + (random.next() * max_fragments as f64).floor() as usize;
                (0..length)
                    .map(|_| {
                        let fragment =
                            fragments[(random.next() * fragments.len() as f64).floor() as usize];
                        if fragment.chars().count() <= 2 {
                            fragment.repeat(1 + (random.next() * 40.0).floor() as usize)
                        } else {
                            fragment.to_string()
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn generated_inputs_never_panic_and_produce_consistent_nodes() {
        // Mirrors the TypeScript oracle's generated corpus shape: panic-free
        // scanning at every query offset, in-range boundary-safe nodes, and
        // masked forms whose line breaks match the original range.
        let scanner = CredentialScanner::new();
        for text in generated(300, 5824, 60) {
            for end in [text.len()] {
                let _ = end;
            }
            let mut from = 0;
            while let Some(node) = scanner.match_at(&text, from) {
                assert!(node.start < node.end && node.end <= text.len());
                assert!(text.is_char_boundary(node.start) && text.is_char_boundary(node.end));
                let range = &text[node.start..node.end];
                // The mask keeps every line break of the original range.
                assert_eq!(
                    node.masked.chars().filter(|c| *c == '\n').count(),
                    range.chars().filter(|c| *c == '\n').count(),
                    "text {text:?}"
                );
                assert_eq!(
                    node.masked.chars().filter(|c| *c == '\r').count(),
                    range.chars().filter(|c| *c == '\r').count()
                );
                if node.end <= from {
                    break;
                }
                from = node.end;
            }
            // Queries from every byte offset are panic-free.
            for offset in 0..=text.len() {
                let _ = scanner.match_at(&text, offset);
            }
        }
    }

    #[test]
    fn fixed_oracle_inputs_match_expectations() {
        let scanner = CredentialScanner::new();
        // A selection of the TypeScript oracle's FIXED inputs with known outcomes.
        let key = format!("sk-{}", "0123456789abcdef".repeat(2));
        let text = format!("\u{7528} {} \u{8bd5}\u{8bd5}", key);
        let node = scanner.match_at(&text, 0).expect("key node");
        assert_eq!(text[node.start..node.end], key);

        let fill = "a1B2c3".repeat(6)[..36].to_string();
        let token = format!("ghp_{}", fill);
        let text = format!(
            "git clone https://x-access-token:{}@github.com/o/r.git",
            token
        );
        let node = scanner.match_at(&text, 0).expect("token node");
        assert_eq!(text[node.start..node.end], token);
        assert_eq!(node.masked, "*".repeat(token.len()));

        // An address whose query string or fragment carries an `@` is not a credential.
        assert!(
            scanner
                .match_at("https://example.com:8443?e=a@b", 0)
                .is_none()
        );
    }
}
