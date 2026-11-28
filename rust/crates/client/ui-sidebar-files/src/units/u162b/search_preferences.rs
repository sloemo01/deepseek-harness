//! Workspace-rooted persisted search preferences.
//!
//! Direct port of `packages/client/ui-sidebar-files/src/client/search-preferences.ts`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_client_store::units::u139b::{ObservableSnapshot, SnapshotStore};
use serde_json::{Map, Value};

use crate::units::u162c::search_rules::{
    WorkspaceSearchPreferences, WorkspaceSearchPreferencesPatch, changed_search_preferences,
    default_search_preferences, read_search_preferences,
};

/// The localStorage key the preferences of every workspace are stored under.
pub const SEARCH_PREFERENCES_KEY: &str = "dsh.sidebar-files.workspace-search.v1";

/// The storage key of one workspace root: trailing `/` and `\` are removed
/// except the separator that makes a filesystem root (`/`, `C:\`, `C:/`).
pub fn workspace_key(cwd: &str) -> String {
    let trimmed = cwd.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return cwd
            .chars()
            .next()
            .map_or_else(String::new, |ch| ch.to_string());
    }
    if trimmed.len() == 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
        && cwd.len() > trimmed.len()
    {
        return cwd.chars().take(3).collect();
    }
    trimmed.to_owned()
}

fn stored_entry<'a>(stored: &'a Value, key: &str) -> Option<&'a Value> {
    stored.as_object()?.get(key)
}

/// Observable preference value for one workspace key. Snapshot values change
/// only when that root's raw entry changes; subscribers are the backing store's.
pub struct WorkspacePreferenceSource {
    key: String,
    store: Arc<SnapshotStore<Value>>,
    seen: Mutex<Option<(Value, WorkspaceSearchPreferences)>>,
}

impl WorkspacePreferenceSource {
    pub fn get_snapshot(&self) -> WorkspaceSearchPreferences {
        let raw = stored_entry(&self.store.get_snapshot(), &self.key).cloned();
        let mut seen = self
            .seen
            .lock()
            .expect("workspace preference cache poisoned");
        if let Some(raw_value) = raw {
            if let Some((seen_raw, preferences)) = seen.as_ref() {
                if seen_raw == &raw_value {
                    return preferences.clone();
                }
            }
            let preferences = read_search_preferences(&raw_value);
            *seen = Some((raw_value, preferences.clone()));
            preferences
        } else {
            *seen = None;
            default_search_preferences()
        }
    }

    pub fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        self.store.subscribe(listener)
    }
}

/// The search preferences of every workspace root, sharing one persisted store.
pub struct WorkspaceSearchPreferenceBook {
    store: Arc<SnapshotStore<Value>>,
    sources: Mutex<HashMap<String, Arc<WorkspacePreferenceSource>>>,
}

impl WorkspaceSearchPreferenceBook {
    pub fn new(store: Arc<SnapshotStore<Value>>) -> Self {
        Self {
            store,
            sources: Mutex::new(HashMap::new()),
        }
    }

    /// Observe one root's preferences. The same normalized root key returns the
    /// same source object.
    pub fn source(&self, cwd: &str) -> Arc<WorkspacePreferenceSource> {
        let key = workspace_key(cwd);
        let mut sources = self
            .sources
            .lock()
            .expect("workspace preference source registry poisoned");
        if let Some(source) = sources.get(&key) {
            return Arc::clone(source);
        }
        let source = Arc::new(WorkspacePreferenceSource {
            key: key.clone(),
            store: Arc::clone(&self.store),
            seen: Mutex::new(None),
        });
        sources.insert(key, Arc::clone(&source));
        source
    }

