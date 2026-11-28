//! Browser-persisted review records, the review summary, comment drafts an
//! earlier panel kept in the browser, and the write whose outcome still needs
//! confirmation, transcribed from
//! `packages/experimental/client-ui-forge/src/client/review-queue.ts`. New
//! pull request comments go to the pending review on the code host.
//!
//! The oracle persists through `localStorage`; the native translation persists
//! through the [`QueueStorage`] abstraction the host provides, with identical
//! bytes (the same JSON document) and identical failure semantics. Browser
//! keys in the oracle are object identities in a `WeakMap`; because the queue
//! owns every mutation, the native translation assigns the same stable numeric
//! keys per logical entry at load and mutation time, which is observationally
//! identical: keys survive edits of their entry exactly as the oracle copies
//! them, and reloads renumber exactly as a browser restart does.

use serde::{Deserialize, Serialize};

use crate::units::u056c::forge::{ForgeReviewEvent, ForgeReviewRequest};
use crate::units::u056c::types::{ReviewSelection, ReviewSource};

/// Key-value persistence the host provides in place of `localStorage`.
pub trait QueueStorage {
    /// Read the stored document, or `None` when none is stored.
    fn get(&self, key: &str) -> Option<String>;
    /// Store the document; failing reports the storage failure the oracle
    /// surfaces as the `save` error.
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// Clear the document; failing reports whether `close` reports `false`.
    fn remove(&self, key: &str) -> Result<(), String>;
}

/// In-memory storage, for tests and for a host without persistence yet.
#[derive(Default)]
pub struct MemoryStorage {
    entries: std::sync::Mutex<std::collections::HashMap<String, String>>,
    pub fail_writes: std::sync::atomic::AtomicBool,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl QueueStorage for MemoryStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.entries.lock().ok()?.get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        if self.fail_writes.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("injected failure".to_owned());
        }
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(key.to_owned(), value.to_owned());
        }
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), String> {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(key);
        }
        Ok(())
    }
}

/// A comment retained after adding its reference or receiving a publication
/// receipt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ReviewRecord {
    #[serde(rename = "agent")]
    Agent { selection: ReviewSelection },
    #[serde(rename = "published")]
    Published {
        selection: ReviewSelection,
        url: String,
    },
}

impl ReviewRecord {
    pub fn selection(&self) -> &ReviewSelection {
        match self {
            Self::Agent { selection } | Self::Published { selection, .. } => selection,
        }
    }
}

/// One inline record; its numeric key belongs only to the retained store.
#[derive(Clone, Debug, PartialEq)]
pub enum ReviewThreadKind {
    Agent,
    Published { url: String },
    Pending,
}

/// One inline record as `fileComments` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewThread {
    pub key: u64,
    pub kind: ReviewThreadKind,
    pub selection: ReviewSelection,
}

/// A record taken out of the store, with the position that puts it back.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovedRecord {
    pub record: ReviewRecord,
    /// Position among the stored records before the removal.
    pub index: usize,
}

/// File-scoped snapshot that does not change while unrelated comments or the
/// summary are edited.
#[derive(Clone, Debug, PartialEq)]
pub struct FileReviewState {
    pub threads: Vec<ReviewThread>,
    pub locked: bool,
    pub error: QueueError,
}

/// Stable snapshot for a file without a comment store.
pub fn empty_file_review() -> FileReviewState {
    FileReviewState {
        threads: Vec::new(),
        locked: false,
        error: QueueError::None,
    }
}

/// Storage failure state of the queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QueueError {
    #[default]
    None,
    Load,
    Save,
}

/// Immutable queue snapshot; errors leave the original stored bytes untouched.
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewQueueState {
    pub comments: Vec<ReviewSelection>,
    pub records: Vec<ReviewRecord>,
    pub body: String,
    pub event: ForgeReviewEvent,
    pub uncertain: Option<ForgeReviewRequest>,
    pub error: QueueError,
}

