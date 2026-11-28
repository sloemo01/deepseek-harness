//! Per-session Conversation store, draft persistence, pins, and view selection.

use std::collections::HashMap;
use std::sync::Arc;

use dsh_client_store::units::u139b::{
    KeyValueStorage, StoreAction, StoreHandle, StoreSpec, define_store,
};
use dsh_prelude::serde_json::Value;

use crate::units::u117a::draft::parse_stored_draft;
use crate::units::u117a::draft_editor::{DraftInput, DraftSnapshot};
use crate::units::u117c::session::ViewTab;

pub const CONVERSATION_STORE_KEY: &str = "dsh.conversation";

/// One-shot focus request addressed to a Conversation View.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationViewRequest {
    pub view: String,
    pub focus: String,
}

/// Per-session state owned by the target-neutral Conversation shell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationStoreState {
    pub draft: DraftInput,
    pub view: Option<String>,
    pub view_request: Option<ConversationViewRequest>,
}

impl Default for ConversationStoreState {
    fn default() -> Self {
        Self {
            draft: DraftInput::Text(String::new()),
            view: None,
            view_request: None,
        }
    }
}

fn json_to_string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn json_to_draft(value: &Value) -> DraftInput {
    if let Some(text) = value.as_str() {
        DraftInput::Text(text.to_owned())
    } else {
        dsh_prelude::serde_json::from_value(value.clone())
            .unwrap_or_else(|_| DraftInput::Text(String::new()))
    }
}

/// Declare per-session draft persistence and View selection.
///
/// The returned handle is the native equivalent of the TypeScript
/// `defineStore` declaration. Session-scoped instances suffix the persistence
/// key as `<dsh.conversation>.<sessionId>` in the store engine.
pub fn create_conversation_store(
    storage: Option<Arc<dyn KeyValueStorage>>,
) -> StoreHandle<ConversationStoreState> {
    let mut actions: HashMap<String, StoreAction<ConversationStoreState>> = HashMap::new();
    actions.insert(
        "setDraft".into(),
        Arc::new(|draft, params| {
            if let Some(value) = params.first() {
                draft.draft = json_to_draft(value);
            }
        }),
    );
    actions.insert(
        "setView".into(),
        Arc::new(|draft, params| {
            if let Some(view) = params.first().and_then(json_to_string) {
                draft.view = Some(view);
            }
        }),
    );
    actions.insert(
        "openView".into(),
        Arc::new(|draft, params| {
            if let (Some(view), Some(focus)) = (
                params.first().and_then(json_to_string),
                params.get(1).and_then(json_to_string),
            ) {
                draft.view = Some(view.clone());
                draft.view_request = Some(ConversationViewRequest { view, focus });
            }
        }),
    );
    actions.insert(
        "completeViewRequest".into(),
        Arc::new(|draft, _| {
            draft.view_request = None;
        }),
    );
    define_store(
        StoreSpec {
            init: Arc::new(ConversationStoreState::default),
            persist: Some(CONVERSATION_STORE_KEY.into()),
            actions,
        },
        storage,
    )
}

fn read_scoped(storage: &dyn KeyValueStorage, session_id: &str) -> Option<Value> {
    let raw = storage
        .get(&format!("{CONVERSATION_STORE_KEY}.{session_id}"))
        .ok()??;
    dsh_prelude::serde_json::from_str(&raw).ok()
}

/// Read a session's draft before its input source is published.
/// Absent, unavailable, malformed, or non-conforming storage yields an empty document.
pub fn read_conversation_draft(
    storage: Option<&dyn KeyValueStorage>,
    session_id: &str,
) -> DraftSnapshot {
    let empty = DraftSnapshot {
        text: String::new(),
        references: Vec::new(),
        command: None,
        quotes: None,
    };
    let Some(storage) = storage else { return empty };
    let Some(stored) = read_scoped(storage, session_id) else {
        return empty;
    };
    stored
        .get("draft")
        .and_then(parse_stored_draft)
        .unwrap_or(empty)
}

/// Read the persisted View preference before the Slot store is materialized.
pub fn read_conversation_view_preference(
    storage: Option<&dyn KeyValueStorage>,
    session_id: &str,
) -> Option<String> {
    let stored = read_scoped(storage?, session_id)?;
    stored
        .get("view")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// View whose tab always shows and never enters customization.
pub const FIXED_VIEW_ID: &str = "chat";
/// Fallback View selected when no stored preference resolves to a registered View.
pub const DEFAULT_VIEW_ID: &str = "chat";
/// Registered identity of the trajectory View.
pub const TRAJECTORY_VIEW_ID: &str = "trajectory";

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};
use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ViewPinState {
    unpinned: Vec<String>,
}

