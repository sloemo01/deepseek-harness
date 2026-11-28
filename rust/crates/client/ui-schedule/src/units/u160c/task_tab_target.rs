//! Resolve the task one task tab shows, ported from `task-tab-target.ts`.
//!
//! The durable binding store itself is included here as the minimal native
//! dependency seam the resolution contract reads and writes. Browser
//! `localStorage` is represented by [`TaskTabStorage`]; the window memory copy
//! remains authoritative exactly as in the oracle.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The Sidebar fields that identify one task tab page across a reload.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TaskTabPage {
    pub id: String,
    pub kind: String,
    pub content_id: String,
}

/// The task one tab page last showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTabTarget {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: String,
}

/// One stored entry: the page it belongs to and the task it showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredEntry {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    pub id: String,
    pub kind: String,
    #[serde(rename = "contentId")]
    pub content_id: String,
}

/// Storage prefix; one key per Session holds that Session's entries.
pub const TASK_TAB_STORAGE_PREFIX: &str = "dsh.schedule.task-tab.v1.";

/// Narrow one stored value to a task tab entry.
fn entry_of(value: &Value) -> Option<StoredEntry> {
    serde_json::from_value(value.clone()).ok()
}

/// Narrow one stored Session document to its well-formed entries.
pub fn entries_of(raw: &str) -> Vec<(String, StoredEntry)> {
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    object
        .iter()
        .filter_map(|(tab_id, value)| entry_of(value).map(|entry| (tab_id.clone(), entry)))
        .collect()
}

fn document_get<'a>(
    document: &'a [(String, StoredEntry)],
    tab_id: &str,
) -> Option<&'a StoredEntry> {
    document
        .iter()
        .find(|(id, _)| id.as_str() == tab_id)
        .map(|(_, entry)| entry)
}

fn document_insert(document: &mut Vec<(String, StoredEntry)>, tab_id: String, entry: StoredEntry) {
    if let Some((_, existing)) = document.iter_mut().find(|(id, _)| id.as_str() == tab_id) {
        *existing = entry;
    } else {
        document.push((tab_id, entry));
    }
}

fn document_remove(document: &mut Vec<(String, StoredEntry)>, tab_id: &str) {
    if let Some(index) = document.iter().position(|(id, _)| id.as_str() == tab_id) {
        document.remove(index);
    }
}

/// Native equivalent of the tiny `localStorage` surface the bindings use.
pub trait TaskTabStorage {
    fn get(&self, key: &str) -> Result<Option<String>, ()>;
    fn set(&self, key: &str, value: &str) -> Result<(), ()>;
    fn remove(&self, key: &str) -> Result<(), ()>;
}

/// In-memory storage useful for tests and for windows without durable storage.
#[derive(Default)]
pub struct MemoryTaskTabStorage {
    values: RefCell<BTreeMap<String, String>>,
}

impl TaskTabStorage for MemoryTaskTabStorage {
    fn get(&self, key: &str) -> Result<Option<String>, ()> {
        Ok(self.values.borrow().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), ()> {
        self.values
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), ()> {
        self.values.borrow_mut().remove(key);
        Ok(())
    }
}

/// Read the committed layout's tab ids for one Session when an entry is stored.
pub type TaskTabLiveIds = Rc<dyn Fn(&str) -> Option<Vec<String>>>;

type Document = Vec<(String, StoredEntry)>;
type Documents = BTreeMap<String, Document>;

/// Last shown task per task tab page, kept in this window and in storage.
pub struct TaskTabBindings {
    memory: RefCell<Documents>,
    storage: Option<Rc<dyn TaskTabStorage>>,
    live_tab_ids: Option<TaskTabLiveIds>,
}

impl TaskTabBindings {
    pub fn new(
        storage: Option<Rc<dyn TaskTabStorage>>,
        live_tab_ids: Option<TaskTabLiveIds>,
    ) -> Self {
        Self {
            memory: RefCell::new(BTreeMap::new()),
            storage,
            live_tab_ids,
        }
    }

    /// In-memory bindings with no durable backing store.
    pub fn memory_only() -> Self {
        Self::new(None, None)
    }

    /// Read the task one page last showed. A mismatched entry reports no task
    /// and is left untouched for the post-render drop.
    pub fn read(&self, session_id: &str, page: &TaskTabPage) -> Option<TaskTabTarget> {
        let document = self.document(session_id);
        let entry = document_get(&document, &page.id)?;
        if entry.kind != page.kind || entry.content_id != page.content_id {
            return None;
        }
        Some(TaskTabTarget {
            session_id: entry.session_id.clone(),
            id: entry.id.clone(),
        })
    }

