//! Durable recovery for a restored task tab, ported from `task-tab-bindings.ts`.
//!
//! The Sidebar persists a tab's layout record — its own id, kind, contentId,
//! and title — but not the opener's navigation parameters, so a task tab
//! restored by a reload carries no task identity. This store keeps what each
//! tab last showed, keyed by the Session and the layout record's id. The
//! browser original writes `localStorage`; the native port stores through the
//! [`TabBindingStorage`] facade the integration layer binds to the platform
//! key-value store, keeping the exact document shape, key prefix, pruning, and
//! malformed-entry tolerance of the oracle.

use std::collections::BTreeMap;

use serde_json::Value;

/// Storage prefix; one key per Session holds that Session's entries.
pub const PREFIX: &str = "dsh.schedule.task-tab.v1.";

/// The Sidebar fields that identify one task tab page across a reload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskTabPage {
    /// The persisted layout record's own id.
    pub id: String,
    /// That record's registered page kind.
    pub kind: String,
    /// That record's content identity, shared by every tab of this page kind.
    pub content_id: String,
}

/// The task one tab page last showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskTabTarget {
    /// The Session that owns the task.
    pub session_id: String,
    /// The task's own identity.
    pub id: String,
}

/// One stored entry: the page it belongs to and the task it showed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredEntry {
    kind: String,
    content_id: String,
    session_id: String,
    id: String,
}

/// Platform key-value storage face the integration layer binds.
///
/// The oracle reads and writes `localStorage` and treats every failure as
/// absent storage: implementations must mirror that by returning `None`/`()`
/// rather than propagating errors.
pub trait TabBindingStorage {
    /// Stored document text for one key, or `None` when absent or unreadable.
    fn get(&self, key: &str) -> Option<String>;
    /// Persist one document; failures are dropped exactly like the oracle's
    /// caught `localStorage` write.
    fn set(&self, key: &str, value: &str);
    /// Remove one Session's key when its document empties.
    fn remove(&self, key: &str);
}

/// In-memory storage, the sanctioned zero-machinery path for tests and the
/// fallback when no platform store is bound.
#[derive(Debug, Default)]
pub struct MemoryTabBindingStorage {
    entries: std::cell::RefCell<BTreeMap<String, String>>,
}

impl MemoryTabBindingStorage {
    /// Empty storage.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keys present, for assertions mirroring the oracle's `localStorage.length`.
    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    /// Overwrite one key directly, as the oracle specs do to corrupt documents.
    pub fn insert_raw(&self, key: &str, value: &str) {
        self.entries
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
    }
}

impl TabBindingStorage for MemoryTabBindingStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.entries.borrow().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) {
        self.entries
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
    }

    fn remove(&self, key: &str) {
        self.entries.borrow_mut().remove(key);
    }
}

/// Narrow one stored value to a task tab entry.
fn entry_of(value: &Value) -> Option<StoredEntry> {
    let record = value.as_object()?;
    let kind = record.get("kind")?.as_str()?;
    let content_id = record.get("contentId")?.as_str()?;
    let session_id = record.get("sessionId")?.as_str()?;
    let id = record.get("id")?.as_str()?;
    Some(StoredEntry {
        kind: kind.to_owned(),
        content_id: content_id.to_owned(),
        session_id: session_id.to_owned(),
        id: id.to_owned(),
    })
}

/// Narrow one stored Session document to its well-formed entries; unparseable
/// text and malformed values are dropped, arrays and scalars hold nothing.
fn entries_of(raw: &str) -> BTreeMap<String, StoredEntry> {
    let mut entries = BTreeMap::new();
    let Ok(Value::Object(parsed)) = serde_json::from_str::<Value>(raw) else {
        return entries;
    };
    for (tab_id, value) in parsed {
        if let Some(entry) = entry_of(&value) {
            entries.insert(tab_id, entry);
        }
    }
    entries
}

/// Serialize one Session document in the oracle's exact shape: a plain object
/// keyed by tab id whose values carry only `kind`, `contentId`, `sessionId`,
/// and `id` — the task's name, instruction, and deliveries are never stored.
fn document_json(entries: &BTreeMap<String, StoredEntry>) -> String {
    let mut object = serde_json::Map::new();
    for (tab_id, entry) in entries {
        object.insert(
            tab_id.clone(),
            serde_json::json!({
                "kind": entry.kind,
                "contentId": entry.content_id,
                "sessionId": entry.session_id,
                "id": entry.id,
            }),
        );
    }
    Value::Object(object).to_string()
}

