//! Reads the review threads of the change request a changes view shows and
//! places them in its files. The React oracle drives reads through effect
//! timing; this port keeps the exact state transitions in a platform-neutral
//! reducer the native shell drives.

use std::collections::HashMap;

use super::review_threads::{ThreadPlace, ThreadView, place_thread};
use crate::units::u044::types::{ForgeReviewData, ForgeReviewThread};

/// The last threads read and why the latest read failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadReadState {
    /// Threads of the last successful read for the URL, at any head, or None.
    pub review: Option<ForgeReviewData>,
    /// Message of the latest failed read, or None, also when the provider cannot read reviews.
    pub failure: Option<String>,
}

/// Outcome of one thread read, mirroring the transport's `RemoteResult`.
pub enum ThreadReadResult {
    Ok(ForgeReviewData),
    Failed { code: String, message: String },
}

/// Reducer of the changes view's thread reads. A read refused because the head
/// moved keeps the previous threads; the next status names the new head and
/// reads again. The first read after a refresh asks the host to skip the
/// threads it keeps, which a resolved thread leaves unchanged.
#[derive(Clone, Debug, Default)]
pub struct ThreadRead {
    /// URL of the change request the state belongs to.
    url: Option<String>,
    state: ThreadReadState,
    /// Attempt of the last read started; a changed attempt makes the next read fresh.
    read_attempt: Option<u64>,
}

impl ThreadRead {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the next read skips the threads the host keeps, and records the attempt.
    pub fn begin_read(&mut self, attempt: u64) -> bool {
        let fresh = self.read_attempt.is_some_and(|seen| seen != attempt);
        self.read_attempt = Some(attempt);
        fresh
    }

    /// Apply the outcome of a read of `url` that was not aborted.
    pub fn apply(&mut self, url: &str, result: ThreadReadResult) {
        match result {
            ThreadReadResult::Ok(review) => {
                self.url = Some(url.to_string());
                self.state = ThreadReadState {
                    review: Some(review),
                    failure: None,
                };
            }
            ThreadReadResult::Failed { code, message } => {
                if code == "forgePanel/stale-head" {
                    return;
                }
                let review = if self.url.as_deref() == Some(url) {
                    self.state.review.take()
                } else {
                    None
                };
                self.url = Some(url.to_string());
                self.state = ThreadReadState {
                    review,
                    failure: if code == "forgePanel/review-unsupported" {
                        None
                    } else {
                        Some(message)
                    },
                };
            }
        }
    }

    /// The state a view of `url` shows: nothing while the reads belong to another URL.
    pub fn shown(&self, url: &str) -> ThreadReadState {
        if self.url.as_deref() == Some(url) {
            self.state.clone()
        } else {
            ThreadReadState::default()
        }
    }
}

/// Threads of one file grouped by where they show, and how many of them are unresolved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlacedFileThreads {
    pub lines: Vec<(ForgeReviewThread, ThreadPlace)>,
    pub file: Vec<ForgeReviewThread>,
    pub outdated: Vec<ForgeReviewThread>,
    pub unresolved: u32,
}

/// One thread and where the shown changes place it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacedThread {
    pub thread: ForgeReviewThread,
    pub place: ThreadPlace,
}

/// Every thread with its place and the threads of each file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlacedThreads {
    /// Every thread in host order with its place.
    pub entries: Vec<PlacedThread>,
    /// Threads of each path.
    pub files: HashMap<String, PlacedFileThreads>,
    /// Unresolved threads by path, for the file tree.
    pub unresolved: HashMap<String, u32>,
}

