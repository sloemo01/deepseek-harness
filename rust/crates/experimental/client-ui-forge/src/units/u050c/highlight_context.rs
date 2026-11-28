//! Highlighting of drawn rows with the lines before them. A run of rows drawn
//! after collapsed unchanged lines is highlighted again with up to
//! `HIGHLIGHT_CONTEXT_LINES` lines of the file before it, so a code block,
//! comment, or string that opens in the collapsed lines colors the run as it
//! does in the whole file. Constructs that open further back keep the colors of
//! the run alone.
//!
//! The browser oracle schedules one side of one run per idle period and applies
//! the tokens once every run is done, deferring while the reader selects text;
//! this port keeps the pure computation and the cache semantics here, and the
//! native shell drives scheduling.

use std::collections::HashMap;

use crate::units::u044::types::ForgeDiffHunk;
use crate::units::u048a::diff_rows::DiffRow;

/// Lines before a run that its highlighting reads; one call stays within an
/// idle period for the slower grammars.
pub const HIGHLIGHT_CONTEXT_LINES: usize = 120;

/// One highlighted span of a line: byte range and scope, mirroring the
/// primitives' `HighlightSpan` as (start, end, scope).
pub type HighlightSpan = (usize, usize, String);

/// Tokens of one side's lines by line number.
pub type LineSpans = HashMap<u32, Vec<HighlightSpan>>;

/// One side of one run of rows: its first and last line numbers and their texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideRun {
    pub side: Side,
    pub first: u32,
    pub last: u32,
    pub texts: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Old => "old",
            Side::New => "new",
        }
    }
}

/// A line as drawn: without the carriage return of a CRLF line ending.
pub fn drawn(text: &str) -> &str {
    text.strip_suffix('\r').unwrap_or(text)
}

/// Rebuild the old side of a file from its new side and the hunks of its diff.
pub fn old_side_lines(lines: &[String], hunks: &[ForgeDiffHunk]) -> Vec<String> {
    let mut old = Vec::new();
    // Copies the 1-based inclusive range `from..=to` (or through the end) one
    // line at a time, as the oracle avoids spreading long runs.
    fn copy(old: &mut Vec<String>, lines: &[String], from: usize, to: Option<usize>) {
        let end = to.unwrap_or(lines.len());
        if from > end {
            return;
        }
        for line in lines.iter().skip(from - 1).take(end - from + 1) {
            old.push(line.clone());
        }
    }
    let mut at = 1usize;
    for hunk in hunks {
        copy(
            &mut old,
            lines,
            at,
            Some((hunk.new_start as usize).saturating_sub(1)),
        );
        at = at.max(hunk.new_start as usize);
        for line in &hunk.lines {
            let sign = line.chars().next().unwrap_or(' ');
            if sign == ' ' || sign == '-' {
                old.push(line.chars().skip(1).collect());
            }
            if sign == ' ' || sign == '+' {
                at += 1;
            }
        }
    }
    copy(&mut old, lines, at, None);
    old
}

/// One side of a run of rows, which numbers its lines consecutively. Returns
/// None when the run has no lines on that side.
pub fn side_run(rows: &[DiffRow], side: Side) -> Option<SideRun> {
    let mut numbers = Vec::new();
    let mut texts = Vec::new();
    for row in rows {
        let (old_no, new_no, text) = match row {
            DiffRow::Add { old, new, text } => (*old, Some(*new), text),
            DiffRow::Del { old, new, text } => (Some(*old), *new, text),
            DiffRow::Context { old, new, text } => (Some(*old), Some(*new), text),
        };
        let no = match side {
            Side::Old => old_no,
            Side::New => new_no,
        };
        if let Some(no) = no {
            numbers.push(no);
            texts.push(text.clone());
        }
    }
    let first = *numbers.first()?;
    let last = *numbers.last()?;
    Some(SideRun {
        side,
        first,
        last,
        texts,
    })
}

/// Key of one side of a run in one change of a file, which its tokens are kept
/// under. Tokens carry the text of their lines, so the key names the change:
/// the same lines of another change of the file never take these tokens.
pub fn run_key(change: &str, run: &SideRun) -> String {
    format!("{change}:{}:{}:{}", run.side.as_str(), run.first, run.last)
}

/// Whole sides of a file: the new side as read, and the old side rebuilt from it.
pub struct FileSides {
    pub old: Vec<String>,
    pub new: Vec<String>,
}

impl FileSides {
    pub fn side(&self, side: Side) -> &[String] {
        match side {
            Side::Old => &self.old,
            Side::New => &self.new,
        }
    }
}

/// Outcome of highlighting one side of a run with its context.
pub enum ContextSpans {
    /// Tokens by line number.
    Spans(LineSpans),
    /// Nothing precedes the run, so it needs no corrected tokens.
    NoContext,
}

/// Highlight one side of a run after the lines of the file before it.
/// `highlighter` tokenizes the concatenated lines and returns one token row per
/// line, or None while the grammar is unavailable.
pub fn context_spans(
    run: &SideRun,
    file: &[String],
    highlighter: impl FnOnce(&str) -> Option<Vec<Vec<HighlightSpan>>>,
) -> Option<ContextSpans> {
    let start = (run.first as usize)
        .saturating_sub(HIGHLIGHT_CONTEXT_LINES)
        .max(1);
    if start == run.first as usize {
        return Some(ContextSpans::NoContext);
    }
    let context: Vec<&str> = file
        .iter()
        .skip(start - 1)
        .take((run.first as usize) - start)
        .map(|line| drawn(line))
        .collect();
    let mut all: Vec<&str> = context.clone();
    all.extend(run.texts.iter().map(|line| drawn(line)));
    let highlighted = highlighter(&all.join("\n"))?;
    // The highlighter omits a final empty token row, so a final empty line gets no tokens.
    let mut spans = HashMap::new();
    for (index, _) in run.texts.iter().enumerate() {
        let row = highlighted
            .get(context.len() + index)
            .cloned()
            .unwrap_or_default();
        spans.insert(run.first + index as u32, row);
    }
    Some(ContextSpans::Spans(spans))
}

