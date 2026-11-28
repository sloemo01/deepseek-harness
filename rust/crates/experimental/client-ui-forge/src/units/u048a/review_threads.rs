//! Placement, ordering, filtering, excerpts, and composer formatting of review threads.

use super::diff_rows::hunk_rows;
use crate::units::u044::types::{
    DiffSide, ForgeAnchor, ForgeCommitRange, ForgeDiffFile, ForgeReviewThread, ReviewThreadSubject,
};

pub struct ThreadView {
    pub head: String,
    pub end: String,
    pub commits: Option<ForgeCommitRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadPlace {
    Line {
        side: DiffSide,
        start_line: u32,
        end_line: u32,
    },
    File,
    Outdated,
    Elsewhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadFilter {
    Unresolved,
    Resolved,
    All,
}
pub const THREAD_FILTERS: [ThreadFilter; 3] = [
    ThreadFilter::Unresolved,
    ThreadFilter::Resolved,
    ThreadFilter::All,
];

fn on_lines(side: DiffSide, anchor: &ForgeAnchor) -> ThreadPlace {
    ThreadPlace::Line {
        side,
        start_line: anchor.start_line,
        end_line: anchor.end_line,
    }
}

/// Place a thread in the shown whole-request or chosen-commit view.
pub fn place_thread(thread: &ForgeReviewThread, view: &ThreadView) -> ThreadPlace {
    if thread.subject == ReviewThreadSubject::File {
        return ThreadPlace::File;
    }
    if view.commits.is_none() {
        return thread
            .current
            .as_ref()
            .map_or(ThreadPlace::Outdated, |a| on_lines(thread.side, a));
    }
    if thread.side == DiffSide::R && thread.current.is_some() && view.end == view.head {
        return on_lines(DiffSide::R, thread.current.as_ref().expect("checked"));
    }
    if thread.side == DiffSide::R
        && thread
            .original
            .as_ref()
            .is_some_and(|original| original.commit == view.end)
    {
        return on_lines(DiffSide::R, thread.original.as_ref().expect("checked"));
    }
    if thread.current.is_none() {
        ThreadPlace::Outdated
    } else {
        ThreadPlace::Elsewhere
    }
}

/// Name a side and lines, such as `R12` or `L3–5`.
pub fn anchor_range(side: DiffSide, anchor: &ForgeAnchor) -> String {
    let side = if side == DiffSide::L { 'L' } else { 'R' };
    format!(
        "{side}{}{}",
        anchor.start_line,
        if anchor.end_line == anchor.start_line {
            String::new()
        } else {
            format!("–{}", anchor.end_line)
        }
    )
}

enum LineSpot {
    Gap { index: usize },
    Hunk { index: usize, row: usize },
}
fn row_of(file: Option<&ForgeDiffFile>, side: DiffSide, line: u32) -> (u32, u32) {
    let Some(file) = file else { return (0, line) };
    let mut spot = LineSpot::Gap {
        index: file.hunks.len(),
    };
    for (index, hunk) in file.hunks.iter().enumerate() {
        let start = if side == DiffSide::L {
            hunk.old_start
        } else {
            hunk.new_start
        };
        let count = if side == DiffSide::L {
            hunk.old_lines
        } else {
            hunk.new_lines
        };
        if line < start {
            spot = LineSpot::Gap { index };
            break;
        }
        if line < start + count {
            let row = hunk_rows(hunk)
                .iter()
                .position(|row| {
                    let number = match row {
                        super::diff_rows::DiffRow::Add { new, .. } => {
                            Some(*new).filter(|_| side == DiffSide::R)
                        }
                        super::diff_rows::DiffRow::Del { old, .. } => {
                            Some(*old).filter(|_| side == DiffSide::L)
                        }
                        super::diff_rows::DiffRow::Context { old, new, .. } => {
                            Some(if side == DiffSide::L { *old } else { *new })
                        }
                    };
                    number == Some(line)
                })
                .unwrap_or(0);
            spot = LineSpot::Hunk { index, row };
            break;
        }
    }
    match spot {
        LineSpot::Gap { index } => (2 * index as u32, line),
        LineSpot::Hunk { index, row } => (2 * index as u32 + 1, row as u32),
    }
}

fn rank(place: &ThreadPlace, file: Option<&ForgeDiffFile>) -> (u32, u32, u32) {
    match place {
        ThreadPlace::File => (0, 0, 0),
        ThreadPlace::Line { side, end_line, .. } => {
            let (a, b) = row_of(file, *side, *end_line);
            (1, a, b)
        }
        ThreadPlace::Outdated => (2, 0, 0),
        ThreadPlace::Elsewhere => (3, 0, 0),
    }
}

/// Order threads as a file section shows them.
pub fn in_file_order<T: Clone>(
    items: &[T],
    file: Option<&ForgeDiffFile>,
    place_of: impl Fn(&T) -> &ThreadPlace,
) -> Vec<T> {
    let mut keyed: Vec<((u32, u32, u32), T)> = items
        .iter()
        .cloned()
        .map(|item| (rank(place_of(&item), file), item))
        .collect();
    keyed.sort_by_key(|(rank, _)| *rank);
    keyed.into_iter().map(|(_, item)| item).collect()
}

/// Whether a thread passes a thread-list filter.
pub fn passes_filter(thread: &ForgeReviewThread, filter: ThreadFilter) -> bool {
    match filter {
        ThreadFilter::Unresolved => !thread.resolved,
        ThreadFilter::Resolved => thread.resolved,
        ThreadFilter::All => true,
    }
}

pub const EXCERPT_CONTEXT: usize = 3;

/// Cut a recorded diff hunk to its header and the lines that end it.
pub fn hunk_excerpt(hunk: &str, side: DiffSide, lines: usize) -> (Option<String>, Vec<String>) {
    let header = hunk
        .starts_with("@@")
        .then(|| hunk.split('\n').next().unwrap_or_default().to_string());
    let body = if let Some(header) = &header {
        hunk.strip_prefix(header)
            .and_then(|rest| rest.strip_prefix('\n'))
            .unwrap_or("")
    } else {
        hunk
    };
    let other = if side == DiffSide::L { '+' } else { '-' };
    let mut kept = Vec::new();
    let mut wanted = lines + EXCERPT_CONTEXT;
    for line in body.lines().rev() {
        if wanted == 0 {
            break;
        }
        kept.push(line.to_string());
        if !line.starts_with(other) {
            wanted -= 1
        }
    }
    kept.reverse();
    (header, kept)
}

fn fence_for(text: &str) -> String {
    let mut longest = 0usize;
    let mut run = 0usize;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run)
        } else {
            run = 0
        }
    }
    "`".repeat(3usize.max(longest + 1))
}

