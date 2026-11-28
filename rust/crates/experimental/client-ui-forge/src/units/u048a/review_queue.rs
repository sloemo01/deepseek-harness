//! Durable review records, pending-review drafts, and uncertain outgoing writes.

use serde::{Deserialize, Serialize};

use super::review::{ReviewSelection, ReviewSource};
use crate::units::u044::types::{ForgeReviewEvent, ForgeReviewRequest};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ReviewRecord {
    Agent {
        selection: ReviewSelection,
    },
    Published {
        selection: ReviewSelection,
        url: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewThread {
    Pending {
        key: u64,
        selection: ReviewSelection,
    },
    Agent {
        key: u64,
        selection: ReviewSelection,
    },
    Published {
        key: u64,
        selection: ReviewSelection,
        url: String,
    },
}

impl ReviewThread {
    pub fn key(&self) -> u64 {
        match self {
            Self::Pending { key, .. } | Self::Agent { key, .. } | Self::Published { key, .. } => {
                *key
            }
        }
    }
    pub fn selection(&self) -> &ReviewSelection {
        match self {
            Self::Pending { selection, .. }
            | Self::Agent { selection, .. }
            | Self::Published { selection, .. } => selection,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileReviewState {
    pub threads: Vec<ReviewThread>,
    pub locked: bool,
    pub error: Option<ReviewQueueError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewQueueError {
    Load,
    Save,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewQueueState {
    pub comments: Vec<ReviewSelection>,
    #[serde(default)]
    pub records: Vec<ReviewRecord>,
    pub body: String,
    pub event: ForgeReviewEvent,
    pub uncertain: Option<ForgeReviewRequest>,
    #[serde(skip)]
    pub error: Option<ReviewQueueErrorSerde>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewQueueErrorSerde {
    Load,
    Save,
}

impl Default for ReviewQueueState {
    fn default() -> Self {
        Self {
            comments: vec![],
            records: vec![],
            body: String::new(),
            event: ForgeReviewEvent::Comment,
            uncertain: None,
            error: None,
        }
    }
}

/// Persistence boundary replacing browser `localStorage` in the native implementation.
pub trait KeyValueStore {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&mut self, key: &str, value: &str) -> Result<(), String>;
    fn remove(&mut self, key: &str) -> Result<(), String>;
}

/// One review tab's drafts and records, retained until its occurrence closes.
pub struct ReviewQueue<S: KeyValueStore> {
    key: String,
    store: S,
    closed: bool,
    state: ReviewQueueState,
    listeners: Vec<Box<dyn FnMut() + Send>>,
}

impl<S: KeyValueStore> ReviewQueue<S> {
    pub fn new(key: impl Into<String>, store: S) -> Self {
        let key = key.into();
        let (state, load_error) = match store.get(&key) {
            Some(raw) => match serde_json::from_str::<ReviewQueueState>(&raw) {
                Ok(state) => (state, false),
                Err(_) => (ReviewQueueState::default(), true),
            },
            None => (ReviewQueueState::default(), false),
        };
        let mut state = state;
        if load_error {
            state.error = Some(ReviewQueueErrorSerde::Load)
        }
        Self {
            key,
            store,
            closed: false,
            state,
            listeners: vec![],
        }
    }

    pub fn snapshot(&self) -> &ReviewQueueState {
        &self.state
    }

    pub fn subscribe(&mut self, listener: Box<dyn FnMut() + Send>) {
        self.listeners.push(listener);
    }

    fn emit(&mut self) {
        for listener in &mut self.listeners {
            listener()
        }
    }

    /// Clear this tab's records and refuse later completions.
    pub fn close(&mut self) -> bool {
        self.closed = true;
        self.state = ReviewQueueState::default();
        self.emit();
        self.listeners.clear();
        self.store.remove(&self.key).is_ok()
    }

    /// Add or replace a pending comment occurrence.
    pub fn add(&mut self, selection: ReviewSelection) -> bool {
        if self.state.uncertain.is_some() {
            return false;
        }
        if let Some(existing) = self
            .state
            .comments
            .iter_mut()
            .find(|item| same_occurrence(item, &selection))
        {
            *existing = selection;
            self.save_state()
        } else {
            self.state.comments.push(selection);
            self.save_state()
        }
    }

    /// Edit one pending occurrence by zero-based position; `None` removes it.
    pub fn edit(&mut self, index: usize, body: Option<String>) -> bool {
        if self.state.uncertain.is_some() || index >= self.state.comments.len() {
            return false;
        }
        match body {
            Some(body) => self.state.comments[index].comment.body = body,
            None => {
                self.state.comments.remove(index);
            }
        }
        self.save_state()
    }

    /// Retain an agent-supplied comment with its immutable selection.
    pub fn retain_agent(&mut self, selection: ReviewSelection) -> bool {
        if self.state.uncertain.is_some() {
            return false;
        }
        self.state.records.push(ReviewRecord::Agent { selection });
        self.save_state()
    }

    /// Remove a retained record by zero-based record position.
    pub fn remove_record(&mut self, index: usize) -> bool {
        if index >= self.state.records.len() {
            return false;
        }
        self.state.records.remove(index);
        self.save_state()
    }

    pub fn summarize(&mut self, body: String, event: ForgeReviewEvent) -> bool {
        if self.state.uncertain.is_some() {
            return false;
        }
        self.state.body = body;
        self.state.event = event;
        self.save_state()
    }

    /// Persist the outgoing request before network dispatch.
    pub fn begin(&mut self, request: ForgeReviewRequest) -> bool {
        if self.state.uncertain.is_some() {
            return false;
        }
        self.state.uncertain = Some(request);
        self.save_state()
    }

    /// Clear the write after a known result or explicit reconciliation.
    pub fn finish(&mut self, submitted: bool, url: Option<&str>) -> bool {
        if !submitted {
            self.state.uncertain = None;
            return self.save_state();
        }
        if let Some(url) = url {
            let comments = std::mem::take(&mut self.state.comments);
            self.state
                .records
                .extend(
                    comments
                        .into_iter()
                        .map(|selection| ReviewRecord::Published {
                            selection,
                            url: url.to_string(),
                        }),
                );
        } else {
            self.state.comments.clear();
        }
        let records = self.state.records.clone();
        self.state = ReviewQueueState {
            records,
            ..ReviewQueueState::default()
        };
        self.save_state()
    }

    /// Comments of one file, pending first in insertion order and then retained records.
    pub fn file_comments(&self, path: &str) -> Vec<ReviewSelection> {
        self.state
            .comments
            .iter()
            .filter(|item| item.comment.path == path)
            .cloned()
            .chain(self.state.records.iter().filter_map(|record| match record {
                ReviewRecord::Agent { selection } | ReviewRecord::Published { selection, .. }
                    if selection.comment.path == path =>
                {
                    Some(selection.clone())
                }
                _ => None,
            }))
            .collect()
    }

    fn save_state(&mut self) -> bool {
        if self.closed || self.state.error == Some(ReviewQueueErrorSerde::Load) {
            return false;
        }
        let mut serializable = self.state.clone();
        serializable.error = None;
        match serde_json::to_string(&serializable) {
            Ok(json) if self.store.set(&self.key, &json).is_ok() => {
                self.state.error = None;
                self.emit();
                true
            }
            _ => {
                self.state.error = Some(ReviewQueueErrorSerde::Save);
                self.emit();
                false
            }
        }
    }
}

fn same_occurrence(left: &ReviewSelection, right: &ReviewSelection) -> bool {
    left.comment.path == right.comment.path
        && left.comment.side == right.comment.side
        && left.comment.start_line == right.comment.start_line
        && left.comment.end_line == right.comment.end_line
        && same_source(&left.source, &right.source)
}

/// Compare review identity while allowing records from an older head to remain visible.
pub fn same_source(left: &ReviewSource, right: &ReviewSource) -> bool {
    match (left, right) {
        (
            ReviewSource::Change {
                url: a,
                commits: ac,
                ..
            },
            ReviewSource::Change {
                url: b,
                commits: bc,
                ..
            },
        ) => a == b && ac == bc,
        (
            ReviewSource::Local {
                scope: a,
                base_ref: ar,
                commits: ac,
                ..
            },
            ReviewSource::Local {
                scope: b,
                base_ref: br,
                commits: bc,
                ..
            },
        ) => a == b && ar == br && ac == bc,
        _ => false,
    }
}

#[derive(Default)]
pub struct MemoryStore(pub std::collections::HashMap<String, String>);
impl KeyValueStore for MemoryStore {
    fn get(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
    fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.0.insert(key.into(), value.into());
        Ok(())
    }
    fn remove(&mut self, key: &str) -> Result<(), String> {
        self.0.remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::review::{ReviewComment, ReviewSource};
    use super::*;
    use crate::units::u044::types::DiffSide;
    fn sel() -> ReviewSelection {
        ReviewSelection {
            source: ReviewSource::Local {
                scope: "unstaged".into(),
                base: None,
                base_ref: None,
                commits: None,
            },
            comment: ReviewComment {
                path: "x".into(),
                side: DiffSide::R,
                start_line: 1,
                end_line: 1,
                hunk: "@@".into(),
                body: String::new(),
            },
        }
    }
    #[test]
    fn persists_begin_and_finish() {
        let mut q = ReviewQueue::new("k", MemoryStore::default());
        assert!(q.add(sel()));
        assert!(q.summarize("b".into(), ForgeReviewEvent::Approve));
    }
}
