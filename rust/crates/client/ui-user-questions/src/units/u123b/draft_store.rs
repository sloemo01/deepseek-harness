//! Session-scoped draft store migrated from `client/draft-store.ts`.
//!
//! The browser engine persists the whole state as JSON at
//! `dsh.user-questions.drafts.v1.<session>`. Native storage is injected at the
//! key-value seam; in-memory instances retain identical action semantics when
//! no persistence adapter is installed.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_prelude::serde::{Deserialize, Serialize};

pub const QUESTION_DRAFT_PERSIST_KEY: &str = "dsh.user-questions.drafts.v1";

/// One in-progress answer, including an explicit skip.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionDraftAnswer {
    pub selected: Vec<String>,
    pub custom: String,
    pub skipped: bool,
}

/// Local indefinite-wait choice restored with the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuestionDraftWait {
    Editing,
    Waiting,
}

/// Navigation and answer drafts for one pending request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionDraftProgress {
    pub index: usize,
    pub drafts: Vec<QuestionDraftAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<QuestionDraftWait>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct QuestionDraftState {
    #[serde(rename = "progressByRequest")]
    pub progress_by_request: HashMap<String, QuestionDraftProgress>,
}

impl<'de> Deserialize<'de> for QuestionDraftState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        // Rehydration is deliberately tolerant per request, like the browser's
        // plain-object store plus the composer's shape validation: one stale or
        // malformed entry must not erase every other draft in the whole-value payload.
        #[derive(Deserialize)]
        struct RawState {
            #[serde(rename = "progressByRequest", default)]
            progress_by_request: HashMap<String, dsh_prelude::serde_json::Value>,
        }
        let raw = RawState::deserialize(deserializer)?;
        let progress_by_request = raw
            .progress_by_request
            .into_iter()
            .filter_map(|(key, value)| {
                dsh_prelude::serde_json::from_value::<QuestionDraftProgress>(value)
                    .ok()
                    .map(|progress| (key, progress))
            })
            .collect();
        Ok(Self {
            progress_by_request,
        })
    }
}

/// Key-value persistence adapter used by the native shell. Methods deliberately
/// mirror localStorage's failure-containment contract: storage errors disable
/// persistence, never the store.
pub trait KeyValueStorage: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str);
    fn remove(&self, key: &str);
}

/// In-memory storage with localStorage semantics, primarily for tests.
#[derive(Default)]
pub struct MemoryKeyValueStorage {
    values: Mutex<HashMap<String, String>>,
}

impl KeyValueStorage for MemoryKeyValueStorage {
    fn get(&self, key: &str) -> Option<String> {
        self.values
            .lock()
            .expect("memory storage poisoned")
            .get(key)
            .cloned()
    }

    fn set(&self, key: &str, value: &str) {
        self.values
            .lock()
            .expect("memory storage poisoned")
            .insert(key.to_owned(), value.to_owned());
    }

    fn remove(&self, key: &str) {
        self.values
            .lock()
            .expect("memory storage poisoned")
            .remove(key);
    }
}

struct DraftStoreInner {
    state: QuestionDraftState,
    listeners: HashMap<u64, Arc<dyn Fn() + Send + Sync>>,
    next_listener: u64,
}

/// Live per-session draft-store instance.
pub struct QuestionDraftStore {
    inner: Arc<Mutex<DraftStoreInner>>,
    persist_key: Option<String>,
    storage: Option<Arc<dyn KeyValueStorage>>,
}

impl Clone for QuestionDraftStore {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            persist_key: self.persist_key.clone(),
            storage: self.storage.clone(),
        }
    }
}

impl QuestionDraftStore {
    fn new(storage: Option<Arc<dyn KeyValueStorage>>, persist_key: Option<String>) -> Self {
        let state = persist_key
            .as_deref()
            .zip(storage.as_ref())
            .and_then(|(key, storage)| storage.get(key))
            .and_then(|raw| dsh_prelude::serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(DraftStoreInner {
                state,
                listeners: HashMap::new(),
                next_listener: 0,
            })),
            persist_key,
            storage,
        }
    }

    /// Read the stable current state snapshot.
    pub fn snapshot(&self) -> QuestionDraftState {
        self.inner
            .lock()
            .expect("question draft store poisoned")
            .state
            .clone()
    }

    /// Subscribe to state changes.
    pub fn subscribe(
        &self,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> impl FnOnce() + 'static {
        let id = {
            let mut inner = self.inner.lock().expect("question draft store poisoned");
            inner.next_listener += 1;
            let id = inner.next_listener;
            inner.listeners.insert(id, Arc::new(listener));
            id
        };
        let inner = self.inner.clone();
        move || {
            inner
                .lock()
                .expect("question draft store poisoned")
                .listeners
                .remove(&id);
        }
    }

    fn publish(&self) {
        let (state, listeners) = {
            let inner = self.inner.lock().expect("question draft store poisoned");
            (
                inner.state.clone(),
                inner.listeners.values().cloned().collect::<Vec<_>>(),
            )
        };
        if let (Some(key), Some(storage)) = (&self.persist_key, &self.storage)
            && let Ok(raw) = dsh_prelude::serde_json::to_string(&state)
        {
            storage.set(key, &raw);
        }
        for listener in listeners {
            listener();
        }
    }

    /// Replace one request's progress wholesale.
    pub fn replace(&self, request_key: impl Into<String>, progress: QuestionDraftProgress) {
        self.inner
            .lock()
            .expect("question draft store poisoned")
            .state
            .progress_by_request
            .insert(request_key.into(), progress);
        self.publish();
    }

    /// Clear one request's draft, ignoring cleanup for another request.
    pub fn clear(&self, request_key: &str) {
        // The browser action republishes its replacement object even when the
        // key was already absent; preserving that notification keeps reactive
        // consumers indistinguishable from the source engine.
        self.inner
            .lock()
            .expect("question draft store poisoned")
            .state
            .progress_by_request
            .remove(request_key);
        self.publish();
    }

    /// Prune every draft no live card owns.
    pub fn prune(&self, keep: &[String]) {
        let live = keep
            .iter()
            .cloned()
            .collect::<std::collections::HashSet<_>>();
        self.inner
            .lock()
            .expect("question draft store poisoned")
            .state
            .progress_by_request
            .retain(|key, _| live.contains(key));
        self.publish();
    }

    /// Explicitly drop this instance's persisted value.
    pub fn clear_persisted(&self) {
        if let (Some(key), Some(storage)) = (&self.persist_key, &self.storage) {
            storage.remove(key);
        }
    }
}