    /// Change the reader's choice for one root. Only fields named by the patch
    /// change; storage keeps only fields differing from current defaults.
    pub fn update(&self, cwd: &str, patch: WorkspaceSearchPreferencesPatch) {
        let current = self.source(cwd).get_snapshot();
        let preferences = WorkspaceSearchPreferences {
            rules: patch.rules.unwrap_or(current.rules),
            show_hidden: patch.show_hidden.unwrap_or(current.show_hidden),
            respect_gitignore: patch.respect_gitignore.unwrap_or(current.respect_gitignore),
        };
        let key = workspace_key(cwd);
        let stored = self.store.get_snapshot();
        let mut entries: Map<String, Value> = stored
            .as_object()
            .map(|object| {
                object
                    .iter()
                    .filter(|(name, _)| name.as_str() != key)
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(changed) = changed_search_preferences(&preferences) {
            entries.insert(
                key,
                serde_json::to_value(changed).expect("search preferences serialize"),
            );
        }
        self.store.set(Value::Object(entries));
    }
}

/// Keep the preferences of every workspace root in one persisted store.
pub fn create_search_preference_book(
    store: Arc<SnapshotStore<Value>>,
) -> WorkspaceSearchPreferenceBook {
    WorkspaceSearchPreferenceBook::new(store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u162c::search_rules::{ExclusionRule, default_rules};
    use dsh_client_store::units::u139b::FlushMode;
    use serde_json::json;

    fn store(value: Value) -> Arc<SnapshotStore<Value>> {
        Arc::new(SnapshotStore::new(value, FlushMode::Sync, None))
    }

    #[test]
    fn workspace_keys_match_oracle() {
        assert_eq!(workspace_key("/"), "/");
        assert_eq!(workspace_key("/work/app/"), "/work/app");
        assert_eq!(workspace_key("C:\\"), "C:\\");
        assert_eq!(workspace_key("C:/"), "C:/");
        assert_eq!(workspace_key("C:"), "C:");
        assert_eq!(workspace_key("\\\\server\\share\\"), "\\\\server\\share");
    }

    #[test]
    fn roots_share_sources_and_sparse_storage() {
        let backing = store(json!({}));
        let book = create_search_preference_book(backing.clone());
        let first = book.source("/work/app/");
        let second = book.source("/work/app");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(first.get_snapshot(), default_search_preferences());

        let mut rules = default_rules();
        rules.remove(0);
        book.update(
            "/work/app",
            WorkspaceSearchPreferencesPatch {
                rules: Some(rules.clone()),
                show_hidden: None,
                respect_gitignore: None,
            },
        );
        assert_eq!(
            backing.get_snapshot()["/work/app"]["rules"]
                .as_array()
                .unwrap()
                .len(),
            rules.len()
        );
        assert!(
            backing.get_snapshot()["/work/app"]
                .get("showHidden")
                .is_none()
        );
        assert_eq!(first.get_snapshot().rules, rules);
    }

    #[test]
    fn returning_to_defaults_removes_the_entry() {
        let backing = store(json!({}));
        let book = create_search_preference_book(backing.clone());
        book.update(
            "/w",
            WorkspaceSearchPreferencesPatch {
                rules: None,
                show_hidden: Some(true),
                respect_gitignore: None,
            },
        );
        assert!(
            backing
                .get_snapshot()
                .as_object()
                .unwrap()
                .contains_key("/w")
        );
        book.update(
            "/w",
            WorkspaceSearchPreferencesPatch {
                rules: None,
                show_hidden: Some(false),
                respect_gitignore: None,
            },
        );
        assert!(
            !backing
                .get_snapshot()
                .as_object()
                .unwrap()
                .contains_key("/w")
        );
    }

    #[test]
    fn malformed_entries_read_as_defaults_without_dropping_other_fields() {
        let backing = store(json!({
            "/w": {"rules": [{"path": "out", "enabled": false}], "showHidden": true}
        }));
        let book = create_search_preference_book(backing);
        let snapshot = book.source("/w/").get_snapshot();
        assert_eq!(
            snapshot.rules,
            [ExclusionRule {
                path: "out".into(),
                enabled: false
            }]
        );
        assert!(snapshot.show_hidden);
        assert!(snapshot.respect_gitignore);
    }
}
