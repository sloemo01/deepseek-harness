//! Where the changes view shows each review thread of a change request, the
//! order a file shows them in, which threads each filter of the thread list
//! keeps, and the composer quote of a whole thread.

use crate::units::u044::types::{
    DiffSide, ForgeAnchor, ForgeCommitRange, ForgeDiffFile, ForgeReviewThread, ReviewThreadSubject,
};
use crate::units::u048a::diff_rows::{DiffRow, hunk_rows};

/// A composer's display of a quote, mirroring the primitives' `QuoteSummary`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuoteSummary {
    pub label: String,
    pub title: String,
    pub detail: String,
    pub body: String,
}

/// The changes a view shows, which decides where a thread can sit.
pub struct ThreadView {
    /// Head commit the threads were read at.
    pub head: String,
    /// Commit the shown changes end at: the head, or the last chosen commit.
    pub end: String,
    /// Chosen consecutive commits, or None for the whole change request.
    pub commits: Option<ForgeCommitRange>,
}

/// Where a thread shows in the changes view: on lines of one side, at the top
/// of its file, in its file's outdated section, or nowhere in the file because
/// the chosen commits do not hold the lines it is on.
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

/// One filter of the thread list: the threads by whether they are resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadFilter {
    Unresolved,
    Resolved,
    All,
}

/// Filters of the thread list in display order.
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

/// Place a thread in a view. The whole change request shows a thread at its
/// position on the head. Chosen commits show only a new-side thread whose lines
/// number the file at the last chosen commit: its position on the head when the
/// commits end at the head, else the lines it was written on at that commit.
/// The old side of chosen commits starts at the parent of the first commit,
/// which no thread position numbers.
pub fn place_thread(thread: &ForgeReviewThread, view: &ThreadView) -> ThreadPlace {
    if thread.subject == ReviewThreadSubject::File {
        return ThreadPlace::File;
    }
    if view.commits.is_none() {
        return thread
            .current
            .as_ref()
            .map_or(ThreadPlace::Outdated, |anchor| {
                on_lines(thread.side, anchor)
            });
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
pub fn anchor_range(side: DiffSide, start_line: u32, end_line: u32) -> String {
    let side = if side == DiffSide::L { 'L' } else { 'R' };
    format!(
        "{side}{start_line}{}",
        if end_line == start_line {
            String::new()
        } else {
            format!("–{end_line}")
        }
    )
}

/// Where a line of a diff file is: in the collapsed lines before a hunk or
/// after the last one, or in a hunk.
enum LineSpot<'a> {
    Gap {
        index: usize,
    },
    Hunk {
        index: usize,
        hunk: &'a crate::units::u044::types::ForgeDiffHunk,
    },
}

fn spot_of<'a>(file: &'a ForgeDiffFile, side: DiffSide, line: u32) -> LineSpot<'a> {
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
            return LineSpot::Gap { index };
        }
        if line < start + count {
            return LineSpot::Hunk { index, hunk };
        }
    }
    LineSpot::Gap {
        index: file.hunks.len(),
    }
}

/// Where a line draws: twice the index of the collapsed lines that hold it, or
/// twice a hunk's index plus one with the line's row in that hunk, so rows of
/// one hunk keep their patch order across both sides.
fn row_of(file: Option<&ForgeDiffFile>, side: DiffSide, line: u32) -> (u32, u32) {
    let Some(file) = file else { return (0, line) };
    match spot_of(file, side, line) {
        LineSpot::Gap { index } => (2 * index as u32, line),
        LineSpot::Hunk { index, hunk } => {
            let row = hunk_rows(hunk)
                .iter()
                .position(|row| {
                    let number = match row {
                        DiffRow::Add { new, .. } => Some(*new).filter(|_| side == DiffSide::R),
                        DiffRow::Del { old, .. } => Some(*old).filter(|_| side == DiffSide::L),
                        DiffRow::Context { old, new, .. } => {
                            Some(if side == DiffSide::L { *old } else { *new })
                        }
                    };
                    number == Some(line)
                })
                .unwrap_or(0);
            (2 * index as u32 + 1, row as u32)
        }
    }
}

fn rank(place: &ThreadPlace, file: Option<&ForgeDiffFile>) -> (u32, u32, u32) {
    match place {
        ThreadPlace::File => (0, 0, 0),
        ThreadPlace::Line { side, end_line, .. } => {
            let (group, row) = row_of(file, *side, *end_line);
            (1, group, row)
        }
        ThreadPlace::Outdated => (2, 0, 0),
        ThreadPlace::Elsewhere => (3, 0, 0),
    }
}

