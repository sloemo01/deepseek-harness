//! Unfinished close requests survive reload independently of the removed sidebar tabs.

use super::storage::KeyValueStorage;
use crate::units::u004b::types::{SessionId, WebTerminalId, valid_terminal_identity};
use dsh_prelude::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// An explicit cleanup request; no process or open-tab metadata is mirrored here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalCloseRequest {
    pub session_id: SessionId,
    pub id: WebTerminalId,
    pub title: String,
}

pub const TERMINAL_CLOSE_PREFIX: &str = "dsh.terminal.close.v1.";

/// Each request has its own storage key, so other windows cannot overwrite its cleanup.
pub struct TerminalCloseRequests {
    requests: Mutex<BTreeMap<WebTerminalId, TerminalCloseRequest>>,
    storage: Arc<dyn KeyValueStorage>,
}

impl TerminalCloseRequests {
    pub fn new(storage: Arc<dyn KeyValueStorage>) -> Self {
        let requests = Self {
            requests: Mutex::new(BTreeMap::new()),
            storage,
        };
        requests.recover();
        requests
    }

    /// Read cleanup work still awaiting Host confirmation.
    pub fn pending(&self) -> Vec<TerminalCloseRequest> {
        self.requests
            .lock()
            .expect("terminal close requests poisoned")
            .values()
            .cloned()
            .collect()
    }

    /// Retain cleanup across reload before removing a tab.
    pub fn save(&self, request: TerminalCloseRequest) {
        self.requests
            .lock()
            .expect("terminal close requests poisoned")
            .insert(request.id.clone(), request.clone());
        let key = format!("{TERMINAL_CLOSE_PREFIX}{}", request.id);
        match dsh_prelude::serde_json::to_string(&request) {
            Ok(raw) => {
                if let Err(error) = self.storage.set(&key, &raw) {
                    dsh_prelude::tracing::error!(error = %error, "Terminal cleanup persistence failed");
                }
            }
            Err(error) => {
                dsh_prelude::tracing::error!(error = %error, "Terminal cleanup persistence failed")
            }
        }
    }

    /// Forget confirmed cleanup in memory and browser storage.
    pub fn remove(&self, id: &WebTerminalId) {
        self.requests
            .lock()
            .expect("terminal close requests poisoned")
            .remove(id);
        if let Err(error) = self.storage.remove(&format!("{TERMINAL_CLOSE_PREFIX}{id}")) {
            dsh_prelude::tracing::error!(error = %error, "Terminal cleanup persistence failed");
        }
    }

    fn recover(&self) {
        for key in self.storage.keys() {
            if !key.starts_with(TERMINAL_CLOSE_PREFIX) {
                continue;
            }
            let Some(raw) = self.storage.get(&key) else {
                continue;
            };
            match dsh_prelude::serde_json::from_str::<TerminalCloseRequest>(&raw) {
                Ok(parsed)
                    if is_valid_request(&parsed)
                        && key == format!("{TERMINAL_CLOSE_PREFIX}{}", parsed.id) =>
                {
                    self.requests
                        .lock()
                        .expect("terminal close requests poisoned")
                        .insert(parsed.id.clone(), parsed);
                }
                _ => {
                    dsh_prelude::tracing::error!(key = %key, "Terminal cleanup recovery failed: invalid request")
                }
            }
        }
    }
}

pub fn is_valid_request(request: &TerminalCloseRequest) -> bool {
    !request.session_id.is_empty() && valid_terminal_identity(&request.id)
}
