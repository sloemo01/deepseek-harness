//! Request metadata exposed to pi-ai transport-header contributors.

use serde::{Deserialize, Serialize};

/// Model-hidden routing metadata from the exact prepared adapter call.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiRequestHeaderContext {
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "sessionId")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// Resolved endpoint of the model selected for this call.
    #[serde(rename = "baseURL")]
    pub base_url: String,
}