/// Cache of one file reading's corrected tokens, keyed as `run_key` keys them.
/// A new reading of the text starts the work over.
#[derive(Clone, Debug, Default)]
pub struct ContextHighlightCache {
    /// Token rows by run key; a missing key is waiting, a `None` value means
    /// the run needs no corrected tokens.
    pub spans: HashMap<String, Option<LineSpans>>,
}

impl ContextHighlightCache {
    /// Runs whose tokens are not yet computed.
    pub fn waiting<'a>(&self, runs: &'a [SideRun], change: &str) -> Vec<&'a SideRun> {
        runs.iter()
            .filter(|run| !self.spans.contains_key(&run_key(change, run)))
            .collect()
    }

    /// Compute one waiting run, as one idle period does. Returns false while
    /// the grammar is unavailable, leaving the rest to the highlighter that
    /// arrives with it.
    pub fn compute_one(
        &mut self,
        run: &SideRun,
        sides: &FileSides,
        change: &str,
        highlighter: impl FnOnce(&str) -> Option<Vec<Vec<HighlightSpan>>>,
    ) -> bool {
        let value = match context_spans(run, sides.side(run.side), highlighter) {
            None => return false,
            Some(ContextSpans::NoContext) => None,
            Some(ContextSpans::Spans(spans)) => Some(spans),
        };
        self.spans.insert(run_key(change, run), value);
        true
    }

    /// The finished tokens of the runs, once every run is done.
    pub fn finish(&self, runs: &[SideRun], change: &str) -> HashMap<String, LineSpans> {
        let mut done = HashMap::new();
        for run in runs {
            let key = run_key(change, run);
            if let Some(Some(value)) = self.spans.get(&key) {
                done.insert(key, value.clone());
            }
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawn_strips_carriage_return() {
        assert_eq!(drawn("a\r"), "a");
        assert_eq!(drawn("a"), "a");
    }

    #[test]
    fn rebuilds_old_side() {
        let hunks = vec![
            ForgeDiffHunk {
                old_start: 1,
                old_lines: 2,
                new_start: 1,
                new_lines: 2,
                lines: vec!["-a".into(), "+b".into(), " c".into()],
            },
            ForgeDiffHunk {
                old_start: 5,
                old_lines: 1,
                new_start: 5,
                new_lines: 1,
                lines: vec!["-x".into(), "+y".into()],
            },
        ];
        let new_side: Vec<String> = ["b", "c", "d", "e", "y", "f"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            old_side_lines(&new_side, &hunks),
            vec!["a", "c", "d", "e", "x", "f"]
        );
    }

    #[test]
    fn run_key_names_change_side_and_endpoints() {
        let run = SideRun {
            side: Side::New,
            first: 3,
            last: 7,
            texts: vec![],
        };
        assert_eq!(run_key("digest", &run), "digest:new:3:7");
    }

    #[test]
    fn context_spans_reads_lines_before_run() {
        let file: Vec<String> = (1..=10).map(|n| format!("line{n}")).collect();
        let run = SideRun {
            side: Side::New,
            first: 5,
            last: 6,
            texts: vec!["line5".into(), "line6".into()],
        };
        let result = context_spans(&run, &file, |text| {
            let rows: Vec<Vec<HighlightSpan>> = text
                .split('\n')
                .map(|line| vec![(0, line.len(), "scope".to_string())])
                .collect();
            Some(rows)
        });
        match result {
            Some(ContextSpans::Spans(spans)) => {
                assert!(spans.contains_key(&5) && spans.contains_key(&6));
            }
            other => panic!("expected spans, got {other:?}"),
        }
    }

    #[test]
    fn first_line_run_needs_no_context() {
        let file: Vec<String> = vec!["a".into()];
        let run = SideRun {
            side: Side::New,
            first: 1,
            last: 1,
            texts: vec!["a".into()],
        };
        assert!(matches!(
            context_spans(&run, &file, |_| None),
            Some(ContextSpans::NoContext)
        ));
    }

    #[test]
    fn cache_waits_computes_and_finishes() {
        let sides = FileSides {
            old: vec![],
            new: (1..=10).map(|n| format!("line{n}")).collect(),
        };
        let run = SideRun {
            side: Side::New,
            first: 5,
            last: 5,
            texts: vec!["line5".into()],
        };
        let mut cache = ContextHighlightCache::default();
        assert_eq!(cache.waiting(&[run.clone()], "c").len(), 1);
        assert!(!cache.compute_one(&run, &sides, "c", |_| None));
        assert_eq!(cache.waiting(&[run.clone()], "c").len(), 1);
        assert!(cache.compute_one(&run, &sides, "c", |text| {
            let rows: Vec<Vec<HighlightSpan>> = text.split('\n').map(|_| vec![]).collect();
            Some(rows)
        }));
        assert!(cache.waiting(&[run.clone()], "c").is_empty());
        assert_eq!(cache.finish(&[run], "c").len(), 1);
    }
}
