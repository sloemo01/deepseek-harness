//! Serialized preference transactions; storage owners publish only accepted writes
//! or read diagnostics.

use std::sync::{Arc, Mutex};

use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::{tokio, uuid};
use serde_json;

use super::binding::{ShortcutCommandId, ShortcutPlatform, ShortcutRuntime};
use super::configuration::{
    BindingIssue, DocumentReadError, ShortcutDefinition, ShortcutDocument, ShortcutEdit,
    edit_shortcut_document, effective_shortcuts, parse_shortcut_document,
};

/// Opaque accepted-state identity, invalidated by configuration and catalog changes.
pub type ShortcutRevision = String;

/// Read state retains the last accepted document on failure; loading does not enable commands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShortcutConfigSnapshot {
    pub revision: ShortcutRevision,
    /// Monotonic within one storage-owner lifetime; clients discard out-of-order replies.
    pub sequence: u64,
    pub document: ShortcutDocument,
    pub status: ShortcutConfigStatus,
    pub error: Option<ShortcutConfigError>,
    #[serde(rename = "usingDefaults")]
    pub using_defaults: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutConfigStatus {
    Loading,
    Ready,
    Unreadable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutConfigError {
    Read,
    Invalid,
    Future,
}

/// Save failures never replace effective preferences.
#[derive(Clone, Debug, PartialEq)]
pub struct ShortcutSaveResult {
    pub status: ShortcutSaveStatus,
    pub snapshot: ShortcutConfigSnapshot,
    pub issue: Option<BindingIssue>,
    pub conflicts: Vec<ShortcutCommandId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutSaveStatus {
    Saved,
    Stale,
    Unreadable,
    WriteFailed,
    NotReady,
    Conflict,
}

/// Storage adapter owns path/origin isolation and complete replacement on successful writes.
#[async_trait::async_trait]
pub trait ShortcutStorage: Send + Sync {
    async fn read(&self) -> Result<Option<String>, String>;
    async fn write(&self, raw: &str) -> Result<(), String>;
}

/// Create a disabled initial snapshot for asynchronous adapter startup.
pub fn initial_shortcut_config() -> ShortcutConfigSnapshot {
    ShortcutConfigSnapshot {
        revision: uuid::Uuid::new_v4().to_string(),
        sequence: 0,
        document: ShortcutDocument::default(),
        status: ShortcutConfigStatus::Loading,
        error: None,
        using_defaults: true,
    }
}

struct PersistenceState {
    snapshot: ShortcutConfigSnapshot,
    raw: Option<Option<String>>,
    definitions: Option<Vec<ShortcutDefinition>>,
    active: bool,
}

/// Single-writer coordinator shared by native settings storage and file-backed Desktop storage.
pub struct ShortcutPersistence {
    storage: Arc<dyn ShortcutStorage>,
    runtime: ShortcutRuntime,
    platform: ShortcutPlatform,
    reread_before_write: bool,
    publish: Arc<dyn Fn(ShortcutConfigSnapshot) + Send + Sync>,
    state: Mutex<PersistenceState>,
    write_lock: tokio::sync::Mutex<()>,
}

impl ShortcutPersistence {
    pub fn new(
        storage: Arc<dyn ShortcutStorage>,
        runtime: ShortcutRuntime,
        platform: ShortcutPlatform,
        reread_before_write: bool,
        publish: impl Fn(ShortcutConfigSnapshot) + Send + Sync + 'static,
    ) -> Self {
        Self {
            storage,
            runtime,
            platform,
            reread_before_write,
            publish: Arc::new(publish),
            state: Mutex::new(PersistenceState {
                snapshot: initial_shortcut_config(),
                raw: None,
                definitions: None,
                active: true,
            }),
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Install or revoke a product catalog and invalidate drafts from its previous lifetime.
    pub fn set_definitions(&self, definitions: Option<Vec<ShortcutDefinition>>) {
        let snapshot = {
            let mut state = self.state.lock().expect("shortcut persistence poisoned");
            state.definitions = definitions;
            let snapshot = state.snapshot.clone();
            Self::accept_locked(&mut state, snapshot)
        };
        self.publish_if_active(snapshot);
    }

    /// Stop accepting edits or publishing late completions.
    pub fn dispose(&self) {
        self.state
            .lock()
            .expect("shortcut persistence poisoned")
            .active = false;
    }

    pub fn snapshot(&self) -> ShortcutConfigSnapshot {
        self.state
            .lock()
            .expect("shortcut persistence poisoned")
            .snapshot
            .clone()
    }

    /// Read the current file; failures retain the last accepted document and disable ordinary writes.
    pub async fn read_current(&self) -> ShortcutConfigSnapshot {
        let _serial = self.write_lock.lock().await;
        self.read().await
    }

    /// Compare the draft revision, validate the complete candidate, then persist before publishing.
    pub async fn edit(&self, edit: ShortcutEdit, revision: &str) -> ShortcutSaveResult {
        let _serial = self.write_lock.lock().await;
        if self.reread_before_write {
            self.read().await;
        }
        let (snapshot, definitions, active) = {
            let state = self.state.lock().expect("shortcut persistence poisoned");
            (
                state.snapshot.clone(),
                state.definitions.clone(),
                state.active,
            )
        };
        let result = |status| ShortcutSaveResult {
            status,
            snapshot: snapshot.clone(),
            issue: None,
            conflicts: Vec::new(),
        };
        if !active || definitions.is_none() || snapshot.status == ShortcutConfigStatus::Loading {
            return result(ShortcutSaveStatus::NotReady);
        }
        if revision != snapshot.revision {
            return result(ShortcutSaveStatus::Stale);
        }
        if snapshot.status == ShortcutConfigStatus::Unreadable {
            return result(ShortcutSaveStatus::Unreadable);
        }
        let definitions = definitions.expect("checked above");
        match &edit {
            ShortcutEdit::Set { id, .. } | ShortcutEdit::Reset { id }
                if !definitions
                    .iter()
                    .any(|row| row.id == *id && row.fixed.is_none()) =>
            {
                return result(ShortcutSaveStatus::NotReady);
            }
            _ => {}
        }
        let document =
            edit_shortcut_document(&snapshot.document, &edit, self.runtime, self.platform);
        let rows = effective_shortcuts(&definitions, &document, self.runtime, self.platform);
        let invalid = rows.iter().find(|row| {
            (matches!(edit, ShortcutEdit::ResetAll) || row.id == edit_id(&edit))
                && (row.issue.is_some() || !row.conflicts.is_empty())
        });
        let displaced = if let ShortcutEdit::Set { id, .. } = &edit {
            rows.iter()
                .find(|row| row.conflicts.iter().any(|conflict| conflict == id))
        } else {
            None
        };
        if invalid.is_some() || displaced.is_some() {
            let invalid = invalid.or(displaced);
            return ShortcutSaveResult {
                status: ShortcutSaveStatus::Conflict,
                snapshot,
                issue: invalid.and_then(|row| row.issue),
                conflicts: invalid.map_or_else(Vec::new, |row| {
                    if row.conflicts.is_empty() {
                        displaced.map_or_else(Vec::new, |row| vec![row.id.clone()])
                    } else {
                        row.conflicts.clone()
                    }
                }),
            };
        }
        let raw = match serde_json::to_string_pretty(&document) {
            Ok(raw) => format!("{raw}\n"),
            Err(_) => return result(ShortcutSaveStatus::WriteFailed),
        };
        if self.storage.write(&raw).await.is_err() {
            return result(ShortcutSaveStatus::WriteFailed);
        }
        let snapshot = {
            let mut state = self.state.lock().expect("shortcut persistence poisoned");
            state.raw = Some(Some(raw));
            let mut next = state.snapshot.clone();
            next.document = document;
            next.status = ShortcutConfigStatus::Ready;
            next.error = None;
            next.using_defaults = false;
            Self::accept_locked(&mut state, next)
        };
        self.publish_if_active(snapshot.clone());
        ShortcutSaveResult {
            status: ShortcutSaveStatus::Saved,
            snapshot,
            issue: None,
            conflicts: Vec::new(),
        }
    }

    async fn read(&self) -> ShortcutConfigSnapshot {
        let raw = self.storage.read().await;
        let mut publish = None;
        let snapshot = {
            let mut state = self.state.lock().expect("shortcut persistence poisoned");
            match raw {
                Err(_) => {
                    if state.snapshot.error != Some(ShortcutConfigError::Read) {
                        let mut next = state.snapshot.clone();
                        next.status = ShortcutConfigStatus::Unreadable;
                        next.error = Some(ShortcutConfigError::Read);
                        let accepted = Self::accept_locked(&mut state, next);
                        publish = Some(accepted.clone());
                        accepted
                    } else {
                        state.snapshot.clone()
                    }
                }
                Ok(raw) => {
                    if state.raw.as_ref() == Some(&raw)
                        && state.snapshot.error != Some(ShortcutConfigError::Read)
                    {
                        state.snapshot.clone()
                    } else {
                        state.raw = Some(raw.clone());
                        let parsed = parse_shortcut_document(raw.as_deref());
                        let mut next = state.snapshot.clone();
                        match parsed {
                            Ok(document) => {
                                next.document = document;
                                next.status = ShortcutConfigStatus::Ready;
                                next.error = None;
                                next.using_defaults = raw.is_none();
                            }
                            Err(DocumentReadError::Invalid) => {
                                next.status = ShortcutConfigStatus::Unreadable;
                                next.error = Some(ShortcutConfigError::Invalid);
                            }
                            Err(DocumentReadError::Future) => {
                                next.status = ShortcutConfigStatus::Unreadable;
                                next.error = Some(ShortcutConfigError::Future);
                            }
                        }
                        let accepted = Self::accept_locked(&mut state, next);
                        publish = Some(accepted.clone());
                        accepted
                    }
                }
            }
        };
        if let Some(snapshot) = publish {
            self.publish_if_active(snapshot);
        }
        snapshot
    }

    fn accept_locked(
        state: &mut PersistenceState,
        mut snapshot: ShortcutConfigSnapshot,
    ) -> ShortcutConfigSnapshot {
        snapshot.sequence = state.snapshot.sequence.saturating_add(1);
        snapshot.revision = uuid::Uuid::new_v4().to_string();
        state.snapshot = snapshot.clone();
        snapshot
    }

    fn publish_if_active(&self, snapshot: ShortcutConfigSnapshot) {
        let active = self
            .state
            .lock()
            .expect("shortcut persistence poisoned")
            .active;
        if active {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.publish)(snapshot)));
            if result.is_err() {
                dsh_ui_prelude::tracing::error!("Shortcut configuration subscriber failed");
            }
        }
    }
}

fn edit_id(edit: &ShortcutEdit) -> ShortcutCommandId {
    match edit {
        ShortcutEdit::Set { id, .. } | ShortcutEdit::Reset { id } => id.clone(),
        ShortcutEdit::ResetAll => ShortcutCommandId(String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u144a::binding::{ShortcutBinding, ShortcutModifier};
    use std::collections::BTreeMap;

    struct Memory(Option<String>);
    #[async_trait::async_trait]
    impl ShortcutStorage for Memory {
        async fn read(&self) -> Result<Option<String>, String> {
            Ok(self.0.clone())
        }
        async fn write(&self, _raw: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn document_classification() {
        assert!(matches!(
            parse_shortcut_document(Some("{\"schemaVersion\":3,\"profiles\":{}}")),
            Err(DocumentReadError::Future)
        ));
        assert!(parse_shortcut_document(None).unwrap().profiles.is_empty());
    }

    #[test]
    fn edit_document_is_profile_local() {
        let edit = ShortcutEdit::Set {
            id: "session.new".into(),
            binding: Some(ShortcutBinding {
                code: "KeyN".into(),
                second_code: None,
                modifiers: vec![ShortcutModifier::Primary],
            }),
        };
        let document = edit_shortcut_document(
            &ShortcutDocument::default(),
            &edit,
            ShortcutRuntime::Desktop,
            ShortcutPlatform::Macos,
        );
        assert_eq!(document.schema_version, 2);
        assert!(document.profiles["desktop:macos"].contains_key("session.new"));
        assert!(!document.profiles.contains_key("web:macos"));
        let _ = BTreeMap::<String, String>::new();
    }
}