/// Factory registered with the slot framework. Handles are values, not module-global instances.
pub struct QuestionDraftStoreFactory {
    storage: Option<Arc<dyn KeyValueStorage>>,
}

impl QuestionDraftStoreFactory {
    pub fn new(storage: Option<Arc<dyn KeyValueStorage>>) -> Self {
        Self { storage }
    }

    /// Construct a live instance. Session keys suffix the persistence identity exactly like
    /// the browser store engine; root scope uses the base key.
    pub fn create(&self, scope_key: Option<&str>) -> QuestionDraftStore {
        let persist_key = scope_key.map_or_else(
            || QUESTION_DRAFT_PERSIST_KEY.to_owned(),
            |scope| format!("{QUESTION_DRAFT_PERSIST_KEY}.{scope}"),
        );
        QuestionDraftStore::new(self.storage.clone(), Some(persist_key))
    }
}

/// Declare the question composer's Session store.
pub fn create_question_draft_store() -> QuestionDraftStoreFactory {
    QuestionDraftStoreFactory::new(None)
}

/// Factory with native persistence installed by the host shell.
pub fn create_persistent_question_draft_store(
    storage: Arc<dyn KeyValueStorage>,
) -> QuestionDraftStoreFactory {
    QuestionDraftStoreFactory::new(Some(storage))
}

/// Accept persisted progress only when it still describes this exact batch shape.
pub fn is_question_draft_progress(
    value: &dsh_prelude::serde_json::Value,
    question_count: usize,
) -> bool {
    let Some(progress) = value.as_object() else {
        return false;
    };
    let index_valid = progress
        .get("index")
        .and_then(|index| index.as_u64())
        .is_some_and(|index| (index as usize) < question_count);
    let drafts_valid = progress
        .get("drafts")
        .and_then(|drafts| drafts.as_array())
        .is_some_and(|drafts| {
            drafts.len() == question_count
                && drafts.iter().all(|draft| {
                    draft
                        .get("selected")
                        .and_then(|selected| selected.as_array())
                        .is_some_and(|selected| selected.iter().all(|label| label.is_string()))
                        && draft.get("custom").is_some_and(|custom| custom.is_string())
                        && draft
                            .get("skipped")
                            .is_some_and(|skipped| skipped.is_boolean())
                })
        });
    let wait_valid = progress.get("wait").is_none_or(|wait| {
        wait.as_str()
            .is_some_and(|wait| matches!(wait, "editing" | "waiting"))
    });
    index_valid && drafts_valid && wait_valid
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress() -> QuestionDraftProgress {
        QuestionDraftProgress {
            index: 1,
            drafts: vec![QuestionDraftAnswer {
                selected: vec!["Fast".into()],
                custom: String::new(),
                skipped: false,
            }],
            wait: None,
        }
    }

    #[test]
    fn actions_replace_clear_and_prune() {
        let store = create_question_draft_store().create(Some("session-one"));
        store.replace("question:one", progress());
        store.replace(
            "question:two",
            QuestionDraftProgress {
                index: 0,
                drafts: vec![QuestionDraftAnswer::default()],
                wait: None,
            },
        );
        store.clear("question:older");
        assert_eq!(store.snapshot().progress_by_request.len(), 2);
        store.prune(&["question:one".to_owned()]);
        assert!(
            store
                .snapshot()
                .progress_by_request
                .contains_key("question:one")
        );
        assert!(
            !store
                .snapshot()
                .progress_by_request
                .contains_key("question:two")
        );
    }

    #[test]
    fn persisted_state_uses_scoped_whole_json() {
        let storage = Arc::new(MemoryKeyValueStorage::default());
        let factory = create_persistent_question_draft_store(storage.clone());
        factory
            .create(Some("session-one"))
            .replace("question:one", progress());
        let raw = storage
            .get("dsh.user-questions.drafts.v1.session-one")
            .expect("persisted draft");
        assert!(raw.contains("progressByRequest"));
        assert!(
            factory
                .create(Some("session-one"))
                .snapshot()
                .progress_by_request
                .contains_key("question:one")
        );
        assert!(
            factory
                .create(Some("session-two"))
                .snapshot()
                .progress_by_request
                .is_empty()
        );
    }
}