/// Place the threads of a review in the shown changes.
pub fn place_threads(review: Option<&ForgeReviewData>, view: Option<&ThreadView>) -> PlacedThreads {
    let (Some(review), Some(view)) = (review, view) else {
        return PlacedThreads::default();
    };
    let mut result = PlacedThreads::default();
    for thread in &review.threads {
        let place = place_thread(thread, view);
        result.entries.push(PlacedThread {
            thread: thread.clone(),
            place: place.clone(),
        });
        let group = result.files.entry(thread.path.clone()).or_default();
        match &place {
            ThreadPlace::Line { .. } => group.lines.push((thread.clone(), place.clone())),
            ThreadPlace::File => group.file.push(thread.clone()),
            ThreadPlace::Outdated => group.outdated.push(thread.clone()),
            ThreadPlace::Elsewhere => {}
        }
        if !thread.resolved {
            group.unresolved += 1;
            result
                .unresolved
                .insert(thread.path.clone(), group.unresolved);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{DiffSide, ForgeAnchor, ReviewThreadSubject};

    fn data(head: &str) -> ForgeReviewData {
        ForgeReviewData {
            head_sha: head.into(),
            viewer: None,
            threads: vec![],
            truncated: false,
            pending_review: None,
            viewer_can_review: true,
            review_events: vec![],
        }
    }

    #[test]
    fn successful_read_replaces_state() {
        let mut read = ThreadRead::new();
        read.apply("u", ThreadReadResult::Ok(data("h")));
        let shown = read.shown("u");
        assert_eq!(
            shown.review.as_ref().map(|r| r.head_sha.as_str()),
            Some("h")
        );
        assert!(shown.failure.is_none());
        assert!(read.shown("other").review.is_none());
    }

    #[test]
    fn stale_head_keeps_previous_threads() {
        let mut read = ThreadRead::new();
        read.apply("u", ThreadReadResult::Ok(data("h")));
        read.apply(
            "u",
            ThreadReadResult::Failed {
                code: "forgePanel/stale-head".into(),
                message: "moved".into(),
            },
        );
        assert!(read.shown("u").review.is_some());
        assert!(read.shown("u").failure.is_none());
    }

    #[test]
    fn unsupported_clears_failure_but_keeps_review_of_same_url() {
        let mut read = ThreadRead::new();
        read.apply("u", ThreadReadResult::Ok(data("h")));
        read.apply(
            "u",
            ThreadReadResult::Failed {
                code: "forgePanel/review-unsupported".into(),
                message: "no".into(),
            },
        );
        let shown = read.shown("u");
        assert!(shown.review.is_some());
        assert!(shown.failure.is_none());
    }

    #[test]
    fn failure_of_another_url_drops_review() {
        let mut read = ThreadRead::new();
        read.apply("u", ThreadReadResult::Ok(data("h")));
        read.apply(
            "v",
            ThreadReadResult::Failed {
                code: "forgePanel/unavailable".into(),
                message: "down".into(),
            },
        );
        let shown = read.shown("v");
        assert!(shown.review.is_none());
        assert_eq!(shown.failure.as_deref(), Some("down"));
    }

    #[test]
    fn freshness_tracks_attempt_changes() {
        let mut read = ThreadRead::new();
        assert!(!read.begin_read(1));
        assert!(read.begin_read(2));
        assert!(!read.begin_read(2));
    }

    #[test]
    fn placement_groups_and_counts_unresolved() {
        fn thread(path: &str, line: u32, resolved: bool) -> ForgeReviewThread {
            ForgeReviewThread {
                id: format!("t{line}"),
                path: path.into(),
                side: DiffSide::R,
                subject: ReviewThreadSubject::Line,
                current: Some(ForgeAnchor {
                    commit: "h".into(),
                    start_line: line,
                    end_line: line,
                }),
                original: None,
                diff_hunk: None,
                resolved,
                viewer_can_reply: true,
                viewer_can_resolve: true,
                comments: vec![],
            }
        }
        let mut review = data("h");
        review.threads = vec![
            thread("a", 1, false),
            thread("a", 2, true),
            thread("b", 3, false),
        ];
        let view = ThreadView {
            head: "h".into(),
            end: "h".into(),
            commits: None,
        };
        let placed = place_threads(Some(&review), Some(&view));
        assert_eq!(placed.entries.len(), 3);
        assert_eq!(placed.files["a"].lines.len(), 2);
        assert_eq!(placed.files["a"].unresolved, 1);
        assert_eq!(placed.unresolved.get("a"), Some(&1));
        assert_eq!(placed.unresolved.get("b"), Some(&1));
        assert!(place_threads(None, Some(&view)).entries.is_empty());
    }
}
