//! Persisted viewed marks of changed files. Each session keeps one storage
//! entry that maps a diff source, such as a change request or a local scope
//! with its base ref and chosen commits, to the digest of each file's change
//! when the reader marked it viewed. A mark whose digest differs from the
//! file's current change reports the file as changed since it was viewed.
//!
//! The browser oracle stores the entry in `localStorage` and shares it across
//! tabs through the `storage` event; this port abstracts the key-value store
//! and exposes `reload` for the platform layer to call when another agent of
//! the session writes.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// Prefix of every storage key; the index of sessions with marks uses it with the `sessions` suffix.
pub const PREFIX: &str = "dsh.forge-viewed.v1";

/// Sessions whose marks storage keeps; marking a file in another session drops
/// the least recently marked one's.
pub const MAX_SESSIONS: usize = 50;

/// Diff sources whose marks one session keeps; marking a file in another source
/// drops the least recently marked one's.
pub const MAX_SOURCES: usize = 20;

/// Viewed state of one file in the diff a reader sees.
pub type ViewedState = &'static str;
pub const VIEWED: ViewedState = "viewed";
pub const CHANGED: ViewedState = "changed";
pub const UNVIEWED: ViewedState = "unviewed";

/// Digests of the files marked viewed in one source, by path.
pub type ViewedMarks = HashMap<String, String>;

