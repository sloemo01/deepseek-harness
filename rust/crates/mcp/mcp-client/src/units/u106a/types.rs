//! Client-safe MCP status, probe, and OAuth attempt vocabulary.

use serde::{Deserialize, Serialize};

/// Actionable reasons a passive OAuth connection must await explicit authorization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpAuthorizationReason {
    Missing,
    Expired,
    Binding,
    Rejected,
    Scope,
}

/// Transport closure and local cleanup are reported independently.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCloseResult {
    pub close_confirmed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

/// Runtime state of one MCP instance and its current connection generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum McpConnectionStatus {
    Closed {
        result: McpCloseResult,
    },
    WaitingCredentials {
        last_error: String,
    },
    WaitingAuthorization {
        reason: McpAuthorizationReason,
        last_error: String,
    },
    Connecting {
        attempt: u32,
    },
    Connected {
        tool_count: usize,
        connected_at: u64,
    },
    Reconnecting {
        attempt: u32,
        max_attempts: u32,
        next_retry_at_ms: u64,
        last_error: String,
    },
    Failed {
        reason: McpFailureReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        last_error: Option<String>,
    },
}

/// Supervisor stop reason for a terminal failed state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McpFailureReason {
    GaveUp,
    ReconnectDisabled,
    UnclosedGeneration,
}

/// Probe phase a failure is attributed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpProbeStage {
    Connect,
    List,
}

/// Server-reported identity captured by initialize.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerInfo {
    pub name: String,
    pub version: String,
}

/// Outcome of one MCP server probe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpProbeResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<McpProbeStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_info: Option<McpServerInfo>,
    #[serde(default)]
    pub tool_names: Vec<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub duration_ms: u64,
    pub close_confirmed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

/// Observable authorization state without tokens, client secrets, or the PKCE verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthAttemptView {
    pub id: String,
    pub phase: McpOAuthAttemptPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McpOAuthAttemptPhase {
    Starting,
    WaitingBrowser,
    Exchanging,
    Committing,
    Authorized,
    Cancelled,
    Failed,
}
