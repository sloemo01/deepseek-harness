//! `@file` reference parser (`@path/to/file`, `@path/to/file:10-25`).
//!
//! Ported from `packages/context/file-reference/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct FileReference {
    pub path: String,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
}

/// Extract `@path[:start[-end]]` file references from user text.
pub fn parse_file_references(text: &str) -> Vec<FileReference> {
    let mut out = Vec::new();
    for token in text.split_whitespace() {
        let Some(raw) = token.strip_prefix('@') else {
            continue;
        };
        let cleaned = raw.trim_end_matches(|c| matches!(c, ',' | '.' | ';' | ')' | ']'));
        if cleaned.is_empty() || cleaned.contains('@') {
            continue;
        }
        let (path_part, range_part) = match cleaned.rsplit_once(':') {
            Some((p, r)) if r.chars().all(|c| c.is_ascii_digit() || c == '-') && !r.is_empty() => {
                (p, Some(r))
            }
            _ => (cleaned, None),
        };
        if path_part.is_empty() {
            continue;
        }
        let (start_line, end_line) = match range_part {
            Some(r) => match r.split_once('-') {
                Some((a, b)) => (a.parse().ok(), b.parse().ok()),
                None => {
                    let line = r.parse().ok();
                    (line, line)
                }
            },
            None => (None, None),
        };
        out.push(FileReference {
            path: path_part.to_owned(),
            start_line,
            end_line,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_file_references_with_optional_line_ranges() {
        let refs = parse_file_references("Check @src/main.rs:10-20 and @README.md.");
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].path, "src/main.rs");
        assert_eq!(refs[0].start_line, Some(10));
        assert_eq!(refs[0].end_line, Some(20));
        assert_eq!(refs[1].path, "README.md");
    }
}
