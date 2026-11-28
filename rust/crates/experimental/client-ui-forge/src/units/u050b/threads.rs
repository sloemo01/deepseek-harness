//! Platform-neutral thread-list metadata, filtering, grouping, excerpts, and
//! responsive placement behavior.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::units::u044::types::{ForgeDiffFile, ForgeReviewThread, ReviewThreadSubject};
use crate::units::u048a::review_threads::{
    THREAD_FILTERS, ThreadFilter, ThreadPlace, anchor_range, in_file_order, passes_filter,
};

/// One host thread and where the shown changes place it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedThread {
    pub thread: ForgeReviewThread,
    pub place: ThreadPlace,
}

impl From<(ForgeReviewThread, ThreadPlace)> for PlacedThread {
    fn from((thread, place): (ForgeReviewThread, ThreadPlace)) -> Self {
        Self { thread, place }
    }
}

/// Translate `key`, substituting `{name}`-style fields from `values`.
pub fn thread_text(
    translate: impl Fn(&str, &HashMap<String, String>) -> String,
    key: &str,
    values: &[(&str, String)],
) -> String {
    let values = values
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect::<HashMap<_, _>>();
    translate(key, &values)
}

/// One metadata line of a thread item: placement, original position when
/// outdated, and reply count, joined by middle dots.
pub fn thread_meta(
    thread: &ForgeReviewThread,
    place: &ThreadPlace,
    translate: impl Fn(&str, &HashMap<String, String>) -> String,
) -> String {
    let replies = thread.comments.len().saturating_sub(1);
    let mut parts = Vec::new();
    let empty = HashMap::new();
    if thread.subject == ReviewThreadSubject::File {
        parts.push(translate("thread.fileLevel", &empty));
    } else if let ThreadPlace::Line {
        side,
        start_line,
        end_line,
    } = place
    {
        parts.push(anchor_range(
            *side,
            &crate::units::u044::types::ForgeAnchor {
                commit: String::new(),
                start_line: *start_line,
                end_line: *end_line,
            },
        ));
    } else if let Some(original) = &thread.original {
        let mut values = HashMap::new();
        values.insert("range".to_string(), anchor_range(thread.side, original));
        parts.push(translate("thread.originally", &values));
        values.clear();
        values.insert(
            "commit".to_string(),
            original.commit.chars().take(7).collect(),
        );
        parts.push(translate("thread.onCommit", &values));
    }
    if replies > 0 {
        let mut values = HashMap::new();
        values.insert("count".to_string(), replies.to_string());
        parts.push(translate("thread.replies", &values));
    }
    parts.join(" · ")
}

/// The first comment as one line of plain text: HTML tags removed, link targets
/// dropped, quote/heading marks removed, emphasis markers removed, whitespace folded.
pub fn plain_excerpt(body: &str) -> String {
    let html = Regex::new(r"<[^>]*>").expect("html tag regex");
    let links = Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").expect("link regex");
    let headings = Regex::new(r"(?m)^\s*(?:#{1,6}|>)\s*").expect("heading regex");
    let marks = Regex::new(r"\*\*|__|~~|`").expect("mark regex");
    let whitespace = Regex::new(r"\s+").expect("whitespace regex");
    let body = html.replace_all(body, " ");
    let body = links.replace_all(&body, "$1");
    let body = headings.replace_all(&body, "");
    let body = marks.replace_all(&body, "");
    whitespace.replace_all(&body, " ").trim().to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadGroup {
    pub path: String,
    pub entries: Vec<PlacedThread>,
}

/// Counts of every filter in thread-filter order.
pub fn thread_filter_counts(entries: &[PlacedThread]) -> Vec<(ThreadFilter, usize)> {
    THREAD_FILTERS
        .iter()
        .map(|filter| {
            (
                *filter,
                entries
                    .iter()
                    .filter(|entry| passes_filter(&entry.thread, *filter))
                    .count(),
            )
        })
        .collect()
}

/// Group filtered entries by path in changed-file tree order. Threads on paths
/// absent from the diff follow all known files and sort lexically among themselves.
pub fn thread_groups(
    entries: &[PlacedThread],
    files: &[ForgeDiffFile],
    filter: ThreadFilter,
) -> Vec<ThreadGroup> {
    let known: HashMap<&str, (usize, &ForgeDiffFile)> = files
        .iter()
        .enumerate()
        .map(|(index, file)| (file.path.as_str(), (index, file)))
        .collect();
    let mut by_path: HashMap<String, Vec<PlacedThread>> = HashMap::new();
    for entry in entries {
        if !passes_filter(&entry.thread, filter) {
            continue;
        }
        by_path
            .entry(entry.thread.path.clone())
            .or_default()
            .push(entry.clone());
    }
    let mut groups: Vec<(String, Vec<PlacedThread>)> = by_path.into_iter().collect();
    groups.sort_by(|(a, _), (b, _)| {
        let position = |path: &str| known.get(path).map_or(files.len(), |(index, _)| *index);
        position(a).cmp(&position(b)).then_with(|| a.cmp(b))
    });
    groups
        .into_iter()
        .map(|(path, entries)| {
            let file = known.get(path.as_str()).map(|(_, file)| *file);
            let entries = in_file_order(&entries, file, |entry| &entry.place);
            ThreadGroup { path, entries }
        })
        .collect()
}

/// Responsive forms of the list at the exact CSS container breakpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadListLayout {
    /// At least 1040px: docked 320px column beside the files.
    Docked,
    /// Under 1040px: absolute overlay, at most 340px and 40px narrower than the view.
    Covering,
    /// Under 480px: takes the files' whole width, without a scrim.
    FullWidth,
}