/// In-memory pin choices for Conversation View tabs.
pub struct ViewPins {
    store: Arc<SnapshotStore<ViewPinState>>,
}

impl ViewPins {
    pub fn unpinned(&self) -> Vec<String> {
        self.store.get_snapshot().unpinned
    }

    pub fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        self.store.subscribe(listener)
    }

    /// Pin or unpin one View tab; Chat and repeated choices never republish.
    pub fn set_pinned(&self, id: &str, pinned: bool) {
        let current = self.store.get_snapshot().unpinned;
        if id == FIXED_VIEW_ID || pinned != current.iter().any(|entry| entry == id) {
            return;
        }
        let next = if pinned {
            current.into_iter().filter(|entry| entry != id).collect()
        } else {
            let mut next = current;
            next.push(id.to_owned());
            next
        };
        self.store.set(ViewPinState { unpinned: next });
    }
}

/// Create the in-memory View pin list. No legacy localStorage value is restored.
pub fn create_view_pins() -> ViewPins {
    ViewPins {
        store: Arc::new(SnapshotStore::new(
            ViewPinState {
                unpinned: Vec::new(),
            },
            FlushMode::Sync,
            None,
        )),
    }
}

/// Resolve a preferred registered View, then Chat, without choosing another View.
pub fn resolve_active_view(tabs: &[ViewTab], selected_id: Option<&str>) -> Option<ViewTab> {
    let selected = selected_id.and_then(|id| tabs.iter().find(|view| view.id == id));
    selected
        .or_else(|| tabs.iter().find(|view| view.id == DEFAULT_VIEW_ID))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_client_store::units::u139b::MemoryKeyValueStorage;
    use std::sync::Mutex;

    #[test]
    fn pins_are_memory_only_stable_and_ignore_repeats() {
        let pins = create_view_pins();
        assert!(pins.unpinned().is_empty());
        pins.set_pinned("trajectory", false);
        pins.set_pinned("timeline", false);
        assert_eq!(pins.unpinned(), ["trajectory", "timeline"]);
        assert!(create_view_pins().unpinned().is_empty());
        pins.set_pinned("trajectory", true);
        assert_eq!(pins.unpinned(), ["timeline"]);
        let calls = Arc::new(Mutex::new(0usize));
        let calls_clone = Arc::clone(&calls);
        let _unsub = pins.subscribe(Box::new(move || *calls_clone.lock().unwrap() += 1));
        pins.set_pinned("chat", false);
        pins.set_pinned("timeline", false);
        pins.set_pinned("trajectory", true);
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[test]
    fn active_view_prefers_selection_then_chat_only() {
        let tabs = vec![
            ViewTab {
                id: "chat".into(),
                label: "Chat".into(),
            },
            ViewTab {
                id: "custom".into(),
                label: "Custom".into(),
            },
        ];
        assert_eq!(
            resolve_active_view(&tabs, Some("custom")).unwrap().id,
            "custom"
        );
        assert_eq!(
            resolve_active_view(&tabs, Some("removed")).unwrap().id,
            "chat"
        );
        assert_eq!(resolve_active_view(&tabs, None).unwrap().id, "chat");
        assert!(
            resolve_active_view(
                &[ViewTab {
                    id: "custom".into(),
                    label: "Custom".into()
                }],
                None
            )
            .is_none()
        );
    }

    #[test]
    fn scoped_draft_and_view_reads_tolerate_bad_storage() {
        let storage = MemoryKeyValueStorage::default();
        storage
            .set(
                "dsh.conversation.s",
                "{\"view\":\"trajectory\",\"draft\":\"hello\"}",
            )
            .unwrap();
        assert_eq!(
            read_conversation_view_preference(Some(&storage), "s").as_deref(),
            Some("trajectory")
        );
        assert_eq!(read_conversation_draft(Some(&storage), "s").text, "hello");
        storage.set("dsh.conversation.bad", "not json").unwrap();
        assert_eq!(read_conversation_draft(Some(&storage), "bad").text, "");
        assert!(read_conversation_view_preference(Some(&storage), "bad").is_none());
    }
}