/// Order a file's threads as its section shows them: threads on the whole file,
/// then threads on lines by the row of their last line, then outdated threads,
/// then threads the chosen commits do not show. Threads on unchanged lines sort
/// by the collapsed lines that hold them.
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

/// Whether a thread passes a filter of the thread list.
pub fn passes_filter(thread: &ForgeReviewThread, filter: ThreadFilter) -> bool {
    match filter {
        ThreadFilter::Unresolved => !thread.resolved,
        ThreadFilter::Resolved => thread.resolved,
        ThreadFilter::All => true,
    }
}

/// Lines of a recorded diff hunk shown before its last line, beside the lines the thread is on.
pub const EXCERPT_CONTEXT: usize = 3;

/// Cut a recorded diff hunk to its header and the lines that end it: the
/// thread's lines on its side plus a few before. Hosts record the hunk up to
/// the thread's last line.
pub fn hunk_excerpt(hunk: &str, side: DiffSide, lines: usize) -> (Option<String>, Vec<String>) {
    let header = if hunk.starts_with("@@") {
        Some(hunk.split('\n').next().unwrap_or_default().to_string())
    } else {
        None
    };
    let body = if let Some(header) = &header {
        hunk.strip_prefix(header.as_str())
            .and_then(|rest| rest.strip_prefix('\n'))
            .unwrap_or("")
    } else {
        hunk
    };
    let other = if side == DiffSide::L { '+' } else { '-' };
    let mut kept: Vec<String> = Vec::new();
    let mut wanted = lines + EXCERPT_CONTEXT;
    for line in body.split('\n').rev() {
        if wanted == 0 {
            break;
        }
        kept.push(line.to_string());
        if !line.starts_with(other) {
            wanted -= 1;
        }
    }
    kept.reverse();
    (header, kept)
}

/// Describe a composer quote of a thread by its file, range, and first comment.
pub fn thread_quote_summary(thread: &ForgeReviewThread, range: Option<&str>) -> QuoteSummary {
    let name = thread.path.rsplit('/').next().unwrap_or(&thread.path);
    QuoteSummary {
        label: match range {
            None => name.to_string(),
            Some(range) => format!("{name} {range}"),
        },
        title: thread.path.clone(),
        detail: range.unwrap_or(&thread.path).to_string(),
        body: thread
            .comments
            .first()
            .map(|comment| comment.body.clone())
            .unwrap_or_default(),
    }
}

fn fence_for(text: &str) -> String {
    let mut longest = 0usize;
    let mut run = 0usize;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat(3usize.max(longest + 1))
}