pub fn thread_list_layout(container_width: f32) -> ThreadListLayout {
    if container_width < 480.0 {
        ThreadListLayout::FullWidth
    } else if container_width < 1040.0 {
        ThreadListLayout::Covering
    } else {
        ThreadListLayout::Docked
    }
}

impl ThreadListLayout {
    pub fn covers_files(self) -> bool {
        self != ThreadListLayout::Docked
    }

    pub fn width(self, container_width: f32) -> f32 {
        match self {
            Self::Docked => 320.0,
            Self::Covering => (container_width - 40.0).min(340.0),
            Self::FullWidth => container_width,
        }
    }
}

/// Whether the narrow-view focus claim has been consumed.
#[derive(Clone, Debug, Default)]
pub struct ThreadListFocus {
    pub claimed: bool,
}

impl ThreadListFocus {
    /// The owner reports `claim` once; only a covering list takes focus.
    pub fn claim(&mut self, claim: bool, layout: ThreadListLayout) -> bool {
        if !claim || self.claimed {
            return false;
        }
        self.claimed = true;
        layout.covers_files()
    }
}

/// Collect paths present in a grouped list, used by render adapters for stable keys.
pub fn grouped_paths(groups: &[ThreadGroup]) -> HashSet<&str> {
    groups.iter().map(|group| group.path.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{DiffSide, ForgeAnchor};

    #[test]
    fn excerpt_is_plain_single_line_text() {
        assert_eq!(
            plain_excerpt("# Hello **bold** [link](https://x)\n> quote `code` <b>html</b>"),
            "Hello bold link quote code html"
        );
    }

    #[test]
    fn responsive_breakpoints_match_css() {
        assert_eq!(thread_list_layout(1040.0), ThreadListLayout::Docked);
        assert_eq!(thread_list_layout(1039.0), ThreadListLayout::Covering);
        assert_eq!(thread_list_layout(479.0), ThreadListLayout::FullWidth);
        assert_eq!(ThreadListLayout::Covering.width(500.0), 340.0);
        assert_eq!(ThreadListLayout::Covering.width(700.0), 340.0);
    }

    #[test]
    fn meta_uses_original_anchor_when_outdated() {
        let thread = ForgeReviewThread {
            id: "t".into(),
            path: "x".into(),
            side: DiffSide::R,
            subject: ReviewThreadSubject::Line,
            current: None,
            original: Some(ForgeAnchor {
                commit: "1234567890".into(),
                start_line: 3,
                end_line: 5,
            }),
            diff_hunk: None,
            resolved: false,
            viewer_can_reply: true,
            viewer_can_resolve: true,
            comments: vec![],
        };
        let text = thread_meta(&thread, &ThreadPlace::Outdated, |key, values| {
            let mut out = key.to_string();
            for (k, v) in values {
                out.push_str(&format!(":{k}={v}"));
            }
            out
        });
        assert!(text.contains("thread.originally"));
        assert!(text.contains("1234567"));
    }
}