/// Format a whole thread for the ordinary, logged user message.
pub fn format_thread_quote(thread: &ForgeReviewThread, url: &str, index: usize) -> String {
    let anchor = thread.current.as_ref().or(thread.original.as_ref());
    let lines = anchor
        .map(|a| {
            if a.start_line == a.end_line {
                a.start_line.to_string()
            } else {
                format!("{}-{}", a.start_line, a.end_line)
            }
        })
        .unwrap_or_default();
    let where_text = if thread.subject == ReviewThreadSubject::File || anchor.is_none() {
        "Lines: whole file".to_string()
    } else if thread.side == DiffSide::R {
        format!(
            "Side: R\nLines: {lines}\nCommit: {}",
            anchor.expect("checked").commit
        )
    } else {
        format!(
            "Side: L (old side: the lines number the file before the pull request's changes)\nLines: {lines}\nDiff head: {}",
            anchor.expect("checked").commit
        )
    };
    let state = if thread.resolved {
        "resolved"
    } else {
        "unresolved"
    }
    .to_string()
        + if thread.subject == ReviewThreadSubject::Line && thread.current.is_none() {
            ", outdated"
        } else {
            ""
        };
    let hunk_text = thread
        .diff_hunk
        .as_deref()
        .map(|diff| {
            let fence = fence_for(diff);
            format!("Diff hunk:\n{fence}diff\n{diff}\n{fence}\n")
        })
        .unwrap_or_default();
    let comments = thread
        .comments
        .iter()
        .map(|comment| {
            let author = comment
                .author
                .as_ref()
                .map(|a| format!("@{}", a.login))
                .unwrap_or_else(|| "Unknown author".into());
            let body = comment
                .body
                .split('\n')
                .map(|line| {
                    if line.trim().is_empty() {
                        ">".to_string()
                    } else {
                        format!("> {line}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!("{author} ({}):\n{body}", comment.created_at)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let link = thread
        .comments
        .first()
        .and_then(|c| c.url.as_deref())
        .unwrap_or(url);
    format!(
        "## Review Thread {index}\nFile: {}\n{where_text}\nState: {state}\nSource: {link}\n{hunk_text}Comments:\n{comments}",
        thread.path
    )
}