/// Initial state of a newly opened review tab.
pub fn empty_review() -> ReviewQueueState {
    ReviewQueueState {
        comments: Vec::new(),
        records: Vec::new(),
        body: String::new(),
        event: ForgeReviewEvent::Comment,
        uncertain: None,
        error: QueueError::None,
    }
}

/// Persisted document shape, camelCase-free except where the oracle persists
/// camelCase keys (`startLine`, `endLine`, `headSha`, `baseRef`). Defaults
/// replicate the zod schema: missing `records` is empty, missing `commits`
/// and nullable base fields are null, and a parse failure anywhere is the
/// `load` error.
#[derive(Serialize, Deserialize)]
struct Saved {
    comments: Vec<ReviewSelection>,
    #[serde(default)]
    records: Vec<ReviewRecordSerde>,
    body: String,
    event: ForgeReviewEvent,
    uncertain: Option<ForgeReviewRequest>,
}

/// Serde mirror of the record union; the `published` variant's URL must be an
/// `https` URL, as the zod schema requires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
enum ReviewRecordSerde {
    #[serde(rename = "agent")]
    Agent { selection: ReviewSelection },
    #[serde(rename = "published")]
    Published {
        selection: ReviewSelection,
        url: String,
    },
}

/// Validate the zod constraint the schema places on a `published` record's
/// URL: an `https` URL.
fn valid_https_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    // z.url requires a parseable URL with a non-empty host.
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty()
}

/// Validate the zod schema's numeric constraints on a selection's lines:
/// positive integers, which in JSON means at least 1.
fn valid_lines(selection: &ReviewSelection) -> bool {
    selection.comment.start_line >= 1 && selection.comment.end_line >= 1
}

fn record_from_serde(record: &ReviewRecordSerde) -> Option<ReviewRecord> {
    match record {
        ReviewRecordSerde::Agent { selection } => {
            if !valid_lines(selection) {
                return None;
            }
            Some(ReviewRecord::Agent {
                selection: selection.clone(),
            })
        }
        ReviewRecordSerde::Published { selection, url } => {
            if !valid_lines(selection) || !valid_https_url(url) {
                return None;
            }
            Some(ReviewRecord::Published {
                selection: selection.clone(),
                url: url.clone(),
            })
        }
    }
}

/// Keyed entry: the numeric key follows the logical entry across edits, as
/// the oracle copies keys onto edited objects; the key is not persisted.
#[derive(Clone, Debug, PartialEq)]
struct KeyedComment {
    key: u64,
    selection: ReviewSelection,
}

#[derive(Clone, Debug, PartialEq)]
struct KeyedRecord {
    key: u64,
    record: ReviewRecord,
}

/// Internal state: the public snapshot plus the per-entry keys.
#[derive(Clone, Debug, PartialEq)]
struct State {
    comments: Vec<KeyedComment>,
    records: Vec<KeyedRecord>,
    body: String,
    event: ForgeReviewEvent,
    uncertain: Option<ForgeReviewRequest>,
    error: QueueError,
}

impl State {
    fn snapshot(&self) -> ReviewQueueState {
        ReviewQueueState {
            comments: self
                .comments
                .iter()
                .map(|item| item.selection.clone())
                .collect(),
            records: self
                .records
                .iter()
                .map(|item| item.record.clone())
                .collect(),
            body: self.body.clone(),
            event: self.event,
            uncertain: self.uncertain.clone(),
            error: self.error,
        }
    }
}

/// One review tab's drafts and records, retained until its occurrence closes.
pub struct ReviewQueue<'a> {
    closed: bool,
    state: State,
    listeners: Vec<Box<dyn FnMut() + Send + 'a>>,
    next_key: u64,
    files: std::collections::HashMap<String, FileReviewState>,
    key: String,
    storage: &'a dyn QueueStorage,
}

