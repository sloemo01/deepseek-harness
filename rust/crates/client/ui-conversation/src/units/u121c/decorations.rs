//! Plain-text reference scanner with the browser editor's UTF-16 coordinates.
//!
//! This is a direct Rust transcription of the two JavaScript token regular
//! expressions in `input/decorations.ts`; keeping it allocation-light and pure
//! lets both GPUI and a future browser adapter consume the same ranges.

/// One plain-text reference range in UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextRefRange {
    pub start: usize,
    pub end: usize,
    pub trigger: char,
}

fn utf16_width(ch: char) -> usize {
    ch.len_utf16()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn chars_with_positions(text: &str) -> Vec<(usize, char)> {
    let mut position = 0;
    text.chars()
        .map(|ch| {
            let here = position;
            position += utf16_width(ch);
            (here, ch)
        })
        .collect()
}

fn is_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'
}

fn trailing_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | ';' | ':' | '!' | '?' | '，' | '。' | '；' | '：' | '！' | '？'
    )
}

fn char_at(text: &str, utf16_offset: usize) -> Option<char> {
    let mut position = 0;
    for ch in text.chars() {
        if position == utf16_offset {
            return Some(ch);
        }
        position += utf16_width(ch);
        if position > utf16_offset {
            return None;
        }
    }
    (position == utf16_offset).then_some('\0').filter(|_| false)
}

fn utf16_tail_len(chars: &[char]) -> usize {
    chars.iter().map(|ch| utf16_width(*ch)).sum()
}

/// End of the whole `@path` token, mirroring `pathEnd` in the oracle.
fn path_end(draft: &str, start: usize, token: &[char]) -> Option<usize> {
    if token.first() != Some(&'@') {
        return None;
    }
    if token.get(1) != Some(&'"') {
        let mut chars = token.len();
        while chars > 0 && trailing_punctuation(token[chars - 1]) {
            chars -= 1;
        }
        let candidate = &token[..chars];
        let path_like = candidate
            .iter()
            .skip(1)
            .any(|ch| matches!(ch, '/' | '\\' | '.'));
        return path_like.then(|| start + utf16_tail_len(candidate));
    }
    if token.len() > 3 && token.last() == Some(&'"') {
        return Some(start + utf16_tail_len(token));
    }
    let slash = token.iter().rposition(|ch| *ch == '/')?;
    let slash_width: usize = token[..slash].iter().map(|ch| utf16_width(*ch)).sum();
    let mut next = start + slash_width + 1;
    loop {
        let Some(ch) = char_at(draft, next) else {
            break;
        };
        if !trailing_punctuation(ch) {
            break;
        }
        next += utf16_width(ch);
    }
    if next == utf16_len(draft) || char_at(draft, next).is_some_and(char::is_whitespace) {
        Some(start + slash_width + 1)
    } else {
        None
    }
}

fn lexicon_has(
    lexicon: &std::collections::BTreeMap<char, Vec<String>>,
    trigger: char,
    name: &str,
) -> bool {
    lexicon
        .get(&trigger)
        .is_some_and(|names| names.iter().any(|candidate| candidate == name))
}