/// Format a whole thread for the ordinary, logged user message. Comment bodies
/// are quoted line by line, so their Markdown cannot add headings to the message.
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
    // Old-side lines number the file at the diff's base, so the quote names the
    // commit only as where that diff ends.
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
    let mut state = if thread.resolved {
        "resolved"
    } else {
        "unresolved"
    }
    .to_string();
    if thread.subject == ReviewThreadSubject::Line && thread.current.is_none() {
        state.push_str(", outdated");
    }
    let hunk_text = thread
        .diff_hunk
        .as_deref()
        .map(|diff| {
            let fence = fence_for(diff);
            format!("Diff hunk:\n{fence}diff\n{diff}\n{fence}\n")
        })
        .unwrap_or_default();
    // A blank comment line becomes a bare `>` and comments follow one another
    // without blank lines, since the composer quotes every line of the reference again.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeCommentAuthor, ForgeReviewComment};

    fn thread(subject: ReviewThreadSubject, side: DiffSide) -> ForgeReviewThread {
        ForgeReviewThread {
            id: "t".into(),
            path: "src/a.ts".into(),
            side,
            subject,
            current: None,
            original: None,
            diff_hunk: None,
            resolved: false,
            viewer_can_reply: true,
            viewer_can_resolve: true,
            comments: vec![],
        }
    }

    fn anchor(commit: &str, start: u32, end: u32) -> ForgeAnchor {
        ForgeAnchor {
            commit: commit.into(),
            start_line: start,
            end_line: end,
        }
    }

    #[test]
    fn whole_request_places_current_or_outdated() {
        let view = ThreadView {
            head: "h".into(),
            end: "h".into(),
            commits: None,
        };
        let mut t = thread(ReviewThreadSubject::Line, DiffSide::R);
        t.current = Some(anchor("h", 3, 5));
        assert_eq!(
            place_thread(&t, &view),
            ThreadPlace::Line {
                side: DiffSide::R,
                start_line: 3,
                end_line: 5
            }
        );
        t.current = None;
        assert_eq!(place_thread(&t, &view), ThreadPlace::Outdated);
        assert_eq!(
            place_thread(&thread(ReviewThreadSubject::File, DiffSide::R), &view),
            ThreadPlace::File
        );
    }

    #[test]
    fn chosen_commits_place_new_side_at_end_or_original() {
        let commits = ForgeCommitRange {
            from: "a".into(),
            to: "b".into(),
        };
        let at_head = ThreadView {
            head: "b".into(),
            end: "b".into(),
            commits: Some(commits.clone()),
        };
        let mut t = thread(ReviewThreadSubject::Line, DiffSide::R);
        t.current = Some(anchor("b", 3, 3));
        assert!(matches!(
            place_thread(&t, &at_head),
            ThreadPlace::Line { .. }
        ));
        let earlier = ThreadView {
            head: "c".into(),
            end: "b".into(),
            commits: Some(commits),
        };
        t.original = Some(anchor("b", 2, 2));
        assert_eq!(
            place_thread(&t, &earlier),
            ThreadPlace::Line {
                side: DiffSide::R,
                start_line: 2,
                end_line: 2
            }
        );
        t.original = Some(anchor("z", 2, 2));
        assert_eq!(place_thread(&t, &earlier), ThreadPlace::Elsewhere);
    }

    #[test]
    fn anchor_range_names_single_and_span() {
        assert_eq!(anchor_range(DiffSide::R, 12, 12), "R12");
        assert_eq!(anchor_range(DiffSide::L, 3, 5), "L3–5");
    }

    #[test]
    fn excerpt_keeps_header_and_side_lines() {
        let hunk = "@@ -1,4 +1,4 @@\n a\n-b\n+c\n d";
        let (header, lines) = hunk_excerpt(hunk, DiffSide::R, 1);
        assert_eq!(header.as_deref(), Some("@@ -1,4 +1,4 @@"));
        assert!(lines.len() <= 1 + EXCERPT_CONTEXT + 1);
        assert_eq!(lines.last().map(String::as_str), Some(" d"));
    }

    #[test]
    fn quote_summary_names_file_range_and_first_comment() {
        let mut t = thread(ReviewThreadSubject::Line, DiffSide::R);
        t.comments.push(ForgeReviewComment {
            id: "c".into(),
            author: Some(ForgeCommentAuthor {
                login: "mona".into(),
                avatar_url: None,
                bot: false,
            }),
            body: "why".into(),
            created_at: "2026-01-01".into(),
            pending: false,
            url: None,
            viewer_can_edit: false,
            viewer_can_delete: false,
        });
        let summary = thread_quote_summary(&t, Some("R3–5"));
        assert_eq!(summary.label, "a.ts R3–5");
        assert_eq!(summary.title, "src/a.ts");
        assert_eq!(summary.detail, "R3–5");
        assert_eq!(summary.body, "why");
        assert_eq!(thread_quote_summary(&t, None).detail, "src/a.ts");
    }

    #[test]
    fn formats_thread_quote_with_state_and_comments() {
        let mut t = thread(ReviewThreadSubject::Line, DiffSide::R);
        t.current = Some(anchor("deadbeef", 3, 5));
        t.diff_hunk = Some("@@ x\n```code```".into());
        t.comments.push(ForgeReviewComment {
            id: "c".into(),
            author: None,
            body: "line one\n\nline two".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            pending: false,
            url: Some("https://x/c".into()),
            viewer_can_edit: false,
            viewer_can_delete: false,
        });
        let quote = format_thread_quote(&t, "https://x/pr", 2);
        assert!(quote.starts_with("## Review Thread 2\nFile: src/a.ts\nSide: R\nLines: 3-5\nCommit: deadbeef\nState: unresolved\nSource: https://x/c\n"));
        assert!(quote.contains("````diff\n@@ x\n```code```\n````"));
        assert!(
            quote.contains("Unknown author (2026-01-01T00:00:00Z):\n> line one\n>\n> line two")
        );
    }
}