/// The committed tab ids of one Session, read when an entry is stored so a
/// closed tab leaves none behind. `None` and an empty list both skip that
/// removal: the Sidebar answers the empty list for a Session whose layout is
/// not adopted as well as for one whose adopted layout holds no tabs, and
/// pruning against that answer would drop entries a restored tab still
/// resolves through.
pub type TaskTabLiveIds<'a> = dyn Fn(&str) -> Option<Vec<String>> + 'a;

/// Last shown task per task tab page, kept in this process and in storage.
///
/// The in-memory copy is authoritative for this process's reads: it keeps the
/// value usable when storage is absent or rejects writes, and it avoids
/// reparsing the stored document on every render.
pub struct TaskTabBindings<'a> {
    memory: std::cell::RefCell<BTreeMap<String, BTreeMap<String, StoredEntry>>>,
    storage: &'a dyn TabBindingStorage,
    live_tab_ids: Option<Box<TaskTabLiveIds<'a>>>,
}

impl<'a> TaskTabBindings<'a> {
    /// One store over the given storage backend.
    pub fn new(storage: &'a dyn TabBindingStorage) -> Self {
        Self {
            memory: std::cell::RefCell::new(BTreeMap::new()),
            storage,
            live_tab_ids: None,
        }
    }

    /// Bind the committed-layout tab id source used to prune writes.
    pub fn with_live_tab_ids(mut self, live: Box<TaskTabLiveIds<'a>>) -> Self {
        self.live_tab_ids = Some(live);
        self
    }

    /// Read the task one page last showed.
    ///
    /// An entry whose kind or contentId differs from the page reading it
    /// belongs to a layout id that has since been reused; the read reports no
    /// task and leaves the document untouched, and [`Self::drop_mismatched`]
    /// removes it after the render.
    pub fn read(&self, session_id: &str, page: &TaskTabPage) -> Option<TaskTabTarget> {
        let document = self.document(session_id);
        let entry = document.get(&page.id)?;
        if entry.kind != page.kind || entry.content_id != page.content_id {
            return None;
        }
        Some(TaskTabTarget {
            session_id: entry.session_id.clone(),
            id: entry.id.clone(),
        })
    }

    /// Drop one page's entry when it recorded another kind or contentId.
    ///
    /// A read reports the mismatch without writing, so the page resolves its
    /// target in a render and drops the entry from an effect; a render the
    /// framework discards must not rewrite what it read.
    pub fn drop_mismatched(&self, session_id: &str, page: &TaskTabPage) {
        let document = self.document(session_id);
        let matches = document
            .get(&page.id)
            .map(|entry| entry.kind == page.kind && entry.content_id == page.content_id);
        if matches == Some(false) {
            self.forget(session_id, page);
        }
    }

    /// Record the task one page now shows.
    pub fn write(&self, session_id: &str, page: &TaskTabPage, target: &TaskTabTarget) {
        let mut entries = self.document(session_id);
        entries.insert(
            page.id.clone(),
            StoredEntry {
                kind: page.kind.clone(),
                content_id: page.content_id.clone(),
                session_id: target.session_id.clone(),
                id: target.id.clone(),
            },
        );
        self.store(session_id, entries);
    }

    /// Drop one page's entry once a read that succeeded after the tab appeared
    /// shows its task is gone.
    pub fn forget(&self, session_id: &str, page: &TaskTabPage) {
        let mut entries = self.document(session_id);
        entries.remove(&page.id);
        self.store(session_id, entries);
    }

    /// Release this process's cached documents.
    pub fn clear(&self) {
        self.memory.borrow_mut().clear();
    }

    /// One Session's entries, from this process or from storage.
    fn document(&self, session_id: &str) -> BTreeMap<String, StoredEntry> {
        if let Some(cached) = self.memory.borrow().get(session_id) {
            return cached.clone();
        }
        let key = format!("{PREFIX}{session_id}");
        let entries = self
            .storage
            .get(&key)
            .map(|raw| entries_of(&raw))
            .unwrap_or_default();
        self.memory
            .borrow_mut()
            .insert(session_id.to_owned(), entries.clone());
        entries
    }