impl<'a> ReviewQueue<'a> {
    /// * `key` — storage key including Session and tab identity.
    /// * `storage` — persistence the host provides in place of `localStorage`.
    pub fn new(key: impl Into<String>, storage: &'a dyn QueueStorage) -> Self {
        let key = key.into();
        let mut queue = Self {
            closed: false,
            state: State {
                comments: Vec::new(),
                records: Vec::new(),
                body: String::new(),
                event: ForgeReviewEvent::Comment,
                uncertain: None,
                error: QueueError::None,
            },
            listeners: Vec::new(),
            next_key: 0,
            files: std::collections::HashMap::new(),
            key: key.clone(),
            storage,
        };
        match storage.get(&key) {
            Some(raw) => match serde_json::from_str::<Saved>(&raw) {
                Ok(saved) => match queue.load_saved(saved) {
                    Ok(()) => {
                        queue.state.error = QueueError::None;
                    }
                    Err(()) => {
                        queue.state = State {
                            comments: Vec::new(),
                            records: Vec::new(),
                            body: String::new(),
                            event: ForgeReviewEvent::Comment,
                            uncertain: None,
                            error: QueueError::Load,
                        };
                    }
                },
                Err(_) => {
                    queue.state.error = QueueError::Load;
                }
            },
            None => {}
        }
        queue
    }

    fn load_saved(&mut self, saved: Saved) -> Result<(), ()> {
        if saved.comments.iter().any(|item| !valid_lines(item)) {
            return Err(());
        }
        let mut records = Vec::new();
        for record in &saved.records {
            let record = record_from_serde(record).ok_or(())?;
            records.push(record);
        }
        self.state.comments = saved
            .comments
            .into_iter()
            .map(|selection| {
                let key = self.fresh_key();
                KeyedComment { key, selection }
            })
            .collect();
        self.state.records = records
            .into_iter()
            .map(|record| {
                let key = self.fresh_key();
                KeyedRecord { key, record }
            })
            .collect();
        self.state.body = saved.body;
        self.state.event = saved.event;
        self.state.uncertain = saved.uncertain;
        Ok(())
    }

    fn fresh_key(&mut self) -> u64 {
        self.next_key += 1;
        self.next_key
    }

    /// Current queue snapshot, stable between edits and storage failures.
    pub fn snapshot(&self) -> ReviewQueueState {
        self.state.snapshot()
    }

    /// Clear this tab's records and refuse later completions from its
    /// outgoing requests.
    ///
    /// Returns whether its storage was cleared; the in-memory state always
    /// closes.
    pub fn close(&mut self) -> bool {
        self.closed = true;
        let empty = empty_review();
        self.state = State {
            comments: Vec::new(),
            records: Vec::new(),
            body: empty.body,
            event: empty.event,
            uncertain: None,
            error: QueueError::None,
        };
        self.files.clear();
        self.emit();
        self.listeners.clear();
        self.storage.remove(&self.key).is_ok()
    }

