//! Client-safe MCP connection status, probe outcomes, and OAuth attempt views.
//!
//! Serde representations intentionally match `packages/mcp/mcp-client/src/types.ts`;
//! these types cross UI, wire, and durable boundaries and are not implementation
//! details.

use serde::{Deserialize, Serialize};

/// Actionable reasons a passive OAuth connection must await explicit authorization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpAuthorizationReason {
    /// No grant is saved at the credential key.
    Missing,
    /// The access token expired and the grant has no refresh token.
    Expired,
    /// The saved grant or registration no longer matches the endpoint/options.
    Binding,
    /// The server or authorization server rejected the token or refresh.
    Rejected,
    /// The server requires a scope the grant lacks.
    Scope,
}

/// Transport closure and local cleanup are reported independently.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCloseResult {
    /// Transport closure is confirmed, or no transport was created.
    pub close_confirmed: bool,
    /// Cleanup failed or exceeded its budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

impl McpCloseResult {
    pub const fn confirmed() -> Self {
        Self {
            close_confirmed: true,
            cleanup_error: None,
        }
    }

    pub const fn unconfirmed() -> Self {
        Self {
            close_confirmed: false,
            cleanup_error: None,
        }
    }
}

/// Which supervisor stop produced a terminal failed state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McpFailureReason {
    GaveUp,
    ReconnectDisabled,
    UnclosedGeneration,
}

/// Runtime state of one MCP instance and its current connection generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum McpConnectionStatus {
    Closed {
        result: McpCloseResult,
    },
    /// A credential template names a missing value; the connection retries when
    /// a credential record changes.
    WaitingCredentials {
        /// The resolution failure, as diagnostic text.
        last_error: String,
    },
    /// An OAuth connection has no usable grant and waits for explicit authorization.
    WaitingAuthorization {
        reason: McpAuthorizationReason,
        last_error: String,
    },
    /// A connection attempt is in flight. `attempt` counts consecutive failed
    /// attempts in the current outage before this one.
    Connecting {
        attempt: u32,
    },
    /// Connected with the current tool generation registered.
    Connected {
        tool_count: usize,
        connected_at: u64,
    },
    /// Waiting out the backoff delay before the next reconnect attempt.
    Reconnecting {
        attempt: u32,
        max_attempts: u32,
        next_retry_at_ms: u64,
        last_error: String,
    },
    /// The supervisor stopped automatic attempts.
    Failed {
        reason: McpFailureReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_error: Option<String>,
    },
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
///
/// The TypeScript oracle types this as a union intersected with
/// [`McpCloseResult`]. Rust keeps one struct with optional union arms so the
/// serialized wire shape remains exactly the union shape: successful results
/// carry `serverInfo`/`toolNames`/`truncated`; failures carry `stage`/`message`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpProbeResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<McpProbeStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_info: Option<McpServerInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_names: Vec<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub duration_ms: u64,
    pub close_confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

impl McpProbeResult {
    pub fn success(
        server_info: Option<McpServerInfo>,
        tool_names: Vec<String>,
        truncated: bool,
        duration_ms: u64,
        close: McpCloseResult,
    ) -> Self {
        Self {
            ok: true,
            stage: None,
            server_info,
            tool_names,
            truncated,
            message: None,
            duration_ms,
            close_confirmed: close.close_confirmed,
            cleanup_error: close.cleanup_error,
        }
    }

    pub fn failure(
        stage: McpProbeStage,
        message: String,
        duration_ms: u64,
        close: McpCloseResult,
    ) -> Self {
        Self {
            ok: false,
            stage: Some(stage),
            server_info: None,
            tool_names: Vec::new(),
            truncated: false,
            message: Some(message),
            duration_ms,
            close_confirmed: close.close_confirmed,
            cleanup_error: close.cleanup_error,
        }
    }
}

/// Identity used to cancel only the selected authorization attempt.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct McpOAuthAttemptId(String);

impl McpOAuthAttemptId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for McpOAuthAttemptId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Explicit authorization phases. `authorized`, `cancelled`, and `failed` are final.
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

impl McpOAuthAttemptPhase {
    pub const fn active(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::WaitingBrowser | Self::Exchanging | Self::Committing
        )
    }
}

/// Observable authorization state without tokens, client secrets, or the PKCE verifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthAttemptView {
    pub id: McpOAuthAttemptId,
    pub phase: McpOAuthAttemptPhase,
    /// Authorization page to open in a browser; present only while waiting for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    /// Redacted failure description; present only when failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_wire_shape_is_the_typescript_union_shape() {
        let value = serde_json::to_value(McpConnectionStatus::Reconnecting {
            attempt: 2,
            max_attempts: 10,
            next_retry_at_ms: 44,
            last_error: "down".into(),
        })
        .unwrap();
        assert_eq!(
            value,
            json!({"state":"reconnecting","attempt":2,"maxAttempts":10,"nextRetryAtMs":44,"lastError":"down"})
        );
    }

    #[test]
    fn probe_success_omits_failure_only_fields() {
        let value = serde_json::to_value(McpProbeResult::success(
            None,
            vec!["a".into()],
            false,
            3,
            McpCloseResult::confirmed(),
        ))
        .unwrap();
        assert_eq!(
            value,
            json!({"ok":true,"toolNames":["a"],"truncated":false,"durationMs":3,"closeConfirmed":true})
        );
    }
}