/// Classify a file by its mark.
pub fn viewed_state_of(marks: &ViewedMarks, path: &str, digest: &str) -> ViewedState {
    match marks.get(path) {
        None => UNVIEWED,
        Some(marked) if marked == digest => VIEWED,
        Some(_) => CHANGED,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceMarks {
    pub at: u64,
    pub files: HashMap<String, String>,
}

pub type Sources = HashMap<String, SourceMarks>;

/// The key-value storage backing one session's marks; an error reading or
/// writing makes the marks unreadable, as an exception of web storage does.
pub trait KeyValueStore {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn remove(&self, key: &str) -> Result<(), String>;
}

/// One session's viewed marks. Unreadable storage shows no marks and refuses
/// writes while it stays unreadable.
pub struct ViewedFiles<S: KeyValueStore> {
    session: String,
    key: String,
    store: S,
    sources: Sources,
    listeners: Vec<Box<dyn FnMut() + Send>>,
    snapshots: HashMap<String, ViewedMarks>,
}

impl<S: KeyValueStore> ViewedFiles<S> {
    pub fn new(session: impl Into<String>, store: S) -> Self {
        let session = session.into();
        let key = format!(
            "{PREFIX}.{}",
            serde_json::to_string(&session).expect("session id serializes")
        );
        let sources = Self::load_from(&store, &key).unwrap_or_default();
        Self {
            session,
            key,
            store,
            sources,
            listeners: vec![],
            snapshots: HashMap::new(),
        }
    }

    /// The saved marks of this session, or None when storage cannot be read or
    /// holds an entry it cannot parse.
    fn load_from(store: &S, key: &str) -> Option<Sources> {
        let raw = store.get(key).ok()?;
        match raw {
            None => Some(Sources::new()),
            Some(raw) => serde_json::from_str(&raw).ok(),
        }
    }

    fn load(&self) -> Option<Sources> {
        Self::load_from(&self.store, &self.key)
    }

    /// Read the marks of one source.
    pub fn marks_of(&mut self, key: &str) -> ViewedMarks {
        if let Some(marks) = self.snapshots.get(key) {
            return marks.clone();
        }
        let marks = self
            .sources
            .get(key)
            .map(|source| source.files.clone())
            .unwrap_or_default();
        self.snapshots.insert(key.to_string(), marks.clone());
        marks
    }

    /// Observe changed marks; the first subscriber reloads storage, since writes
    /// that landed while nothing listened are otherwise lost.
    pub fn subscribe(&mut self, listener: Box<dyn FnMut() + Send>) {
        if self.listeners.is_empty() {
            self.reload();
        }
        self.listeners.push(listener);
    }

    /// Show the saved marks when they differ from the shown ones. The platform
    /// layer calls this when another writer of the session's entry saves, as
    /// the browser's `storage` event does.
    pub fn reload(&mut self) {
        let sources = self.load().unwrap_or_default();
        if sources != self.sources {
            self.replace(sources);
        }
    }

    fn replace(&mut self, sources: Sources) {
        self.sources = sources;
        self.snapshots.clear();
        for listener in &mut self.listeners {
            listener();
        }
    }

    /// Mark one file viewed at its current change or clear its mark, dropping
    /// the marks of paths the diff no longer has. Returns whether the mark was
    /// saved; the marks are unchanged when storage is unreadable or refuses the write.
    pub fn mark(
        &mut self,
        key: &str,
        files: &[(impl AsRef<str>, impl AsRef<str>)],
        path: &str,
        viewed: bool,
        now: u64,
    ) -> bool {
        // Another writer of the session may have saved marks since this one
        // last read them; the write keeps theirs.
        let Some(mut current) = self.load() else {
            return false;
        };
        let Some(file) = files.iter().find(|(p, _)| p.as_ref() == path) else {
            return false;
        };
        let digest = file.1.as_ref().to_string();
        let present: HashSet<&str> = files.iter().map(|(p, _)| p.as_ref()).collect();
        let mut kept: HashMap<String, String> = current
            .get(key)
            .map(|marks| marks.files.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|(marked, _)| marked != path && present.contains(marked.as_str()))
            .collect();
        if viewed {
            kept.insert(path.to_string(), digest);
        }
        current.insert(
            key.to_string(),
            SourceMarks {
                at: now,
                files: kept,
            },
        );
        let mut recent: Vec<(String, SourceMarks)> = current.into_iter().collect();
        recent.sort_by(|(_, left), (_, right)| right.at.cmp(&left.at));
        recent.truncate(MAX_SOURCES);
        let next: Sources = recent.into_iter().collect();
        let Ok(json) = serde_json::to_string(&next) else {
            return false;
        };
        if self.store.set(&self.key, &json).is_err() {
            return false;
        }
        self.replace(next);
        self.remember();
        true
    }

    /// Move this session to the front of the index and drop the marks of
    /// sessions beyond `MAX_SESSIONS`.
    fn remember(&mut self) {
        let key = format!("{PREFIX}.sessions");
        let listed: Vec<String> = self
            .store
            .get(&key)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let mut sessions = vec![self.session.clone()];
        sessions.extend(listed.into_iter().filter(|item| item != &self.session));
        self.write_index(&key, &sessions);
    }

    /// Keep the first `MAX_SESSIONS` sessions in the index and remove the marks of the rest.
    fn write_index(&mut self, key: &str, sessions: &[String]) {
        for dropped in sessions.iter().skip(MAX_SESSIONS) {
            let key = format!(
                "{PREFIX}.{}",
                serde_json::to_string(dropped).expect("session id serializes")
            );
            let _ = self.store.remove(&key);
        }
        if let Ok(json) =
            serde_json::to_string(&sessions.iter().take(MAX_SESSIONS).collect::<Vec<_>>())
        {
            // The index only bounds storage; a session left out keeps its marks
            // until a later write lists it.
            let _ = self.store.set(key, &json);
        }
    }
}

/// In-memory key-value store for tests and single-process use.
#[derive(Default)]
pub struct MemoryStore {
    entries: std::sync::Mutex<HashMap<String, String>>,
}

impl KeyValueStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.entries.lock().expect("memory store").get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.entries
            .lock()
            .expect("memory store")
            .insert(key.to_string(), value.to_string());
        Ok(())
    }
    fn remove(&self, key: &str) -> Result<(), String> {
        self.entries.lock().expect("memory store").remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<(String, String)> {
        vec![
            ("a".to_string(), "da".to_string()),
            ("b".to_string(), "db".to_string()),
        ]
    }

    #[test]
    fn classifies_marks() {
        let mut marks = ViewedMarks::new();
        marks.insert("a".to_string(), "d1".to_string());
        assert_eq!(viewed_state_of(&marks, "a", "d1"), VIEWED);
        assert_eq!(viewed_state_of(&marks, "a", "d2"), CHANGED);
        assert_eq!(viewed_state_of(&marks, "b", "d1"), UNVIEWED);
    }

    #[test]
    fn marks_and_unmarks_files_dropping_absent_paths() {
        let store = MemoryStore::default();
        let mut viewed = ViewedFiles::new("s1", store);
        assert!(viewed.mark("src", &files(), "a", true, 10));
        let marks = viewed.marks_of("src");
        assert_eq!(marks.get("a").map(String::as_str), Some("da"));
        assert!(viewed.mark("src", &files(), "a", false, 11));
        assert!(!viewed.marks_of("src").contains_key("a"));
    }

    #[test]
    fn bounds_sources_by_least_recently_marked() {
        let store = MemoryStore::default();
        let mut viewed = ViewedFiles::new("s1", store);
        for index in 0..25 {
            assert!(viewed.mark(&format!("src{index}"), &files(), "a", true, index));
        }
        let json = viewed
            .store
            .get(&format!("{PREFIX}.\"s1\""))
            .unwrap()
            .unwrap();
        let saved: Sources = serde_json::from_str(&json).unwrap();
        assert_eq!(saved.len(), MAX_SOURCES);
        assert!(!saved.contains_key("src0"));
        assert!(saved.contains_key("src24"));
    }

    #[test]
    fn index_drops_sessions_beyond_bound() {
        let store = MemoryStore::default();
        let shared = MemoryStore::default();
        let _ = store;
        let mut first = ViewedFiles::new("first", shared);
        first.mark("src", &files(), "a", true, 1);
        // Direct access to shared entries is through the trait; write the index overflow scenario.
        let index_key = format!("{PREFIX}.sessions");
        let listed: Vec<String> = (0..55).map(|i| format!("s{i}")).collect();
        first
            .store
            .set(&index_key, &serde_json::to_string(&listed).unwrap())
            .unwrap();
        first.mark("src", &files(), "a", true, 2);
        let raw = first.store.get(&index_key).unwrap().unwrap();
        let kept: Vec<String> = serde_json::from_str(&raw).unwrap();
        assert_eq!(kept.len(), MAX_SESSIONS);
        assert_eq!(kept[0], "first");
    }

    #[test]
    fn unreadable_entry_refuses_writes_and_reads_empty() {
        let store = MemoryStore::default();
        let key = format!("{PREFIX}.\"s1\"");
        store.set(&key, "not json").unwrap();
        let mut viewed = ViewedFiles::new("s1", store);
        assert!(viewed.marks_of("src").is_empty());
        assert!(!viewed.mark("src", &files(), "a", true, 1));
    }

    #[test]
    fn writes_keep_marks_saved_since_last_read() {
        let shared = std::sync::Arc::new(MemoryStore::default());
        // Two readers share one backing store, as two browser tabs share storage.
        struct Shared(std::sync::Arc<MemoryStore>);
        impl KeyValueStore for Shared {
            fn get(&self, key: &str) -> Result<Option<String>, String> {
                self.0.get(key)
            }
            fn set(&self, key: &str, value: &str) -> Result<(), String> {
                self.0.set(key, value)
            }
            fn remove(&self, key: &str) -> Result<(), String> {
                self.0.remove(key)
            }
        }
        let mut one = ViewedFiles::new("s1", Shared(shared.clone()));
        let mut two = ViewedFiles::new("s1", Shared(shared));
        assert!(one.mark("src", &files(), "a", true, 1));
        assert!(two.mark("src", &files(), "b", true, 2));
        one.reload();
        let marks = one.marks_of("src");
        assert_eq!(marks.get("a").map(String::as_str), Some("da"));
        assert_eq!(marks.get("b").map(String::as_str), Some("db"));
    }
}