    /// Summary subscribed by the surrounding diff; editing draft text does
    /// not invalidate its file rows.
    pub fn status(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            self.state.comments.len(),
            self.state.records.len(),
            match self.state.error {
                QueueError::None => "",
                QueueError::Load => "load",
                QueueError::Save => "save",
            },
            if self.state.uncertain.is_none() {
                "idle"
            } else {
                "pending"
            }
        )
    }

    /// Read stable inline records for one path and review source.
    ///
    /// * `path` — repository-relative file path.
    /// * `source` — PR or local scope; older head commits remain available as
    ///   outdated comments.
    ///
    /// Returns records and edit availability, reusing the snapshot when these
    /// values are unchanged.
    pub fn file_comments(&mut self, path: &str, source: &ReviewSource) -> FileReviewState {
        let matches = |item: &ReviewSelection| {
            item.comment.path == path && same_review_source(&item.source, source)
        };
        let mut threads: Vec<ReviewThread> = self
            .state
            .records
            .iter()
            .filter(|item| matches(item.record.selection()))
            .map(|item| ReviewThread {
                key: item.key,
                kind: match &item.record {
                    ReviewRecord::Agent { .. } => ReviewThreadKind::Agent,
                    ReviewRecord::Published { url, .. } => {
                        ReviewThreadKind::Published { url: url.clone() }
                    }
                },
                selection: item.record.selection().clone(),
            })
            .collect();
        threads.extend(
            self.state
                .comments
                .iter()
                .filter(|item| matches(&item.selection))
                .map(|item| ReviewThread {
                    key: item.key,
                    kind: ReviewThreadKind::Pending,
                    selection: item.selection.clone(),
                }),
        );
        let key = serde_json::to_string(&serde_json::json!([
            path,
            source_cache_key(source),
            commits_key(source),
        ]))
        .unwrap_or_default();
        let locked = self.state.uncertain.is_some();
        if let Some(previous) = self.files.get(&key) {
            if previous.locked == locked
                && previous.error == self.state.error
                && previous.threads.len() == threads.len()
                && previous
                    .threads
                    .iter()
                    .zip(threads.iter())
                    .all(|(item, next)| item.selection == next.selection && item.kind == next.kind)
            {
                return previous.clone();
            }
        }
        let value = FileReviewState {
            threads,
            locked,
            error: self.state.error,
        };
        self.files.insert(key, value.clone());
        value
    }

    /// Retain an Agent reference at its original code location.
    ///
    /// Returns whether the record was saved.
    pub fn record_agent(&mut self, selection: ReviewSelection) -> bool {
        let key = self.fresh_key();
        let mut next = self.state.clone();
        next.records.push(KeyedRecord {
            key,
            record: ReviewRecord::Agent { selection },
        });
        self.save(next)
    }

    /// Retain a published comment and settle its outgoing write atomically in
    /// storage.
    ///
    /// Returns whether the receipt and comment were saved.
    pub fn published(&mut self, selection: ReviewSelection, url: String) -> bool {
        let key = self.fresh_key();
        let mut next = self.state.clone();
        next.uncertain = None;
        next.records.push(KeyedRecord {
            key,
            record: ReviewRecord::Published { selection, url },
        });
        self.save(next)
    }

    /// Remove the reference or publication receipt behind an inline record. A
    /// comment draft is deleted through [`ReviewQueue::edit_thread`]; a
    /// published comment stays on the code host.
    ///
    /// Returns the removed record and its position, or `None` when no record
    /// has the key or the removal was not saved.
    pub fn remove_record(&mut self, key: u64) -> Option<RemovedRecord> {
        let index = self.state.records.iter().position(|item| item.key == key)?;
        let record = self.state.records[index].record.clone();
        let mut next = self.state.clone();
        next.records.retain(|item| item.key != key);
        if self.save(next) {
            Some(RemovedRecord { record, index })
        } else {
            None
        }
    }

    /// Put a removed record back at its earlier position, or after the
    /// remaining records when fewer are left.
    pub fn restore_record(&mut self, removed: RemovedRecord) -> bool {
        let key = self.fresh_key();
        let mut next = self.state.clone();
        let index = removed.index.min(next.records.len());
        next.records.insert(
            index,
            KeyedRecord {
                key,
                record: removed.record,
            },
        );
        self.save(next)
    }

    /// Observe queue edits and storage failures.
    ///
    /// Returns the listener's registration index for
    /// [`ReviewQueue::unsubscribe`].
    pub fn subscribe(&mut self, listener: Box<dyn FnMut() + Send + 'a>) -> usize {
        self.listeners.push(listener);
        self.listeners.len() - 1
    }

    /// Remove a listener registered with [`ReviewQueue::subscribe`].
    pub fn unsubscribe(&mut self, index: usize) {
        if index < self.listeners.len() {
            // Replace with a no-op so later indices stay valid.
            self.listeners[index] = Box::new(|| {});
        }
    }

    /// Edit or remove a pending comment without changing its captured lines.
    ///
    /// * `index` — comment position.
    /// * `body` — replacement text, or `None` to remove.
    ///
    /// Returns whether saved.
    pub fn edit(&mut self, index: usize, body: Option<String>) -> bool {
        if self.state.uncertain.is_some() {
            return false;
        }
        let mut next = self.state.clone();
        let mut edited: Vec<KeyedComment> = Vec::with_capacity(next.comments.len());
        for (at, item) in next.comments.iter().enumerate() {
            if at != index {
                edited.push(item.clone());
                continue;
            }
            if let Some(body) = &body {
                let mut selection = item.selection.clone();
                selection.comment.body = body.clone();
                // The key follows the logical comment across the edit, as the
                // oracle copies it onto the edited object.
                edited.push(KeyedComment {
                    key: item.key,
                    selection,
                });
            }
        }
        next.comments = edited;
        self.save(next)
    }

    /// Edit the currently pending occurrence addressed by an inline record.
    ///
    /// Returns whether the occurrence still exists and the edit was saved.
    pub fn edit_thread(&mut self, key: u64, body: Option<String>) -> bool {
        let index = self.state.comments.iter().position(|item| item.key == key);
        match index {
            Some(index) => self.edit(index, body),
            None => false,
        }
    }

    /// Save the summary and decision for the pending review.
    pub fn summarize(&mut self, body: String, event: ForgeReviewEvent) -> bool {
        if self.state.uncertain.is_some() {
            return false;
        }
        let mut next = self.state.clone();
        next.body = body;
        next.event = event;
        self.save(next)
    }

    /// Persist the outgoing request before network dispatch.
    ///
    /// Returns whether dispatch may start.
    pub fn begin(&mut self, request: ForgeReviewRequest) -> bool {
        if self.state.uncertain.is_some() {
            return false;
        }
        let mut next = self.state.clone();
        next.uncertain = Some(request);
        self.save(next)
    }

    /// Clear the write after a known result or explicit reconciliation.
    ///
    /// * `submitted` — whether a batch review was published.
    /// * `url` — confirmed publication URL when retaining submitted comments.
    pub fn finish(&mut self, submitted: bool, url: Option<&str>) -> bool {
        if !submitted {
            let mut next = self.state.clone();
            next.uncertain = None;
            return self.save(next);
        }
        let mut records = self.state.records.clone();
        if let Some(url) = url {
            for item in &self.state.comments {
                let key = item.key;
                records.push(KeyedRecord {
                    key,
                    record: ReviewRecord::Published {
                        selection: item.selection.clone(),
                        url: url.to_owned(),
                    },
                });
            }
        }
        let next = State {
            comments: Vec::new(),
            records,
            body: String::new(),
            event: ForgeReviewEvent::Comment,
            uncertain: None,
            error: self.state.error,
        };
        self.save(next)
    }

    fn save(&mut self, state: State) -> bool {
        if self.closed || self.state.error == QueueError::Load {
            return false;
        }
        let saved = Saved {
            comments: state
                .comments
                .iter()
                .map(|item| item.selection.clone())
                .collect(),
            records: state
                .records
                .iter()
                .map(|item| match &item.record {
                    ReviewRecord::Agent { selection } => ReviewRecordSerde::Agent {
                        selection: selection.clone(),
                    },
                    ReviewRecord::Published { selection, url } => ReviewRecordSerde::Published {
                        selection: selection.clone(),
                        url: url.clone(),
                    },
                })
                .collect(),
            body: state.body.clone(),
            event: state.event,
            uncertain: state.uncertain.clone(),
        };
        let serialized = match serde_json::to_string(&saved) {
            Ok(text) => text,
            Err(error) => {
                self.state.error = QueueError::Save;
                self.emit();
                let _ = error;
                return false;
            }
        };
        if self.storage.set(&self.key, &serialized).is_err() {
            self.state.error = QueueError::Save;
            self.emit();
            return false;
        }
        self.state = State {
            error: QueueError::None,
            ..state
        };
        self.emit();
        true
    }

    fn emit(&mut self) {
        for listener in &mut self.listeners {
            listener();
        }
    }
}