    /// Drop one page's entry when it recorded another kind or content id.
    pub fn drop_mismatched(&self, session_id: &str, page: &TaskTabPage) {
        let document = self.document(session_id);
        let Some(entry) = document_get(&document, &page.id) else {
            return;
        };
        if entry.kind == page.kind && entry.content_id == page.content_id {
            return;
        }
        self.forget(session_id, page);
    }

    /// Record the task one page now shows.
    pub fn write(&self, session_id: &str, page: &TaskTabPage, target: &TaskTabTarget) {
        let mut entries = self.document(session_id);
        document_insert(
            &mut entries,
            page.id.clone(),
            StoredEntry {
                session_id: target.session_id.clone(),
                id: target.id.clone(),
                kind: page.kind.clone(),
                content_id: page.content_id.clone(),
            },
        );
        self.store(session_id, entries);
    }

    /// Drop one page's entry once a post-appearance read shows its task is gone.
    pub fn forget(&self, session_id: &str, page: &TaskTabPage) {
        let mut entries = self.document(session_id);
        document_remove(&mut entries, &page.id);
        self.store(session_id, entries);
    }

    /// Release this window's cached documents.
    pub fn clear(&self) {
        self.memory.borrow_mut().clear();
    }

    fn document(&self, session_id: &str) -> Document {
        if let Some(cached) = self.memory.borrow().get(session_id) {
            return cached.clone();
        }
        let Some(storage) = &self.storage else {
            return Vec::new();
        };
        let key = format!("{TASK_TAB_STORAGE_PREFIX}{session_id}");
        let Ok(Some(raw)) = storage.get(&key) else {
            return Vec::new();
        };
        let entries = entries_of(&raw);
        self.memory
            .borrow_mut()
            .insert(session_id.to_owned(), entries.clone());
        entries
    }

    fn store(&self, session_id: &str, entries: Document) {
        let live = self.live_tab_ids.as_ref().and_then(|read| read(session_id));
        let kept = match live {
            Some(live) if !live.is_empty() => entries
                .into_iter()
                .filter(|(tab_id, _)| live.iter().any(|id| id == tab_id))
                .collect::<Document>(),
            _ => entries,
        };
        self.memory
            .borrow_mut()
            .insert(session_id.to_owned(), kept.clone());
        let Some(storage) = &self.storage else {
            return;
        };
        let key = format!("{TASK_TAB_STORAGE_PREFIX}{session_id}");
        let result = if kept.is_empty() {
            storage.remove(&key)
        } else {
            let object = kept
                .iter()
                .map(|(tab_id, entry)| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(tab_id).unwrap_or_else(|_| "null".into()),
                        serde_json::to_string(entry).unwrap_or_else(|_| "null".into())
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            storage.set(&key, &format!("{{{object}}}"))
        };
        if result.is_err() {
            dsh_prelude::tracing::error!("Task tab binding persistence failed");
        }
    }

    #[cfg(test)]
    fn stored_document(&self, session_id: &str) -> Document {
        self.document(session_id)
    }
}

/// Navigation the tab's last open carried; a restored record carries no parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskTabNavigation {
    pub params: Option<Value>,
    pub revision: u64,
}

/// The layout and navigation fields one task tab carries.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskTabSource {
    pub id: String,
    pub kind: String,
    pub content_id: String,
    pub navigation: TaskTabNavigation,
}

impl TaskTabSource {
    pub fn page(&self) -> TaskTabPage {
        TaskTabPage {
            id: self.id.clone(),
            kind: self.kind.clone(),
            content_id: self.content_id.clone(),
        }
    }
}

/// The task one task tab resolves, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskTabTargetResolution {
    pub navigated: bool,
    pub navigation: Option<TaskTabTarget>,
    pub recovered: Option<TaskTabTarget>,
    pub params: Option<TaskTabTarget>,
}

/// Narrow arbitrary Sidebar navigation parameters to this type's target.
///
/// This is the same shape `scheduleTaskParams` recognizes. Values crossing a
/// JSON boundary are validated as strings here rather than blindly coerced.
pub fn task_target_from_params(params: Option<&Value>) -> Option<TaskTabTarget> {
    let object = params?.as_object()?;
    let session_id = object.get("sessionId")?.as_str()?.to_owned();
    let id = object.get("id")?.as_str()?.to_owned();
    Some(TaskTabTarget { session_id, id })
}