    /// Replace one Session's entries, dropping those of tabs a non-empty list
    /// of committed ids does not hold, and publish them to this process and to
    /// storage. An empty result removes the Session's key rather than storing
    /// an empty document.
    fn store(&self, session_id: &str, entries: BTreeMap<String, StoredEntry>) {
        let live = self.live_tab_ids.as_ref().and_then(|ids| ids(session_id));
        let kept = match &live {
            None => entries,
            Some(live) if live.is_empty() => entries,
            Some(live) => entries
                .into_iter()
                .filter(|(tab_id, _)| live.iter().any(|id| id == tab_id))
                .collect(),
        };
        self.memory
            .borrow_mut()
            .insert(session_id.to_owned(), kept.clone());
        let key = format!("{PREFIX}{session_id}");
        if kept.is_empty() {
            self.storage.remove(&key);
        } else {
            self.storage.set(&key, &document_json(&kept));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "session.with.dot";
    const OTHER_SESSION: &str = "session-other";

    fn page(id: &str) -> TaskTabPage {
        TaskTabPage {
            id: id.to_owned(),
            kind: "scheduleTask".to_owned(),
            content_id: "sidebar://scheduleTask".to_owned(),
        }
    }

    fn target(id: &str) -> TaskTabTarget {
        TaskTabTarget {
            session_id: SESSION.to_owned(),
            id: id.to_owned(),
        }
    }

    fn key(session: &str) -> String {
        format!("{PREFIX}{session}")
    }

    #[test]
    fn recovers_last_shown_task_after_reload() {
        let storage = MemoryTabBindingStorage::new();
        let bindings = TaskTabBindings::new(&storage);
        assert_eq!(bindings.read(SESSION, &page("tab1")), None);
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        let reloaded = TaskTabBindings::new(&storage);
        assert_eq!(
            reloaded.read(SESSION, &page("tab1")),
            Some(target("task-1"))
        );
    }

    #[test]
    fn keeps_one_entry_per_tab_and_one_document_per_session() {
        let storage = MemoryTabBindingStorage::new();
        let bindings = TaskTabBindings::new(&storage);
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        bindings.write(SESSION, &page("tab2"), &target("task-2"));
        bindings.write(
            OTHER_SESSION,
            &page("tab1"),
            &TaskTabTarget {
                session_id: OTHER_SESSION.to_owned(),
                id: "task-3".to_owned(),
            },
        );
        let reloaded = TaskTabBindings::new(&storage);
        assert_eq!(
            reloaded.read(SESSION, &page("tab1")),
            Some(target("task-1"))
        );
        assert_eq!(
            reloaded.read(SESSION, &page("tab2")),
            Some(target("task-2"))
        );
        assert!(reloaded.read(OTHER_SESSION, &page("tab1")).is_some());
        assert_eq!(storage.len(), 2);
    }

    #[test]
    fn keeps_only_the_last_task_one_page_showed() {
        let storage = MemoryTabBindingStorage::new();
        let bindings = TaskTabBindings::new(&storage);
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        bindings.write(SESSION, &page("tab1"), &target("task-2"));
        let reloaded = TaskTabBindings::new(&storage);
        assert_eq!(
            reloaded.read(SESSION, &page("tab1")),
            Some(target("task-2"))
        );
        assert_eq!(storage.len(), 1);
    }

    #[test]
    fn stores_only_page_identity_and_target() {
        let storage = MemoryTabBindingStorage::new();
        let bindings = TaskTabBindings::new(&storage);
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        let raw = storage.get(&key(SESSION)).unwrap();
        assert_eq!(
            raw,
            serde_json::json!({
                "tab1": {
                    "kind": "scheduleTask",
                    "contentId": "sidebar://scheduleTask",
                    "sessionId": SESSION,
                    "id": "task-1",
                }
            })
            .to_string()
        );
    }

    #[test]
    fn drops_entries_saved_for_another_kind_or_content_id() {
        for reader in [
            TaskTabPage {
                kind: "guide".to_owned(),
                ..page("tab1")
            },
            TaskTabPage {
                content_id: "sidebar://guide".to_owned(),
                ..page("tab1")
            },
        ] {
            let storage = MemoryTabBindingStorage::new();
            let bindings = TaskTabBindings::new(&storage);
            bindings.write(SESSION, &page("tab1"), &target("task-1"));
            // The read is pure: a mismatched entry is ignored, nothing rewritten.
            assert_eq!(bindings.read(SESSION, &reader), None);
            assert_eq!(storage.len(), 1);
            bindings.drop_mismatched(SESSION, &reader);
            let reloaded = TaskTabBindings::new(&storage);
            assert_eq!(reloaded.read(SESSION, &page("tab1")), None);
            assert_eq!(storage.len(), 0);
        }
    }

    #[test]
    fn keeps_matching_entry_when_dropping_mismatches() {
        let storage = MemoryTabBindingStorage::new();
        let bindings = TaskTabBindings::new(&storage);
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        bindings.drop_mismatched(SESSION, &page("tab1"));
        assert_eq!(
            bindings.read(SESSION, &page("tab1")),
            Some(target("task-1"))
        );
        // A page with no entry at all is a no-op too.
        bindings.drop_mismatched(SESSION, &page("tab2"));
        assert_eq!(storage.len(), 1);
    }

    #[test]
    fn drops_entries_of_tabs_the_committed_layout_no_longer_holds() {
        let storage = MemoryTabBindingStorage::new();
        let live = std::cell::RefCell::new(Some(vec!["tab1".to_owned(), "tab2".to_owned()]));
        let bindings = TaskTabBindings::new(&storage).with_live_tab_ids(Box::new({
            let live = &live;
            move |_session: &str| live.borrow().clone()
        }));
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        bindings.write(SESSION, &page("tab2"), &target("task-2"));
        *live.borrow_mut() = Some(vec!["tab2".to_owned()]);
        bindings.write(SESSION, &page("tab2"), &target("task-3"));
        let reloaded = TaskTabBindings::new(&storage);
        assert_eq!(reloaded.read(SESSION, &page("tab1")), None);
        assert_eq!(
            reloaded.read(SESSION, &page("tab2")),
            Some(target("task-3"))
        );
    }

    #[test]
    fn keeps_every_entry_while_committed_layout_unknown_or_empty() {
        let storage = MemoryTabBindingStorage::new();
        let live = std::cell::RefCell::new(None);
        let bindings = TaskTabBindings::new(&storage).with_live_tab_ids(Box::new({
            let live = &live;
            move |_session: &str| live.borrow().clone()
        }));
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        *live.borrow_mut() = Some(Vec::new());
        bindings.write(SESSION, &page("tab2"), &target("task-2"));
        let reloaded = TaskTabBindings::new(&storage);
        assert_eq!(
            reloaded.read(SESSION, &page("tab1")),
            Some(target("task-1"))
        );
        assert_eq!(
            reloaded.read(SESSION, &page("tab2")),
            Some(target("task-2"))
        );
    }

    #[test]
    fn removes_page_entry_and_session_key_with_last_entry() {
        let storage = MemoryTabBindingStorage::new();
        let bindings = TaskTabBindings::new(&storage);
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        bindings.write(SESSION, &page("tab2"), &target("task-2"));
        bindings.forget(SESSION, &page("tab1"));
        let reloaded = TaskTabBindings::new(&storage);
        assert_eq!(reloaded.read(SESSION, &page("tab1")), None);
        assert_eq!(
            reloaded.read(SESSION, &page("tab2")),
            Some(target("task-2"))
        );
        bindings.forget(SESSION, &page("tab2"));
        assert_eq!(storage.len(), 0);
        assert_eq!(bindings.read(SESSION, &page("tab2")), None);
    }

    #[test]
    fn ignores_unreadable_stored_documents() {
        for raw in ["{broken", "null", "42", "\"text\"", "[]"] {
            let storage = MemoryTabBindingStorage::new();
            let bindings = TaskTabBindings::new(&storage);
            bindings.write(SESSION, &page("tab1"), &target("task-1"));
            storage.insert_raw(&key(SESSION), raw);
            let reloaded = TaskTabBindings::new(&storage);
            assert_eq!(reloaded.read(SESSION, &page("tab1")), None, "raw {raw}");
        }
    }

    #[test]
    fn keeps_wellformed_entries_beside_malformed_ones() {
        let storage = MemoryTabBindingStorage::new();
        let bindings = TaskTabBindings::new(&storage);
        bindings.write(SESSION, &page("tab1"), &target("task-1"));
        storage.insert_raw(
            &key(SESSION),
            &serde_json::json!({
                "tab1": {
                    "kind": "scheduleTask",
                    "contentId": "sidebar://scheduleTask",
                    "sessionId": SESSION,
                    "id": "task-1",
                },
                "broken": { "kind": 4 },
                "scalar": 7,
            })
            .to_string(),
        );
        let reloaded = TaskTabBindings::new(&storage);
        assert_eq!(
            reloaded.read(SESSION, &page("tab1")),
            Some(target("task-1"))
        );
    }
}
