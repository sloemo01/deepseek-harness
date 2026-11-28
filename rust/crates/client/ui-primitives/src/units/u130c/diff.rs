//! Unified-diff fence parsing and per-file token grouping.

use std::collections::{BTreeMap, HashMap};

use dsh_util_code_language::units::u073c::language_for_path;

/// Fence info strings rendered as a unified diff instead of grammar-highlighted code.
pub const DIFF_FENCE_LANGUAGES: [&str; 2] = ["diff", "patch"];

pub fn is_diff_fence_language(lang: Option<&str>) -> bool {
    lang.is_some_and(|lang| {
        DIFF_FENCE_LANGUAGES
            .iter()
            .any(|candidate| lang.eq_ignore_ascii_case(candidate))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiffRowKind {
    Add,
    Del,
    Context,
    Hunk,
    Meta,
}

/// One unified-diff line, split so the marker column stays out of the tokenized body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffRowKind,
    pub marker: String,
    pub body: String,
    pub raw: String,
    /// Index of the file section this row belongs to; `-1` before any file header.
    pub file: isize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffFence {
    pub rows: Vec<DiffRow>,
    pub languages: BTreeMap<usize, String>,
}

const DIFF_META_PREFIXES: [&str; 15] = [
    "diff --git ",
    "index ",
    "old mode ",
    "new mode ",
    "new file mode ",
    "deleted file mode ",
    "similarity index ",
    "dissimilarity index ",
    "rename from ",
    "rename to ",
    "copy from ",
    "copy to ",
    "Binary files ",
    "GIT binary patch",
    "\\ No newline",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HunkRemainder {
    pub old: i64,
    pub new: i64,
}

fn decimal_digits_at(text: &str) -> Option<(u64, usize)> {
    let len = text
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0usize, |len, _| len + 1);
    if len == 0 {
        return None;
    }
    text[..len].parse().ok().map(|value| (value, len))
}

/// Parse the `@@ -a,b +c,d @@` line budget. A missing count means one line.
pub fn hunk_remainder(raw: &str) -> Option<HunkRemainder> {
    let rest = raw.strip_prefix("@@ -")?;
    let (old_start, used) = decimal_digits_at(rest)?;
    let mut rest = &rest[used..];
    let _ = old_start;
    let mut old = 1;
    if let Some(after_comma) = rest.strip_prefix(',') {
        let (count, used) = decimal_digits_at(after_comma)?;
        old = count;
        rest = &after_comma[used..];
    }
    let mut rest = rest.strip_prefix(" +")?;
    let (_new_start, used) = decimal_digits_at(rest)?;
    rest = &rest[used..];
    let mut new = 1;
    if let Some(after_comma) = rest.strip_prefix(',') {
        let (count, used) = decimal_digits_at(after_comma)?;
        new = count;
        rest = &after_comma[used..];
    }
    if !rest.starts_with(" @@") {
        return None;
    }
    Some(HunkRemainder {
        old: old as i64,
        new: new as i64,
    })
}

fn is_diff_meta(raw: &str) -> bool {
    DIFF_META_PREFIXES
        .iter()
        .any(|prefix| raw.starts_with(prefix))
}

/// Resolve the inner language a `---`/`+++` header names.
pub fn header_language(raw: &str) -> Option<&'static str> {
    let path = raw.get(4..)?.split('\t').next()?.trim();
    let unquoted = if path.len() >= 2 && path.starts_with('"') && path.ends_with('"') {
        let inner = &path[1..path.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\'
                && let Some(next) = chars.next()
            {
                if next == '"' || next == '\\' {
                    out.push(next);
                } else {
                    out.push(ch);
                    out.push(next);
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        path.to_owned()
    };
    if unquoted.is_empty() || unquoted == "/dev/null" {
        return None;
    }
    let without_prefix = unquoted
        .strip_prefix("a/")
        .or_else(|| unquoted.strip_prefix("b/"))
        .unwrap_or(&unquoted);
    language_for_path(without_prefix)
}

/// Split a unified diff into rows without losing a byte.
pub fn parse_diff_fence(code: &str) -> DiffFence {
    let mut rows = Vec::new();
    let mut languages = BTreeMap::new();
    let mut in_hunk = false;
    let mut remainder: Option<HunkRemainder> = None;
    let mut file: isize = -1;

    for raw in code.split('\n') {
        let push =
            |rows: &mut Vec<DiffRow>, kind, marker: &str, body: &str, raw: &str, file: isize| {
                rows.push(DiffRow {
                    kind,
                    marker: marker.to_owned(),
                    body: body.to_owned(),
                    raw: raw.to_owned(),
                    file,
                });
            };
        if raw.starts_with("diff --git ") {
            in_hunk = false;
            remainder = None;
            push(&mut rows, DiffRowKind::Meta, "", "", raw, file);
            continue;
        }
        if raw.starts_with("@@") {
            in_hunk = true;
            remainder = hunk_remainder(raw);
            push(&mut rows, DiffRowKind::Hunk, "", "", raw, file);
            continue;
        }
        if !in_hunk && (raw.starts_with("--- ") || raw.starts_with("+++ ")) {
            if raw.starts_with("--- ") {
                file += 1;
            }
            if let Some(language) = header_language(raw)
                && file >= 0
            {
                languages.insert(file as usize, language.to_owned());
            }
            push(&mut rows, DiffRowKind::Meta, "", "", raw, file);
            continue;
        }
        if is_diff_meta(raw) {
            push(&mut rows, DiffRowKind::Meta, "", "", raw, file);
            continue;
        }
        if raw.starts_with('+') {
            if let Some(rest) = remainder.as_mut() {
                rest.new -= 1;
            }
            push(&mut rows, DiffRowKind::Add, "+", &raw[1..], raw, file);
        } else if raw.starts_with('-') {
            if let Some(rest) = remainder.as_mut() {
                rest.old -= 1;
            }
            push(&mut rows, DiffRowKind::Del, "-", &raw[1..], raw, file);
        } else if raw.starts_with(' ') {
            if let Some(rest) = remainder.as_mut() {
                rest.old -= 1;
                rest.new -= 1;
            }
            push(&mut rows, DiffRowKind::Context, " ", &raw[1..], raw, file);
        } else {
            push(&mut rows, DiffRowKind::Context, "", raw, raw, file);
        }
        if in_hunk && remainder.is_some_and(|rest| rest.old <= 0 && rest.new <= 0) {
            in_hunk = false;
        }
    }
    DiffFence { rows, languages }
}

pub fn is_diff_content(row: &DiffRow) -> bool {
    matches!(
        row.kind,
        DiffRowKind::Add | DiffRowKind::Del | DiffRowKind::Context
    )
}

/// One foreground run supplied by the syntax-highlighter seam.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub text: String,
    pub color: Option<String>,
}

struct GroupEntry {
    row: usize,
    body: String,
    kind: DiffRowKind,
}

/// Tokenize each file side separately through the caller's highlighter.
/// Context rows use the old-side runs, exactly as the TypeScript renderer does.
pub fn diff_fence_tokens_with(
    diff: &DiffFence,
    mut highlight_lines: impl FnMut(&str, Option<&str>) -> Option<Vec<Vec<HighlightSpan>>>,
) -> Option<HashMap<usize, Vec<HighlightSpan>>> {
    let mut groups: BTreeMap<(isize, &'static str), Vec<GroupEntry>> = BTreeMap::new();
    for (index, row) in diff.rows.iter().enumerate() {
        if !is_diff_content(row) {
            continue;
        }
        let sides: &[&'static str] = match row.kind {
            DiffRowKind::Del => &["old"],
            DiffRowKind::Add => &["new"],
            _ => &["old", "new"],
        };
        for side in sides {
            groups
                .entry((row.file, side))
                .or_default()
                .push(GroupEntry {
                    row: index,
                    body: row.body.clone(),
                    kind: row.kind,
                });
        }
    }
    if groups.is_empty() {
        return None;
    }
    let mut tokens = HashMap::new();
    let mut highlighted = false;
    for ((file, side), entries) in groups {
        let language = (file >= 0)
            .then(|| diff.languages.get(&(file as usize)).map(String::as_str))
            .flatten();
        let source = entries
            .iter()
            .map(|entry| entry.body.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let Some(lines) = highlight_lines(&source, language) else {
            continue;
        };
        highlighted = true;
        for (line_index, entry) in entries.iter().enumerate() {
            let line = lines.get(line_index).cloned().unwrap_or_default();
            if side == "old" || entry.kind == DiffRowKind::Add {
                tokens.insert(entry.row, line);
            }
        }
    }
    highlighted.then_some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TS_DIFF: &str = "diff --git a/src/app.ts b/src/app.ts\nindex 1111111..2222222 100644\n--- a/src/app.ts\n+++ b/src/app.ts\n@@ -1,3 +1,4 @@\n const value: number = 1\n-const removed = 1\n+const added = 2\nno marker here";

    #[test]
    fn classifies_rows_and_preserves_source() {
        let diff = parse_diff_fence(TS_DIFF);
        assert_eq!(diff.rows.len(), 9);
        assert_eq!(diff.rows[0].kind, DiffRowKind::Meta);
        assert_eq!(diff.rows[4].kind, DiffRowKind::Hunk);
        assert_eq!(diff.rows[5].kind, DiffRowKind::Context);
        assert_eq!(diff.rows[6].kind, DiffRowKind::Del);
        assert_eq!(diff.rows[7].kind, DiffRowKind::Add);
        assert_eq!(diff.rows[8].body, "no marker here");
        assert_eq!(
            diff.rows
                .iter()
                .map(|row| row.raw.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            TS_DIFF
        );
        assert_eq!(
            diff.languages.get(&0).map(String::as_str),
            Some("typescript")
        );
    }

    #[test]
    fn hunk_budget_makes_later_file_headers_chrome_again() {
        let code = "--- a/a.ts\n+++ b/a.ts\n@@ -1 +1 @@\n-a\n+b\n--- a/b.ts\n+++ b/b.ts";
        let diff = parse_diff_fence(code);
        assert_eq!(diff.rows[5].kind, DiffRowKind::Meta);
        assert_eq!(diff.rows[6].kind, DiffRowKind::Meta);
        assert_eq!(diff.rows[5].file, 1);
    }

    #[test]
    fn header_like_lines_inside_hunks_are_content() {
        let code = "--- a/x.ts\n+++ b/x.ts\n@@ -1 +1,2 @@\n--- removed header-like line\n+++ added header-like line";
        let diff = parse_diff_fence(code);
        assert_eq!(diff.rows[3].kind, DiffRowKind::Del);
        assert_eq!(diff.rows[4].kind, DiffRowKind::Add);
    }

    #[test]
    fn quoted_headers_and_dev_null_follow_language_rules() {
        assert_eq!(header_language("+++ b/src/app.ts"), Some("typescript"));
        assert_eq!(header_language("--- \"/dev/null\""), None);
        assert_eq!(header_language("--- /dev/null"), None);
        assert_eq!(
            hunk_remainder("@@ -1 +2 @@"),
            Some(HunkRemainder { old: 1, new: 1 })
        );
        assert_eq!(
            hunk_remainder("@@ -1,4 +2,0 @@"),
            Some(HunkRemainder { old: 4, new: 0 })
        );
        assert_eq!(hunk_remainder("@@ malformed"), None);
    }

    #[test]
    fn token_groups_keep_context_on_the_old_side() {
        let diff = parse_diff_fence(TS_DIFF);
        let tokens = diff_fence_tokens_with(&diff, |source, language| {
            assert_eq!(language, Some("typescript"));
            Some(
                source
                    .split('\n')
                    .map(|line| {
                        vec![HighlightSpan {
                            text: line.to_owned(),
                            color: None,
                        }]
                    })
                    .collect(),
            )
        })
        .expect("lines highlighted");
        assert!(tokens.contains_key(&5));
        assert!(tokens.contains_key(&6));
        assert!(tokens.contains_key(&7));
    }
}
