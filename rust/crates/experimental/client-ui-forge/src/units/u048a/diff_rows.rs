//! Drawn rows of one file diff, including side-by-side pairing and unchanged gap layout.

use std::collections::{HashMap, HashSet};

use crate::units::u044::types::{ForgeDiffFile, ForgeDiffHunk, ForgeDiffStatus};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffRow {
    Add {
        old: Option<u32>,
        new: u32,
        text: String,
    },
    Del {
        old: u32,
        new: Option<u32>,
        text: String,
    },
    Context {
        old: u32,
        new: u32,
        text: String,
    },
}

impl DiffRow {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Add { .. } => "add",
            Self::Del { .. } => "del",
            Self::Context { .. } => "context",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitCell {
    pub kind: &'static str,
    pub no: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitRow {
    pub left: Option<SplitCell>,
    pub right: Option<SplitCell>,
}

pub const EXPAND_STEP: u32 = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GapReveal {
    pub top: u32,
    pub bottom: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapExpansion {
    Down,
    Up,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapEdge {
    Leading,
    Middle,
    Trailing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffSegment {
    Rows {
        rows: Vec<DiffRow>,
    },
    Gap {
        index: usize,
        count: Option<u32>,
        edge: GapEdge,
        from: u32,
        to: Option<u32>,
        offset: i64,
    },
    Folded {
        hunks: Vec<usize>,
    },
}

fn drawn(text: &str) -> String {
    text.strip_suffix('\r').unwrap_or(text).to_string()
}

/// Number the lines of a hunk in patch order.
pub fn hunk_rows(hunk: &ForgeDiffHunk) -> Vec<DiffRow> {
    let mut old_no = hunk.old_start;
    let mut new_no = hunk.new_start;
    let mut rows = Vec::new();
    for line in &hunk.lines {
        let sign = line.chars().next().unwrap_or(' ');
        let text = drawn(line.get(1..).unwrap_or(""));
        match sign {
            '+' => {
                rows.push(DiffRow::Add {
                    old: None,
                    new: new_no,
                    text,
                });
                new_no += 1
            }
            '-' => {
                rows.push(DiffRow::Del {
                    old: old_no,
                    new: None,
                    text,
                });
                old_no += 1
            }
            '\\' => {}
            _ => {
                rows.push(DiffRow::Context {
                    old: old_no,
                    new: new_no,
                    text,
                });
                old_no += 1;
                new_no += 1
            }
        }
    }
    rows
}

/// Pair deletion/addition runs beside one another; context fills both columns.
pub fn split_rows(rows: &[DiffRow]) -> Vec<SplitRow> {
    let mut paired = Vec::new();
    let mut deleted: Vec<SplitCell> = Vec::new();
    let mut added: Vec<SplitCell> = Vec::new();
    fn flush(paired: &mut Vec<SplitRow>, deleted: &mut Vec<SplitCell>, added: &mut Vec<SplitCell>) {
        for at in 0..deleted.len().max(added.len()) {
            paired.push(SplitRow {
                left: deleted.get(at).cloned(),
                right: added.get(at).cloned(),
            });
        }
        deleted.clear();
        added.clear();
    }
    for row in rows {
        match row {
            DiffRow::Del { old, text, .. } => {
                if !added.is_empty() {
                    flush(&mut paired, &mut deleted, &mut added)
                }
                deleted.push(SplitCell {
                    kind: "del",
                    no: *old,
                    text: text.clone(),
                });
            }
            DiffRow::Add { new, text, .. } => added.push(SplitCell {
                kind: "add",
                no: *new,
                text: text.clone(),
            }),
            DiffRow::Context { old, new, text } => {
                flush(&mut paired, &mut deleted, &mut added);
                paired.push(SplitRow {
                    left: Some(SplitCell {
                        kind: "context",
                        no: *old,
                        text: text.clone(),
                    }),
                    right: Some(SplitCell {
                        kind: "context",
                        no: *new,
                        text: text.clone(),
                    }),
                });
            }
        }
    }
    flush(&mut paired, &mut deleted, &mut added);
    paired
}

/// Split file text as a patch numbers it; a final line ending ends the last line.
pub fn text_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines
}

/// Whether file text is the new side the hunks describe.
pub fn matches_hunks(lines: &[String], hunks: &[ForgeDiffHunk]) -> bool {
    hunks.iter().all(|hunk| {
        let mut at = hunk.new_start.saturating_sub(1) as usize;
        for line in &hunk.lines {
            let sign = line.chars().next().unwrap_or(' ');
            if sign == '-' || sign == '\\' {
                continue;
            }
            if lines.get(at).map(String::as_str) != Some(line.get(1..).unwrap_or("")) {
                return false;
            }
            at += 1;
        }
        true
    })
}

fn ends_new_side(hunk: &ForgeDiffHunk) -> bool {
    let mut previous = "-".to_string();
    for line in &hunk.lines {
        if line.starts_with('\\') && !previous.starts_with('-') {
            return true;
        }
        previous = line.clone();
    }
    false
}

/// Lay out rows separated by collapsed unchanged gaps and lens-folded hunk runs.
pub fn segments_of(
    file: &ForgeDiffFile,
    lines: Option<&[String]>,
    open: &HashMap<usize, GapReveal>,
    folded: &HashSet<usize>,
) -> Vec<DiffSegment> {
    let mut segments = Vec::new();
    let mut rows: Vec<DiffRow> = Vec::new();
    fn flush(segments: &mut Vec<DiffSegment>, rows: &mut Vec<DiffRow>) {
        if !rows.is_empty() {
            segments.push(DiffSegment::Rows {
                rows: std::mem::take(rows),
            })
        }
    }
    fn context(rows: &mut Vec<DiffRow>, known: &[String], first: u32, last: u32, offset: i64) {
        if first == 0 || last < first {
            return;
        }
        let start = first.saturating_sub(1) as usize;
        let end = (last as usize).min(known.len());
        for (at, text) in known[start.min(end)..end].iter().enumerate() {
            let new = first + at as u32;
            rows.push(DiffRow::Context {
                old: (new as i64 + offset).max(0) as u32,
                new,
                text: drawn(text),
            });
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn gap(
        segments: &mut Vec<DiffSegment>,
        rows: &mut Vec<DiffRow>,
        file: &ForgeDiffFile,
        lines: Option<&[String]>,
        open: &HashMap<usize, GapReveal>,
        index: usize,
        from: u32,
        to: Option<u32>,
        offset: i64,
    ) {
        let edge = if index == 0 {
            GapEdge::Leading
        } else if index == file.hunks.len() {
            GapEdge::Trailing
        } else {
            GapEdge::Middle
        };
        let reveal = open.get(&index).copied();
        if lines.is_none() || to.is_none() || reveal.is_none() {
            flush(segments, rows);
            segments.push(DiffSegment::Gap {
                index,
                count: to.map(|to| to - from + 1),
                edge,
                from,
                to,
                offset,
            });
            return;
        }
        let lines = lines.expect("checked");
        let to = to.expect("checked");
        let reveal = reveal.expect("checked");
        let total = to - from + 1;
        let top = reveal.top.min(total);
        let bottom = reveal.bottom.min(total - top);
        context(rows, lines, from, from + top - 1, offset);
        if top + bottom < total {
            flush(segments, rows);
            segments.push(DiffSegment::Gap {
                index,
                count: Some(total - top - bottom),
                edge,
                from: from + top,
                to: Some(to - bottom),
                offset,
            });
        }
        context(rows, lines, to - bottom + 1, to, offset);
    }

    let mut new_end = 0u32;
    let mut old_end = 0u32;
    let mut folded_start: Option<usize> = None;
    let mut folded_count = 0usize;
    for (index, hunk) in file.hunks.iter().enumerate() {
        if folded_start.is_some() && folded.contains(&index) {
            folded_count += 1
        } else {
            if let Some(start) = folded_start.take() {
                segments.push(DiffSegment::Folded {
                    hunks: (start..start + folded_count).collect(),
                });
                folded_count = 0;
            }
            if hunk.new_start.saturating_sub(1) > new_end {
                gap(
                    &mut segments,
                    &mut rows,
                    file,
                    lines,
                    open,
                    index,
                    new_end + 1,
                    Some(hunk.new_start - 1),
                    hunk.old_start as i64 - hunk.new_start as i64,
                );
            }
            if folded.contains(&index) {
                flush(&mut segments, &mut rows);
                folded_start = Some(index);
                folded_count = 1;
            } else {
                rows.extend(hunk_rows(hunk));
            }
        }
        new_end = hunk.new_start + hunk.new_lines - 1;
        old_end = hunk.old_start + hunk.old_lines - 1;
    }
    if let Some(start) = folded_start.take() {
        segments.push(DiffSegment::Folded {
            hunks: (start..start + folded_count).collect(),
        });
    }
    if let Some(last) = file.hunks.last() {
        if file.status != ForgeDiffStatus::Added
            && file.status != ForgeDiffStatus::Deleted
            && !ends_new_side(last)
        {
            if lines.is_none() {
                gap(
                    &mut segments,
                    &mut rows,
                    file,
                    lines,
                    open,
                    file.hunks.len(),
                    new_end + 1,
                    None,
                    old_end as i64 - new_end as i64,
                );
            } else if lines.is_some_and(|known| known.len() as u32 > new_end) {
                let count = lines.map(|known| known.len() as u32);
                gap(
                    &mut segments,
                    &mut rows,
                    file,
                    lines,
                    open,
                    file.hunks.len(),
                    new_end + 1,
                    count,
                    old_end as i64 - new_end as i64,
                );
            }
        }
    }
    flush(&mut segments, &mut rows);
    segments
}

/// Widen one gap down, up, or wholly.
pub fn reveal_gap(
    open: Option<&HashMap<usize, GapReveal>>,
    index: usize,
    expansion: GapExpansion,
) -> HashMap<usize, GapReveal> {
    let mut next = open.cloned().unwrap_or_default();
    let previous = next.get(&index).copied().unwrap_or_default();
    let widened = match expansion {
        GapExpansion::All => GapReveal {
            top: u32::MAX,
            bottom: 0,
        },
        GapExpansion::Down => GapReveal {
            top: previous.top.saturating_add(EXPAND_STEP),
            ..previous
        },
        GapExpansion::Up => GapReveal {
            bottom: previous.bottom.saturating_add(EXPAND_STEP),
            ..previous
        },
    };
    next.insert(index, widened);
    next
}

/// Whether a gap still hides a line.
pub fn hides_line(
    gap_index: usize,
    count: Option<u32>,
    from: u32,
    to: Option<u32>,
    offset: i64,
    side: char,
    line: u32,
) -> bool {
    let _ = (gap_index, count);
    let at = if side == 'L' {
        line as i64 - offset
    } else {
        line as i64
    };
    at >= from as i64 && to.is_none_or(|to| at <= to as i64)
}

/// Count the rows a file's hunks draw.
pub fn drawn_lines(file: &ForgeDiffFile) -> usize {
    file.hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .filter(|line| !line.starts_with('\\'))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ForgeFileLayer;

    fn file(hunks: Vec<ForgeDiffHunk>) -> ForgeDiffFile {
        ForgeDiffFile {
            path: "x".into(),
            previous_path: None,
            status: ForgeDiffStatus::Modified,
            binary: false,
            oversized: false,
            untracked: false,
            additions: 1,
            deletions: 1,
            hunks,
            layer: ForgeFileLayer::Implementation,
            digest: String::new(),
        }
    }

    #[test]
    fn numbers_pairs_and_expands() {
        let h = ForgeDiffHunk {
            old_start: 2,
            old_lines: 2,
            new_start: 2,
            new_lines: 3,
            lines: vec![" a".into(), "-b".into(), "+c".into(), "+d".into()],
        };
        assert_eq!(hunk_rows(&h).len(), 4);
        assert_eq!(split_rows(&hunk_rows(&h)).len(), 3);
        let f = file(vec![h]);
        let segments = segments_of(&f, None, &HashMap::new(), &HashSet::new());
        assert!(matches!(segments.last(), Some(DiffSegment::Gap { .. })));
        let open = reveal_gap(None, 1, GapExpansion::Down);
        assert_eq!(open[&1].top, EXPAND_STEP);
    }
}