/// Resolve the task one task tab shows from its navigation or its stored binding.
///
/// Resolution is pure. [`commit_task_tab_target_effects`] performs the writes
/// the oracle intentionally defers until after render commit.
pub fn resolve_task_tab_target(
    session_id: &str,
    tab: &TaskTabSource,
    task_bindings: &TaskTabBindings,
) -> TaskTabTargetResolution {
    let navigation = task_target_from_params(tab.navigation.params.as_ref());
    let navigated = tab.navigation.params.is_some();
    let recovered = if navigated {
        None
    } else {
        task_bindings.read(session_id, &tab.page())
    };
    let params = navigation.clone().or_else(|| recovered.clone());
    TaskTabTargetResolution {
        navigated,
        navigation,
        recovered,
        params,
    }
}

/// Post-render storage effects of one resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskTabTargetEffect {
    WriteNavigation,
    DropMismatched,
}

/// Effects this resolution must apply after commit, in the oracle's order.
pub fn task_tab_target_effects(resolution: &TaskTabTargetResolution) -> Vec<TaskTabTargetEffect> {
    let mut effects = Vec::new();
    if resolution.navigation.is_some() {
        effects.push(TaskTabTargetEffect::WriteNavigation);
    }
    if !resolution.navigated {
        effects.push(TaskTabTargetEffect::DropMismatched);
    }
    effects
}

/// Apply the deferred effects of one resolution.
pub fn commit_task_tab_target_effects(
    session_id: &str,
    tab: &TaskTabSource,
    task_bindings: &TaskTabBindings,
    resolution: &TaskTabTargetResolution,
) {
    if let Some(navigation) = &resolution.navigation {
        task_bindings.write(session_id, &tab.page(), navigation);
    }
    if !resolution.navigated {
        task_bindings.drop_mismatched(session_id, &tab.page());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tab(params: Option<Value>) -> TaskTabSource {
        TaskTabSource {
            id: "tab".into(),
            kind: "scheduleTask".into(),
            content_id: "content".into(),
            navigation: TaskTabNavigation {
                params,
                revision: 7,
            },
        }
    }

    fn target() -> TaskTabTarget {
        TaskTabTarget {
            session_id: "session".into(),
            id: "task".into(),
        }
    }

    #[test]
    fn navigation_wins_over_recovered_binding() {
        let bindings = TaskTabBindings::memory_only();
        let source = tab(Some(json!({"sessionId":"session","id":"task"})));
        let resolution = resolve_task_tab_target("session", &source, &bindings);
        assert!(resolution.navigated);
        assert_eq!(resolution.navigation, Some(target()));
        assert_eq!(resolution.recovered, None);
        assert_eq!(resolution.params, Some(target()));
    }

    #[test]
    fn restored_tab_reads_matching_binding_and_drops_mismatch_only_on_commit() {
        let bindings = TaskTabBindings::memory_only();
        let source = tab(None);
        bindings.write("session", &source.page(), &target());
        let resolution = resolve_task_tab_target("session", &source, &bindings);
        assert_eq!(resolution.recovered, Some(target()));
        assert_eq!(resolution.params, Some(target()));

        let wrong = TaskTabPage {
            id: "tab".into(),
            kind: "other".into(),
            content_id: "content".into(),
        };
        assert_eq!(bindings.read("session", &wrong), None);
        assert!(
            bindings
                .stored_document("session")
                .iter()
                .any(|(id, _)| id == "tab")
        );
        bindings.drop_mismatched("session", &wrong);
        assert!(
            !bindings
                .stored_document("session")
                .iter()
                .any(|(id, _)| id == "tab")
        );
    }

    #[test]
    fn effects_write_navigation_and_drop_restored_mismatch() {
        let navigated = TaskTabTargetResolution {
            navigated: true,
            navigation: Some(target()),
            recovered: None,
            params: Some(target()),
        };
        assert_eq!(
            task_tab_target_effects(&navigated),
            vec![TaskTabTargetEffect::WriteNavigation],
        );
        let restored = TaskTabTargetResolution {
            navigated: false,
            navigation: None,
            recovered: Some(target()),
            params: Some(target()),
        };
        assert_eq!(
            task_tab_target_effects(&restored),
            vec![TaskTabTargetEffect::DropMismatched],
        );
    }

    #[test]
    fn storage_round_trips_and_prunes_closed_tabs() {
        let storage = Rc::new(MemoryTaskTabStorage::default());
        let live: TaskTabLiveIds = Rc::new(|_| Some(vec!["tab".to_owned()]));
        let bindings = TaskTabBindings::new(Some(storage), Some(live));
        let source = tab(None);
        bindings.write("session", &source.page(), &target());
        let other = TaskTabPage {
            id: "closed".into(),
            kind: "scheduleTask".into(),
            content_id: "content".into(),
        };
        bindings.write("session", &other, &target());
        let document = bindings.stored_document("session");
        assert!(document.iter().any(|(id, _)| id == "tab"));
        assert!(!document.iter().any(|(id, _)| id == "closed"));
    }
}
