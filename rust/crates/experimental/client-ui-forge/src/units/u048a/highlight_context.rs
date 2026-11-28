//! Pure line reconstruction and context-highlight keys/ranges.

use std::collections::HashMap;

use super::diff_rows::DiffRow;
use crate::units::u044::types::ForgeDiffHunk;

pub const HIGHLIGHT_CONTEXT_LINES: usize = 120;

pub fn drawn(text: &str) -> &str {
    text.strip_suffix('\r').unwrap_or(text)
}

/// Rebuild old-side lines from new-side lines and unified hunks.
pub fn old_side_lines(lines: &[String], hunks: &[ForgeDiffHunk]) -> Vec<String> {
    let mut old = Vec::new();
    let copy = |old: &mut Vec<String>, from: usize, to: Option<usize>| {
        let end = to.unwrap_or(lines.len() + 1);
        for line in lines
            .iter()
            .skip(from.saturating_sub(1))
            .take(end.saturating_sub(from))
        {
            old.push(line.clone())
        }
    };
    let mut at = 1usize;
    for hunk in hunks {
        copy(&mut old, at, Some(hunk.new_start as usize));
        at = at.max(hunk.new_start as usize);
        for line in &hunk.lines {
            let sign = line.chars().next().unwrap_or(' ');
            if sign == ' ' || sign == '-' {
                old.push(line.chars().skip(1).collect())
            }
            if sign == ' ' || sign == '+' {
                at += 1
            }
        }
    }
    copy(&mut old, at, None);
    old
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideRun {
    pub side: &'static str,
    pub first: u32,
    pub last: u32,
    pub texts: Vec<String>,
}

/// One consecutively numbered side of a run of rows.
pub fn side_run(rows: &[DiffRow], side: &str) -> Option<SideRun> {
    let mut numbers = Vec::new();
    let mut texts = Vec::new();
    for row in rows {
        let (old_no, new_no, text) = match row {
            DiffRow::Add { old, new, text } => (*old, Some(*new), text),
            DiffRow::Del { old, new, text } => (Some(*old), *new, text),
            DiffRow::Context { old, new, text } => (Some(*old), Some(*new), text),
        };
        let no = if side == "old" { old_no } else { new_no };
        if let Some(no) = no {
            numbers.push(no);
            texts.push(text.clone())
        }
    }
    let first = *numbers.first()?;
    let last = *numbers.last()?;
    Some(SideRun {
        side: if side == "old" { "old" } else { "new" },
        first,
        last,
        texts,
    })
}

/// Run cache key exactly scoped to the change digest, side, and endpoints.
pub fn run_key(change: &str, run: &SideRun) -> String {
    format!("{change}:{}:{}:{}", run.side, run.first, run.last)
}

/// Context window and concatenated text for highlighters; returns None when nothing precedes the run.
pub fn context_text(run: &SideRun, file: &[String]) -> Option<(usize, String)> {
    let start = (run.first as usize)
        .saturating_sub(HIGHLIGHT_CONTEXT_LINES)
        .max(1);
    if start == run.first as usize {
        return None;
    }
    let mut parts: Vec<&str> = file
        .iter()
        .skip(start - 1)
        .take((run.first as usize) - start)
        .map(|x| drawn(x))
        .collect();
    parts.extend(run.texts.iter().map(|x| drawn(x)));
    Some((start, parts.join("\n")))
}

pub type LineSpans = HashMap<u32, Vec<(usize, usize, String)>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ForgeDiffHunk;
    #[test]
    fn rebuilds_old_side() {
        let hunks = vec![ForgeDiffHunk {
            old_start: 1,
            old_lines: 2,
            new_start: 1,
            new_lines: 2,
            lines: vec!["-a".into(), "+b".into(), " c".into()],
        }];
        assert_eq!(
            old_side_lines(&["b".into(), "c".into()], &hunks),
            vec!["a", "c"]
        );
    }
}
