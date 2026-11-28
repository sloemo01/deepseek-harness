//! Frozen line selections shared by the diff UI, composer references, and review submission.

use serde::{Deserialize, Serialize};

use super::review_threads::QuoteSummary;
use crate::units::u044::types::{DiffSide, ForgeCommitRange, ForgeDiffFile};

/// A comment on consecutive lines of one side of one displayed hunk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewComment {
    /// Repository-relative destination path, including for renamed files.
    pub path: String,
    /// Old or new side of the displayed diff.
    pub side: DiffSide,
    /// First selected line, inclusive.
    pub start_line: u32,
    /// Last selected line, inclusive.
    pub end_line: u32,
    /// Complete displayed hunk captured before subsequent file changes.
    pub hunk: String,
    /// User's plain-text comment.
    pub body: String,
}

/// The immutable source from which a comment was selected. `commits` names the
/// consecutive commits shown instead of the whole change request or `branch`
/// scope, or is None for all of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ReviewSource {
    /// Local changes in a scope. `base` names what the `branch` scope compared
    /// with for the reader, and is None for other scopes; `base_ref` identifies
    /// the comparison: the chosen ref, or None for the automatic fork point and other scopes.
    Local {
        scope: String,
        base: Option<String>,
        base_ref: Option<String>,
        commits: Option<ForgeCommitRange>,
    },
    /// A change request; `head_sha` is the commit the shown changes end at:
    /// the head, or the last chosen commit.
    Change {
        url: String,
        head_sha: String,
        commits: Option<ForgeCommitRange>,
    },
}

/// One selected range and the source the user saw.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewSelection {
    pub source: ReviewSource,
    pub comment: ReviewComment,
}

/// Capture a range only when both endpoints belong to the same displayed hunk.
pub fn select_review_lines(
    file: &ForgeDiffFile,
    side: DiffSide,
    from: u32,
    to: u32,
) -> Option<ReviewComment> {
    let start_line = from.min(to);
    let end_line = from.max(to);
    let hunk = file.hunks.iter().find(|item| {
        let start = if side == DiffSide::L {
            item.old_start
        } else {
            item.new_start
        };
        let count = if side == DiffSide::L {
            item.old_lines
        } else {
            item.new_lines
        };
        start_line >= start && end_line < start + count
    })?;
    let old_start = if hunk.old_lines == 0 {
        hunk.old_start.saturating_sub(1)
    } else {
        hunk.old_start
    };
    let new_start = if hunk.new_lines == 0 {
        hunk.new_start.saturating_sub(1)
    } else {
        hunk.new_start
    };
    Some(ReviewComment {
        path: file.path.clone(),
        side,
        start_line,
        end_line,
        body: String::new(),
        hunk: format!(
            "@@ -{old_start},{} +{new_start},{} @@\n{}",
            hunk.old_lines,
            hunk.new_lines,
            hunk.lines.join("\n")
        ),
    })
}

/// Name a comment's side and lines, such as `R12` or `L3–5`.
pub fn review_range(comment: &ReviewComment) -> String {
    let side = if comment.side == DiffSide::L {
        'L'
    } else {
        'R'
    };
    format!(
        "{side}{}{}",
        comment.start_line,
        if comment.end_line == comment.start_line {
            String::new()
        } else {
            format!("–{}", comment.end_line)
        }
    )
}