fn source_cache_key(source: &ReviewSource) -> serde_json::Value {
    match source {
        ReviewSource::Local {
            scope, base_ref, ..
        } => serde_json::json!(["local", scope, base_ref]),
        ReviewSource::Change { url, .. } => serde_json::json!(["change", url]),
    }
}

fn commits_key(source: &ReviewSource) -> serde_json::Value {
    let commits = match source {
        ReviewSource::Local { commits, .. } | ReviewSource::Change { commits, .. } => commits,
    };
    match commits {
        Some(range) => serde_json::json!({"from": range.from, "to": range.to}),
        None => serde_json::Value::Null,
    }
}

/// Compare review identity while allowing records from an older PR head to
/// remain visible.
///
/// Returns whether the sources name the same PR, or the same local scope and
/// base ref, with the same chosen commits.
pub fn same_review_source(left: &ReviewSource, right: &ReviewSource) -> bool {
    fn commits_of(
        source: &ReviewSource,
    ) -> &Option<crate::units::u056c::types::ForgeCommitRangeSerde> {
        match source {
            ReviewSource::Local { commits, .. } | ReviewSource::Change { commits, .. } => commits,
        }
    }
    let left_commits = commits_of(left);
    let right_commits = commits_of(right);
    let left_from = left_commits.as_ref().map(|range| range.from.as_str());
    let right_from = right_commits.as_ref().map(|range| range.from.as_str());
    let left_to = left_commits.as_ref().map(|range| range.to.as_str());
    let right_to = right_commits.as_ref().map(|range| range.to.as_str());
    if left_from != right_from || left_to != right_to {
        return false;
    }
    match left {
        ReviewSource::Local {
            scope, base_ref, ..
        } => match right {
            ReviewSource::Local {
                scope: right_scope,
                base_ref: right_base_ref,
                ..
            } => scope == right_scope && base_ref == right_base_ref,
            _ => false,
        },
        ReviewSource::Change { url, .. } => match right {
            ReviewSource::Change { url: right_url, .. } => url == right_url,
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u056c::types::{DiffSideLetter, ReviewComment};

    fn selection(path: &str, body: &str) -> ReviewSelection {
        ReviewSelection {
            source: ReviewSource::Change {
                url: "https://github.com/o/r/pull/1".to_owned(),
                head_sha: "abc".to_owned(),
                commits: None,
            },
            comment: ReviewComment {
                path: path.to_owned(),
                side: DiffSideLetter::R,
                start_line: 1,
                end_line: 2,
                hunk: "@@ -1,2 +1,2 @@\n x".to_owned(),
                body: body.to_owned(),
            },
        }
    }

    fn queue(storage: &MemoryStorage) -> ReviewQueue<'_> {
        ReviewQueue::new("dsh.forge-review.page.v1.\"tab\"", storage)
    }

    #[test]
    fn empty_queue_status() {
        let storage = MemoryStorage::new();
        let queue = queue(&storage);
        assert_eq!(queue.status(), "0:0::idle");
        assert_eq!(queue.snapshot().event, ForgeReviewEvent::Comment);
    }

    #[test]
    fn record_and_reload() {
        let storage = MemoryStorage::new();
        let key = "dsh.forge-review.page.v1.\"tab\"";
        {
            let mut queue = ReviewQueue::new(key, &storage);
            assert!(queue.record_agent(selection("src/a.rs", "note")));
        }
        let reloaded = ReviewQueue::new(key, &storage);
        assert_eq!(reloaded.snapshot().records.len(), 1);
        assert_eq!(reloaded.snapshot().error, QueueError::None);
    }

    #[test]
    fn corrupt_storage_is_load_error() {
        let storage = MemoryStorage::new();
        let key = "dsh.forge-review.page.v1.\"tab\"";
        storage.set(key, "not json").unwrap();
        let mut queue = ReviewQueue::new(key, &storage);
        assert_eq!(queue.snapshot().error, QueueError::Load);
        // A load error refuses later saves, as the oracle does.
        assert!(!queue.record_agent(selection("src/a.rs", "note")));
    }

    #[test]
    fn http_url_record_is_load_error() {
        let storage = MemoryStorage::new();
        let key = "dsh.forge-review.page.v1.\"tab\"";
        // The zod schema requires https URLs on published records.
        let document = serde_json::json!({
            "comments": [],
            "records": [{
                "kind": "published",
                "url": "http://insecure.example.com/x",
                "selection": selection("src/a.rs", "note"),
            }],
            "body": "",
            "event": "comment",
            "uncertain": null,
        });
        storage.set(key, &document.to_string()).unwrap();
        let queue = ReviewQueue::new(key, &storage);
        assert_eq!(queue.snapshot().error, QueueError::Load);
    }

    #[test]
    fn edit_follows_key_and_lock() {
        let storage = MemoryStorage::new();
        let mut queue = queue(&storage);
        assert!(queue.record_agent(selection("src/a.rs", "agent note")));
        // Push a pending comment through finish reconstruction instead: use
        // begin/edit semantics on comments added via the queue's public face.
        // The queue starts empty, so exercise edit through a saved document.
        let key = "dsh.forge-review.page.v1.\"tab\"";
        let document = serde_json::json!({
            "comments": [selection("src/a.rs", "draft")],
            "records": [],
            "body": "",
            "event": "comment",
            "uncertain": null,
        });
        storage.set(key, &document.to_string()).unwrap();
        let mut queue = ReviewQueue::new(key, &storage);
        let source = ReviewSource::Change {
            url: "https://github.com/o/r/pull/1".to_owned(),
            head_sha: "abc".to_owned(),
            commits: None,
        };
        let file = queue.file_comments("src/a.rs", &source);
        assert_eq!(file.threads.len(), 1);
        let thread_key = file.threads[0].key;
        assert!(queue.edit_thread(thread_key, Some("rewritten".to_owned())));
        let file = queue.file_comments("src/a.rs", &source);
        assert_eq!(file.threads[0].selection.comment.body, "rewritten");
        assert_eq!(file.threads[0].key, thread_key);
        assert!(queue.edit_thread(thread_key, None));
        assert_eq!(queue.file_comments("src/a.rs", &source).threads.len(), 0);
        // Editing a missing key fails.
        assert!(!queue.edit_thread(999, Some("x".to_owned())));
    }

    #[test]
    fn uncertain_locks_edits_and_finish_retains() {
        let storage = MemoryStorage::new();
        let key = "dsh.forge-review.page.v1.\"tab\"";
        let document = serde_json::json!({
            "comments": [selection("src/a.rs", "draft")],
            "records": [],
            "body": "",
            "event": "comment",
            "uncertain": null,
        });
        storage.set(key, &document.to_string()).unwrap();
        let mut queue = ReviewQueue::new(key, &storage);
        let request = ForgeReviewRequest::Review {
            head_sha: "abc".to_owned(),
            event: ForgeReviewEvent::Comment,
            body: String::new(),
            comments: Vec::new(),
        };
        assert!(queue.begin(request));
        assert!(queue.status().ends_with("pending"));
        assert!(!queue.summarize("x".to_owned(), ForgeReviewEvent::Approve));
        assert!(!queue.edit(0, Some("y".to_owned())));
        // A second begin is refused.
        assert!(!queue.begin(ForgeReviewRequest::Review {
            head_sha: "abc".to_owned(),
            event: ForgeReviewEvent::Comment,
            body: String::new(),
            comments: Vec::new(),
        }));
        // Finish with a publication URL retains the comment as published.
        assert!(queue.finish(true, Some("https://github.com/o/r/pull/1#c1")));
        let snapshot = queue.snapshot();
        assert_eq!(snapshot.comments.len(), 0);
        assert_eq!(snapshot.records.len(), 1);
        assert!(snapshot.uncertain.is_none());
    }

    #[test]
    fn finish_without_submit_clears_uncertain() {
        let storage = MemoryStorage::new();
        let mut queue = queue(&storage);
        assert!(queue.begin(ForgeReviewRequest::Review {
            head_sha: "abc".to_owned(),
            event: ForgeReviewEvent::Comment,
            body: String::new(),
            comments: Vec::new(),
        }));
        assert!(queue.finish(false, None));
        assert!(queue.snapshot().uncertain.is_none());
    }

    #[test]
    fn remove_and_restore_record() {
        let storage = MemoryStorage::new();
        let mut queue = queue(&storage);
        assert!(queue.record_agent(selection("src/a.rs", "one")));
        assert!(queue.record_agent(selection("src/b.rs", "two")));
        let source = ReviewSource::Change {
            url: "https://github.com/o/r/pull/1".to_owned(),
            head_sha: "abc".to_owned(),
            commits: None,
        };
        let key = queue.file_comments("src/a.rs", &source).threads[0].key;
        let removed = queue.remove_record(key).expect("record exists");
        assert_eq!(removed.index, 0);
        assert!(queue.restore_record(removed));
        assert_eq!(queue.snapshot().records.len(), 2);
    }

    #[test]
    fn close_clears_storage() {
        let storage = MemoryStorage::new();
        let key = "dsh.forge-review.page.v1.\"tab\"";
        let mut queue = ReviewQueue::new(key, &storage);
        assert!(queue.record_agent(selection("src/a.rs", "note")));
        assert!(queue.close());
        assert!(storage.get(key).is_none());
        // A closed queue refuses saves.
        assert!(!queue.record_agent(selection("src/a.rs", "note")));
    }

    #[test]
    fn save_failure_marks_error() {
        let storage = MemoryStorage::new();
        let mut queue = queue(&storage);
        storage
            .fail_writes
            .store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(!queue.record_agent(selection("src/a.rs", "note")));
        assert_eq!(queue.snapshot().error, QueueError::Save);
    }

    #[test]
    fn same_source_comparison() {
        let change = |sha: &str| ReviewSource::Change {
            url: "https://github.com/o/r/pull/1".to_owned(),
            head_sha: sha.to_owned(),
            commits: None,
        };
        // The head sha is deliberately not part of the identity.
        assert!(same_review_source(&change("a"), &change("b")));
        let local = |scope: &str| ReviewSource::Local {
            scope: scope.to_owned(),
            base: None,
            base_ref: None,
            commits: None,
        };
        assert!(same_review_source(&local("branch"), &local("branch")));
        assert!(!same_review_source(&local("branch"), &local("staged")));
        assert!(!same_review_source(&change("a"), &local("branch")));
    }

    #[test]
    fn file_comments_stable_snapshot() {
        let storage = MemoryStorage::new();
        let key = "dsh.forge-review.page.v1.\"tab\"";
        let document = serde_json::json!({
            "comments": [selection("src/a.rs", "draft")],
            "records": [],
            "body": "",
            "event": "comment",
            "uncertain": null,
        });
        storage.set(key, &document.to_string()).unwrap();
        let mut queue = ReviewQueue::new(key, &storage);
        let source = ReviewSource::Change {
            url: "https://github.com/o/r/pull/1".to_owned(),
            head_sha: "abc".to_owned(),
            commits: None,
        };
        let first = queue.file_comments("src/a.rs", &source);
        let second = queue.file_comments("src/a.rs", &source);
        assert_eq!(first, second);
        // Editing draft text (the summary) does not invalidate file rows:
        // summarize changes state but not the file snapshot's threads.
        assert!(queue.summarize("summary".to_owned(), ForgeReviewEvent::Comment));
        let third = queue.file_comments("src/a.rs", &source);
        assert_eq!(first, third);
    }
}
