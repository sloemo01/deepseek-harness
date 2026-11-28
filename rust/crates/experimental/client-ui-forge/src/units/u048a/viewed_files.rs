//! Browser-compatible viewed-file marks, now behind a native key-value persistence boundary.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::review_queue::KeyValueStore;
use crate::units::u044::types::ForgeDiffFile;

pub const PREFIX: &str = "dsh.forge-viewed.v1";
pub const MAX_SESSIONS: usize = 50;
pub const MAX_SOURCES: usize = 20;

pub type ViewedMarks = HashMap<String, String>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceMarks {
    pub at: u64,
    pub files: HashMap<String, String>,
}

pub type Sources = HashMap<String, SourceMarks>;

/// Persisted viewed marks of one Session.
pub struct ViewedFiles<S: KeyValueStore> {
    session: String,
    key: String,
    store: S,
    sources: Sources,
    listeners: Vec<Box<dyn FnMut() + Send>>,
}

impl<S: KeyValueStore> ViewedFiles<S> {
    pub fn new(session: impl Into<String>, now: u64, store: S) -> Self {
        let session = session.into();
        let key = format!(
            "{PREFIX}.{}",
            serde_json::to_string(&session).expect("session id serializes")
        );
        let sources = store
            .get(&key)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let mut this = Self {
            session,
            key,
            store,
            sources,
            listeners: vec![],
        };
        this.remember(now);
        this
    }

    pub fn snapshot(&self) -> &Sources {
        &self.sources
    }
    pub fn subscribe(&mut self, listener: Box<dyn FnMut() + Send>) {
        self.listeners.push(listener)
    }
    fn emit(&mut self) {
        for listener in &mut self.listeners {
            listener()
        }
    }

    /// Marks of one source, dropping files no longer present and marks of superseded digests.
    pub fn marks_of(&self, key: &str, files: &[ForgeDiffFile]) -> ViewedMarks {
        let Some(saved) = self.sources.get(key) else {
            return HashMap::new();
        };
        let mut marks = HashMap::new();
        for file in files {
            if saved.files.get(&file.path) == Some(&file.digest) {
                marks.insert(file.path.clone(), file.digest.clone());
            }
        }
        marks
    }

    /// Save or remove one file's viewed mark, retaining marks other tabs wrote meanwhile.
    pub fn mark(
        &mut self,
        key: &str,
        files: &[ForgeDiffFile],
        path: &str,
        viewed: bool,
        now: u64,
    ) -> bool {
        let Some(file) = files.iter().find(|file| file.path == path) else {
            return false;
        };
        let mut current: Sources = self
            .store
            .get(&self.key)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_else(|| self.sources.clone());
        let present: std::collections::HashSet<&str> =
            files.iter().map(|file| file.path.as_str()).collect();
        let mut kept: HashMap<String, String> = current
            .get(key)
            .map(|m| m.files.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|(marked, _)| *marked != path && present.contains(marked.as_str()))
            .collect();
        if viewed {
            kept.insert(path.to_string(), file.digest.clone());
        }
        current.insert(
            key.to_string(),
            SourceMarks {
                at: now,
                files: kept,
            },
        );
        let mut recent: Vec<(String, SourceMarks)> = current.into_iter().collect();
        recent.sort_by(|(_, a), (_, b)| b.at.cmp(&a.at));
        recent.truncate(MAX_SOURCES);
        let next: Sources = recent.into_iter().collect();
        let Ok(json) = serde_json::to_string(&next) else {
            return false;
        };
        if self.store.set(&self.key, &json).is_err() {
            return false;
        }
        self.sources = next;
        self.remember(now);
        self.emit();
        true
    }

    /// Move this Session to the front of the index and drop Sessions beyond `MAX_SESSIONS`.
    fn remember(&mut self, _now: u64) {
        let index_key = format!("{PREFIX}.sessions");
        let mut listed: Vec<String> = self
            .store
            .get(&index_key)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        listed.retain(|item| item != &self.session);
        listed.insert(0, self.session.clone());
        for dropped in listed.iter().skip(MAX_SESSIONS) {
            let key = format!(
                "{PREFIX}.{}",
                serde_json::to_string(dropped).expect("session id serializes")
            );
            let _ = self.store.remove(&key);
        }
        listed.truncate(MAX_SESSIONS);
        if let Ok(json) = serde_json::to_string(&listed) {
            let _ = self.store.set(&index_key, &json);
        }
    }
}