/// Describe a composer quote of a comment by its file, range, and text instead
/// of the whole message reference.
pub fn review_quote_summary(comment: &ReviewComment) -> QuoteSummary {
    let range = review_range(comment);
    QuoteSummary {
        label: format!(
            "{} {range}",
            comment.path.rsplit('/').next().unwrap_or(&comment.path)
        ),
        title: comment.path.clone(),
        detail: range,
        body: comment.body.clone(),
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

fn commits_text(commits: &Option<ForgeCommitRange>) -> String {
    match commits {
        None => String::new(),
        Some(range) => format!(
            "\nCommits: {}",
            if range.from == range.to {
                range.from.clone()
            } else {
                format!("{}^..{}", range.from, range.to)
            }
        ),
    }
}

/// Format a frozen reference for the ordinary, logged user message.
pub fn format_review_comment(selection: &ReviewSelection, index: usize) -> String {
    let ReviewSelection { source, comment } = selection;
    let range = if comment.start_line == comment.end_line {
        comment.start_line.to_string()
    } else {
        format!("{}-{}", comment.start_line, comment.end_line)
    };
    // A longer fence keeps code containing Markdown fences inside the quoted hunk.
    let fence = fence_for(&comment.hunk);
    let commits = commits_text(match source {
        ReviewSource::Local { commits, .. } => commits,
        ReviewSource::Change { commits, .. } => commits,
    });
    let origin = match source {
        ReviewSource::Change { url, head_sha, .. } => {
            format!("Source: {url}\nCommit: {head_sha}{commits}")
        }
        ReviewSource::Local { scope, base, .. } => format!(
            "Source: Local ({scope}){}",
            base.as_deref()
                .map(|base| format!("\nBase: {base}"))
                .unwrap_or_default()
        ),
    };
    let side = if comment.side == DiffSide::L {
        'L'
    } else {
        'R'
    };
    format!(
        "## User Comment {index}\nFile: {}\nSide: {side}\nLines: {range}\n{origin}\nDiff hunk:\n{fence}diff\n{}\n{fence}\nComment:\n{}",
        comment.path, comment.hunk, comment.body
    )
}

/// Check whether the current diff still contains the captured range and hunk.
pub fn review_matches(
    selection: &ReviewSelection,
    source: &ReviewSource,
    file: &ForgeDiffFile,
) -> bool {
    if let ReviewSource::Change { head_sha, .. } = &selection.source {
        if !matches!(source, ReviewSource::Change { head_sha: current, .. } if current == head_sha)
        {
            return false;
        }
    }
    let comment = &selection.comment;
    select_review_lines(file, comment.side, comment.start_line, comment.end_line)
        .is_some_and(|found| found.hunk == comment.hunk)
}

/// Copy of the quote actions: the button, the tag of a quoted comment, and the
/// failure, which the review page renames.
pub struct QuoteCopy {
    /// Text of the button that quotes a comment or thread.
    pub add: &'static str,
    /// Tag of a comment that was quoted.
    pub added: &'static str,
    /// Message when the quote was refused.
    pub failed: &'static str,
}

/// The quote copy of the right-sidebar changes tab, which quotes into the session's input.
pub const INPUT_QUOTE_COPY: QuoteCopy = QuoteCopy {
    add: "review.addToInput",
    added: "review.quoted",
    failed: "review.inputFailed",
};

/// Report the outcome of a settled quote; a rejected quote counts as refused.
/// The boolean model of the native port: the caller drives async settlement and
/// invokes this with the outcome.
pub fn settle_quote_outcome(result: Option<bool>, done: impl FnOnce(bool)) {
    // `None` models a rejected promise.
    done(result.unwrap_or(false));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeDiffHunk, ForgeDiffStatus, ForgeFileLayer};

    fn file() -> ForgeDiffFile {
        ForgeDiffFile {
            path: "x".into(),
            previous_path: None,
            status: ForgeDiffStatus::Modified,
            binary: false,
            oversized: false,
            untracked: false,
            additions: 1,
            deletions: 1,
            hunks: vec![ForgeDiffHunk {
                old_start: 1,
                old_lines: 1,
                new_start: 1,
                new_lines: 2,
                lines: vec!["-a".into(), "+b".into(), "+c".into()],
            }],
            layer: ForgeFileLayer::Implementation,
            digest: String::new(),
        }
    }

    #[test]
    fn captures_range_within_one_hunk() {
        let file = file();
        let comment = select_review_lines(&file, DiffSide::R, 2, 1).unwrap();
        assert_eq!(comment.start_line, 1);
        assert_eq!(comment.end_line, 2);
        assert_eq!(review_range(&comment), "R1–2");
        assert!(comment.hunk.starts_with("@@ -1,1 +1,2 @@\n-a\n+b\n+c"));
        assert!(select_review_lines(&file, DiffSide::R, 3, 4).is_none());
        assert!(select_review_lines(&file, DiffSide::L, 1, 2).is_none());
    }

    #[test]
    fn zero_line_side_numbers_from_start_minus_one() {
        let mut file = file();
        file.hunks[0].old_lines = 0;
        file.hunks[0].old_start = 1;
        let comment = select_review_lines(&file, DiffSide::R, 1, 2).unwrap();
        assert!(comment.hunk.starts_with("@@ -0,0 +1,2 @@"));
    }

    #[test]
    fn quote_summary_uses_file_name_range_and_body() {
        let mut comment = select_review_lines(&file(), DiffSide::R, 1, 1).unwrap();
        comment.path = "src/deep/x.ts".into();
        comment.body = "note".into();
        let summary = review_quote_summary(&comment);
        assert_eq!(summary.label, "x.ts R1");
        assert_eq!(summary.title, "src/deep/x.ts");
        assert_eq!(summary.detail, "R1");
        assert_eq!(summary.body, "note");
    }

    #[test]
    fn formats_change_and_local_origins() {
        let comment = select_review_lines(&file(), DiffSide::R, 1, 2).unwrap();
        let selection = ReviewSelection {
            source: ReviewSource::Change {
                url: "https://x/pr/1".into(),
                head_sha: "abc".into(),
                commits: Some(ForgeCommitRange {
                    from: "a".into(),
                    to: "b".into(),
                }),
            },
            comment,
        };
        let text = format_review_comment(&selection, 1);
        assert!(text.contains("Source: https://x/pr/1\nCommit: abc\nCommits: a^..b"));
        let single = ReviewSelection {
            source: ReviewSource::Change {
                url: "u".into(),
                head_sha: "h".into(),
                commits: Some(ForgeCommitRange {
                    from: "a".into(),
                    to: "a".into(),
                }),
            },
            comment: selection.comment.clone(),
        };
        assert!(format_review_comment(&single, 1).contains("Commits: a\n"));
        let local = ReviewSelection {
            source: ReviewSource::Local {
                scope: "branch".into(),
                base: Some("main".into()),
                base_ref: None,
                commits: None,
            },
            comment: selection.comment.clone(),
        };
        let text = format_review_comment(&local, 1);
        assert!(text.contains("Source: Local (branch)\nBase: main"));
        assert!(!text.contains("Commits:"));
    }

    #[test]
    fn matches_only_same_head_and_hunk() {
        let file = file();
        let comment = select_review_lines(&file, DiffSide::R, 1, 2).unwrap();
        let selection = ReviewSelection {
            source: ReviewSource::Change {
                url: "u".into(),
                head_sha: "h".into(),
                commits: None,
            },
            comment,
        };
        let same = ReviewSource::Change {
            url: "u".into(),
            head_sha: "h".into(),
            commits: None,
        };
        let other = ReviewSource::Change {
            url: "u".into(),
            head_sha: "z".into(),
            commits: None,
        };
        assert!(review_matches(&selection, &same, &file));
        assert!(!review_matches(&selection, &other, &file));
    }
}
