// Copyright 2025 OpenAI. Apache-2.0 portions: packages/fs/fs-patch/LICENSE.
use super::Hunk;
use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HunkStage {
    Context,
    OldLines,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HunkFailure {
    pub hunk_line_number: usize,
    pub stage: HunkStage,
    pub search_start: usize,
    pub pattern: Vec<String>,
}

fn normalize(line: &str, pass: usize) -> Cow<'_, str> {
    match pass {
        0 => line.into(),
        1 => line.trim_end().into(),
        2 => line.trim().into(),
        _ => Cow::Owned(
            line.trim()
                .chars()
                .map(|ch| match ch {
                    '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
                    '\u{2018}'..='\u{201b}' => '\'',
                    '\u{201c}'..='\u{201f}' => '"',
                    '\u{00a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => {
                        ' '
                    }
                    _ => ch,
                })
                .collect(),
        ),
    }
}

fn seek(lines: &[&str], pattern: &[String], start: usize, eof: bool) -> Option<usize> {
    if pattern.is_empty() {
        return Some(start);
    }
    let last = lines.len().checked_sub(pattern.len())?;
    let first = if eof { last } else { start };
    for pass in 0..4 {
        let expected = pattern
            .iter()
            .map(|line| normalize(line, pass))
            .collect::<Vec<_>>();
        if let Some(found) = (first..=last).find(|&index| {
            lines[index..index + pattern.len()]
                .iter()
                .zip(&expected)
                .all(|(line, expected)| normalize(line, pass) == *expected)
        }) {
            return Some(found);
        }
    }
    None
}

pub fn apply_hunks<'a>(before: &'a str, hunks: &'a [Hunk]) -> Result<String, HunkFailure> {
    let original = before.split_terminator('\n').collect::<Vec<_>>();
    let mut replacements = Vec::new();
    let mut start = 0;
    for hunk in hunks {
        let failure = |stage, search_start, pattern: Vec<String>| HunkFailure {
            hunk_line_number: hunk.line_number,
            stage,
            search_start,
            pattern,
        };
        if let Some(context) = &hunk.context {
            let pattern = std::slice::from_ref(context);
            start = seek(&original, pattern, start, false)
                .ok_or_else(|| failure(HunkStage::Context, start, pattern.to_vec()))?
                + 1;
        }
        let mut old = hunk.old_lines.as_slice();
        let mut new = hunk.new_lines.as_slice();
        if old.is_empty() {
            let index = original.len() - usize::from(original.last() == Some(&""));
            replacements.push((index, 0, new));
            continue;
        }
        let mut found = seek(&original, old, start, hunk.eof);
        if found.is_none() && old.last().is_some_and(String::is_empty) {
            old = &old[..old.len() - 1];
            if new.last().is_some_and(String::is_empty) {
                new = &new[..new.len() - 1];
            }
            found = seek(&original, old, start, hunk.eof);
        }
        let index =
            found.ok_or_else(|| failure(HunkStage::OldLines, start, hunk.old_lines.clone()))?;
        replacements.push((index, old.len(), new));
        start = index + old.len();
    }
    replacements.sort_by_key(|(index, _, _)| *index);
    let mut lines = original;
    for (index, removed, new) in replacements.into_iter().rev() {
        let end = (index + removed).min(lines.len());
        lines.splice(index.min(end)..end, new.iter().map(String::as_str));
    }
    if lines.last() != Some(&"") {
        lines.push("");
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u110a::{Action, parse_patch};

    #[test]
    fn eof_replaces_the_tail_and_normalizes_match_punctuation() {
        let ops = parse_patch("*** Begin Patch\n*** Update File: a\n@@\n-old - text\n+new\n*** End of File\n*** End Patch").unwrap();
        let Action::Update { hunks, .. } = &ops[0].action else {
            panic!("not an update")
        };
        assert_eq!(
            apply_hunks("old - text\nold — text", hunks).unwrap(),
            "old - text\nnew\n"
        );
        let failure = apply_hunks("old - text\nother\n", hunks).unwrap_err();
        assert_eq!(
            (failure.hunk_line_number, failure.stage),
            (3, HunkStage::OldLines)
        );
        assert_eq!(apply_hunks("", &[]).unwrap(), "");
    }
}
