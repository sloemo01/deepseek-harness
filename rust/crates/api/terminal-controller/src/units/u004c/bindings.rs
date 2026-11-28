//! Independent content-to-terminal records keep concurrent browser writes disjoint.

use super::storage::KeyValueStorage;
use crate::units::u004b::types::{SessionId, WebTerminalId, valid_terminal_identity};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const TERMINAL_BINDING_PREFIX: &str = "dsh.terminal.binding.v1.";

/// Saved recovery targets keyed by Session and globally unique terminal content identity.
pub struct TerminalBindings {
    memory: Mutex<HashMap<String, WebTerminalId>>,
    storage: Arc<dyn KeyValueStorage>,
}

impl TerminalBindings {
    pub fn new(storage: Arc<dyn KeyValueStorage>) -> Self {
        Self {
            memory: Mutex::new(HashMap::new()),
            storage,
        }
    }

    /// Read a saved target, retaining this window's value when storage is unavailable.
    pub fn get(&self, session: &SessionId, content_id: &str) -> Option<WebTerminalId> {
        let key = binding_key(session, content_id);
        if let Some(known) = self
            .memory
            .lock()
            .expect("terminal bindings poisoned")
            .get(&key)
        {
            return Some(known.clone());
        }
        let raw = self.storage.get(&key)?;
        let value: dsh_prelude::serde_json::Value = dsh_prelude::serde_json::from_str(&raw).ok()?;
        let id = value.as_str()?.to_owned();
        if !valid_terminal_identity(&id) {
            return None;
        }
        self.memory
            .lock()
            .expect("terminal bindings poisoned")
            .insert(key, id.clone());
        Some(id)
    }

    /// Save an identity before its Host allocation begins.
    pub fn set(&self, session: &SessionId, content_id: &str, id: &WebTerminalId) {
        let key = binding_key(session, content_id);
        self.memory
            .lock()
            .expect("terminal bindings poisoned")
            .insert(key.clone(), id.clone());
        if let Err(error) = self.storage.set(
            &key,
            &dsh_prelude::serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into()),
        ) {
            dsh_prelude::tracing::error!(error = %error, "Terminal binding persistence failed");
        }
    }

    /// Remove this content's target after its close intent has been saved.
    pub fn delete(&self, session: &SessionId, content_id: &str) {
        let key = binding_key(session, content_id);
        self.memory
            .lock()
            .expect("terminal bindings poisoned")
            .remove(&key);
        if let Err(error) = self.storage.remove(&key) {
            dsh_prelude::tracing::error!(error = %error, "Terminal binding cleanup failed");
        }
    }

    /// Release cached values when the Client service is disposed.
    pub fn clear(&self) {
        self.memory
            .lock()
            .expect("terminal bindings poisoned")
            .clear();
    }
}

/// Exact browser key shape: prefix plus compact JSON `[sessionId, contentId]`.
pub fn binding_key(session: &SessionId, content_id: &str) -> String {
    format!(
        "{TERMINAL_BINDING_PREFIX}{}",
        dsh_prelude::serde_json::to_string(&dsh_prelude::serde_json::json!([session, content_id]))
            .unwrap_or_else(|_| "[]".into())
    )
}