/// Scan the draft for plain-text reference tokens against the hot lexicons.
///
/// Trigger and path boundaries use Unicode whitespace like JavaScript `\s`;
/// names use the ASCII `\w` plus `-` class exactly. Returned offsets are
/// half-open UTF-16 ranges, never Rust byte offsets.
pub fn scan_text_refs(
    draft: &str,
    lexicon: &std::collections::BTreeMap<char, Vec<String>>,
) -> Vec<TextRefRange> {
    if draft.is_empty() {
        return Vec::new();
    }
    let chars = chars_with_positions(draft);
    let mut out = Vec::<TextRefRange>::new();

    for index in 0..chars.len() {
        let (start, trigger) = chars[index];
        if trigger != '/' && trigger != '@' {
            continue;
        }
        if index > 0 && !chars[index - 1].1.is_whitespace() {
            continue;
        }
        let mut end_index = index + 1;
        while end_index < chars.len() && is_name_char(chars[end_index].1) {
            end_index += 1;
        }
        if end_index == index + 1 {
            continue;
        }
        let name: String = chars[index + 1..end_index]
            .iter()
            .map(|(_, ch)| ch)
            .collect();
        let after = chars.get(end_index).map(|(_, ch)| *ch);
        if trigger == '/' && after.is_some_and(|ch| !ch.is_whitespace()) {
            continue;
        }
        if lexicon_has(lexicon, trigger, &name) {
            let end = start + 1 + utf16_len(&name);
            out.push(TextRefRange {
                start,
                end,
                trigger,
            });
        }
    }

    for index in 0..chars.len() {
        let (start, trigger) = chars[index];
        if trigger != '@' || (index > 0 && !chars[index - 1].1.is_whitespace()) {
            continue;
        }
        let mut token = vec!['@'];
        let mut end_index = index + 1;
        if chars.get(end_index).map(|(_, ch)| *ch) == Some('"') {
            token.push('"');
            end_index += 1;
            let mut closed = false;
            while end_index < chars.len() {
                let ch = chars[end_index].1;
                if ch == '\n' {
                    break;
                }
                token.push(ch);
                end_index += 1;
                if ch == '"' {
                    closed = true;
                    break;
                }
            }
            // The JavaScript optional closing quote means an unclosed quote also
            // forms a token through line end; `path_end` decides whether it is a path.
            let _ = closed;
        } else {
            let Some((_, first)) = chars.get(end_index).copied() else {
                continue;
            };
            if first.is_whitespace() || first == '"' {
                continue;
            }
            while end_index < chars.len() {
                let ch = chars[end_index].1;
                if ch.is_whitespace() {
                    break;
                }
                token.push(ch);
                end_index += 1;
            }
        }
        if token.len() == 1 {
            continue;
        }
        if let Some(end) = path_end(draft, start, &token) {
            if !out
                .iter()
                .any(|range| range.start < end && range.end > start)
            {
                out.push(TextRefRange {
                    start,
                    end,
                    trigger: '@',
                });
            }
        }
    }
    out.sort_by_key(|range| range.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn lexicon() -> BTreeMap<char, Vec<String>> {
        BTreeMap::from([
            ('/', vec!["commit-helper".into(), "goal".into()]),
            ('@', vec!["research".into()]),
        ])
    }

    fn triples(ranges: Vec<TextRefRange>) -> Vec<(usize, usize, char)> {
        ranges
            .into_iter()
            .map(|r| (r.start, r.end, r.trigger))
            .collect()
    }

    #[test]
    fn lexicon_tokens_match_in_draft_order() {
        assert_eq!(
            triples(scan_text_refs(
                "/goal then @research and /commit-helper",
                &lexicon()
            )),
            [(0, 5, '/'), (11, 20, '@'), (25, 39, '/')]
        );
    }

    #[test]
    fn slash_requires_catalog_and_whitespace_boundary() {
        assert!(scan_text_refs("/goal x", &BTreeMap::new()).is_empty());
        assert!(scan_text_refs("/goal/x /goal/ /goal.md", &lexicon()).is_empty());
        assert!(scan_text_refs("/goal。 then /goal, now", &lexicon()).is_empty());
        assert!(scan_text_refs("x/goal y@research", &lexicon()).is_empty());
        assert_eq!(
            triples(scan_text_refs("a\n/goal", &lexicon())),
            [(2, 7, '/')]
        );
    }

    #[test]
    fn path_tokens_are_recognized_without_dynamic_lexicon() {
        assert_eq!(
            triples(scan_text_refs("see @src/x/ now", &BTreeMap::new())),
            [(4, 11, '@')]
        );
        let text = "@src/ /plan @other/ @src/";
        let mut map = BTreeMap::new();
        map.insert('@', vec!["src".into()]);
        map.insert('/', vec!["plan".into()]);
        assert_eq!(
            triples(scan_text_refs(text, &map)),
            [(0, 4, '@'), (6, 11, '/'), (12, 19, '@'), (20, 24, '@')]
        );
    }

    #[test]
    fn oracle_path_slices_match() {
        let slices = |text: &str| {
            scan_text_refs(text, &BTreeMap::new())
                .into_iter()
                .map(|range| {
                    crate::units::u117a::draft::utf16_slice(text, range.start, range.end).unwrap()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            slices(
                "@src/deep/file.txt， @\"/a/nv/SM100 ISA.html\" 看 @\"a/ b.md\"。 @src/.env @C:\\src\\a.ts @src/de"
            ),
            [
                "@src/deep/file.txt",
                "@\"/a/nv/SM100 ISA.html\"",
                "@\"a/ b.md\"",
                "@src/.env",
                "@C:\\src\\a.ts",
                "@src/de"
            ]
        );
        assert_eq!(
            slices("@\"dir a/\" @src/deep/。 @dir/ 请看 @\"src/\"，然后 @\"open dir/ x"),
            [
                "@\"dir a/\"",
                "@src/deep/",
                "@dir/",
                "@\"src/\"",
                "@\"open dir/"
            ]
        );
        assert!(slices("@person @\"\" @\"a/b").is_empty());
        assert!(slices("@\"open @").is_empty());
        assert_eq!(slices("drill @\"open dir/。"), ["@\"open dir/"]);
    }

    #[test]
    fn offsets_are_utf16_not_bytes() {
        let mut map = BTreeMap::new();
        map.insert('/', vec!["goal".into()]);
        let ranges = scan_text_refs("🙂 /goal", &map);
        assert_eq!(triples(ranges), [(3, 8, '/')]);
    }
}
