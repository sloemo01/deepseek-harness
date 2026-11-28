use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use std::collections::BTreeMap;

/** Maximum positive timeout accepted by the harness timer substrate. */
pub const MAX_TIMER_DELAY_MS: f64 = 2_147_483_647.0;

/// Automatic reconnect policy for one MCP server connection.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ReconnectConfig {
    pub enabled: Option<bool>,
    pub initial_delay_ms: Option<f64>,
    pub max_delay_ms: Option<f64>,
    pub max_attempts: Option<f64>,
}

/// Configuration for explicit MCP OAuth authorization.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpOAuthConfigInput {
    pub credential_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_timeout_ms: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Transport selected by one managed server entry.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum McpTransport {
    #[serde(rename = "stdio")]
    Stdio,
    #[serde(rename = "streamable-http")]
    StreamableHttp,
}

/// Whether tools are registered eagerly or held behind the server's loader.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum EntryToolLoading {
    #[serde(rename = "eager")]
    Eager,
    #[serde(rename = "on-demand")]
    OnDemand,
}

/// One managed server entry after manager-schema defaults are applied.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpManagedServerEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuthConfigInput>,
    pub transport: McpTransport,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_timeout_ms: Option<f64>,
    #[serde(default = "default_startup_timeout_ms")]
    pub startup_timeout_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconnect: Option<ReconnectConfig>,
    #[serde(default)]
    pub tool_loading: EntryToolLoading,
}

fn default_enabled() -> bool {
    true
}

fn default_startup_timeout_ms() -> f64 {
    30_000.0
}

impl Default for EntryToolLoading {
    fn default() -> Self {
        Self::Eager
    }
}

/// Registration input supplied by a plugin. Registered entries are enabled
/// while registered; all omitted fields receive the configured-entry defaults.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpServerRegistration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuthConfigInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<McpTransport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconnect: Option<ReconnectConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_loading: Option<EntryToolLoading>,
}

impl McpServerRegistration {
    /// Resolve manager-schema defaults. Registration has no enabled input:
    /// a contributed server is enabled for exactly its registration lifetime.
    pub fn resolve(self) -> Result<McpManagedServerEntry, String> {
        let Some(transport) = self.transport else {
            return Err("transport is required".into());
        };
        Ok(McpManagedServerEntry {
            oauth: self.oauth,
            transport,
            command: self.command.unwrap_or_default(),
            args: self.args.unwrap_or_default(),
            env: self.env.unwrap_or_default(),
            cwd: self.cwd.unwrap_or_default(),
            url: self.url.unwrap_or_default(),
            headers: self.headers.unwrap_or_default(),
            enabled: true,
            tool_call_timeout_ms: self.tool_call_timeout_ms,
            startup_timeout_ms: self.startup_timeout_ms.unwrap_or(30_000.0),
            close_timeout_ms: self.close_timeout_ms,
            reconnect: self.reconnect,
            tool_loading: self.tool_loading.unwrap_or_default(),
        })
    }
}

/// Transport closure and local cleanup are reported independently.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpCloseResult {
    pub close_confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

/// Actionable reason a passive OAuth connection awaits explicit authorization.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum McpAuthorizationReason {
    #[serde(rename = "missing")]
    Missing,
    #[serde(rename = "expired")]
    Expired,
    #[serde(rename = "binding")]
    Binding,
    #[serde(rename = "rejected")]
    Rejected,
    #[serde(rename = "scope")]
    Scope,
}

/// Runtime state of one MCP instance and its current connection generation.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    crate = "dsh_prelude::serde",
    tag = "state",
    rename_all_fields = "camelCase"
)]
pub enum McpConnectionStatus {
    #[serde(rename = "closed")]
    Closed { result: McpCloseResult },
    #[serde(rename = "waiting-credentials")]
    WaitingCredentials { last_error: String },
    #[serde(rename = "waiting-authorization")]
    WaitingAuthorization {
        reason: McpAuthorizationReason,
        last_error: String,
    },
    #[serde(rename = "connecting")]
    Connecting { attempt: u64 },
    #[serde(rename = "connected")]
    Connected { tool_count: u64, connected_at: u64 },
    #[serde(rename = "reconnecting")]
    Reconnecting {
        attempt: u64,
        max_attempts: u64,
        next_retry_at_ms: u64,
        last_error: String,
    },
    #[serde(rename = "failed")]
    Failed {
        reason: McpConnectionFailureReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_error: Option<String>,
    },
}

/// Supervisor stop reason exposed by the MCP client.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum McpConnectionFailureReason {
    #[serde(rename = "gave-up")]
    GaveUp,
    #[serde(rename = "reconnect-disabled")]
    ReconnectDisabled,
    #[serde(rename = "unclosed-generation")]
    UnclosedGeneration,
}

/// Manager-owned terminal conditions that are not client connection states.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum McpManagedServerStatus {
    Connection(McpConnectionStatus),
    Disabled {
        state: DisabledState,
    },
    Load {
        state: FailedState,
        reason: LoadReason,
        #[serde(rename = "lastError")]
        last_error: String,
    },
    Cleanup {
        state: FailedState,
        reason: CleanupReason,
        result: McpCloseResult,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum DisabledState {
    #[serde(rename = "disabled")]
    Disabled,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum FailedState {
    #[serde(rename = "failed")]
    Failed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum LoadReason {
    #[serde(rename = "load")]
    Load,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum CleanupReason {
    #[serde(rename = "cleanup")]
    Cleanup,
}

impl McpManagedServerStatus {
    pub fn disabled() -> Self {
        Self::Disabled {
            state: DisabledState::Disabled,
        }
    }

    pub fn connecting() -> Self {
        Self::Connection(McpConnectionStatus::Connecting { attempt: 0 })
    }

    pub fn load(error: impl Into<String>) -> Self {
        Self::Load {
            state: FailedState::Failed,
            reason: LoadReason::Load,
            last_error: error.into(),
        }
    }

    pub fn cleanup(result: McpCloseResult) -> Self {
        Self::Cleanup {
            state: FailedState::Failed,
            reason: CleanupReason::Cleanup,
            result,
        }
    }
}

/// Server identity returned by successful initialization.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct McpServerInfo {
    pub name: String,
    pub version: String,
}

/// Probe phase a failure is attributed to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum McpProbeStage {
    #[serde(rename = "connect")]
    Connect,
    #[serde(rename = "list")]
    List,
}

/// Successful probe: negotiation and any advertised tool listing completed.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpProbeSuccess {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_info: Option<McpServerInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_names: Vec<String>,
    pub truncated: bool,
    pub duration_ms: f64,
    pub close_confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

/// Failed probe, attributed to the stage that raised it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpProbeFailure {
    pub ok: bool,
    pub stage: McpProbeStage,
    pub message: String,
    pub duration_ms: f64,
    pub close_confirmed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup_error: Option<String>,
}

/// Outcome of one MCP server probe. The untagged representation preserves the
/// source union exactly: failure results never gain success-only fields.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum McpProbeResult {
    Success(McpProbeSuccess),
    Failure(McpProbeFailure),
}

impl McpProbeResult {
    pub fn close_result(&self) -> McpCloseResult {
        let (close_confirmed, cleanup_error) = match self {
            Self::Success(result) => (result.close_confirmed, result.cleanup_error.clone()),
            Self::Failure(result) => (result.close_confirmed, result.cleanup_error.clone()),
        };
        McpCloseResult {
            close_confirmed,
            cleanup_error,
        }
    }

    pub fn close_confirmed(&self) -> bool {
        self.close_result().close_confirmed
    }

    pub fn cleanup_error(&self) -> Option<&str> {
        match self {
            Self::Success(result) => result.cleanup_error.as_deref(),
            Self::Failure(result) => result.cleanup_error.as_deref(),
        }
    }
}

/// Observable authorization state without tokens, secrets, or the PKCE verifier.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct McpOAuthAttemptView {
    pub id: String,
    pub phase: McpOAuthAttemptPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum McpOAuthAttemptPhase {
    #[serde(rename = "starting")]
    Starting,
    #[serde(rename = "waiting-browser")]
    WaitingBrowser,
    #[serde(rename = "exchanging")]
    Exchanging,
    #[serde(rename = "committing")]
    Committing,
    #[serde(rename = "authorized")]
    Authorized,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "failed")]
    Failed,
}

/// One managed server as a management surface lists it.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct McpManagedServerView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<McpOAuthAttemptView>,
    pub name: String,
    pub configured: bool,
    pub status: McpManagedServerStatus,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn statuses_keep_the_wire_field_names_and_discriminators() {
        assert_eq!(
            dsh_prelude::serde_json::to_value(McpConnectionStatus::Reconnecting {
                attempt: 2,
                max_attempts: 10,
                next_retry_at_ms: 123,
                last_error: "lost".into(),
            })
            .unwrap(),
            json!({"state":"reconnecting","attempt":2,"maxAttempts":10,"nextRetryAtMs":123,"lastError":"lost"})
        );
        assert_eq!(
            dsh_prelude::serde_json::to_value(McpManagedServerStatus::disabled()).unwrap(),
            json!({"state":"disabled"})
        );
        assert_eq!(
            dsh_prelude::serde_json::to_value(McpManagedServerStatus::cleanup(McpCloseResult {
                close_confirmed: false,
                cleanup_error: Some("close".into()),
            }))
            .unwrap(),
            json!({"state":"failed","reason":"cleanup","result":{"closeConfirmed":false,"cleanupError":"close"}})
        );
    }

    #[test]
    fn probe_failure_does_not_gain_success_only_fields() {
        assert_eq!(
            dsh_prelude::serde_json::to_value(McpProbeResult::Failure(McpProbeFailure {
                ok: false,
                stage: McpProbeStage::Connect,
                message: "connect failed".into(),
                duration_ms: 3.0,
                close_confirmed: true,
                cleanup_error: None,
            }))
            .unwrap(),
            json!({"ok":false,"stage":"connect","message":"connect failed","durationMs":3.0,"closeConfirmed":true})
        );
    }

    #[test]
    fn entries_keep_transport_and_timeout_wire_names() {
        let entry = McpManagedServerEntry {
            oauth: None,
            transport: McpTransport::StreamableHttp,
            command: String::new(),
            args: Vec::new(),
            env: Default::default(),
            cwd: String::new(),
            url: "https://example.invalid/mcp".into(),
            headers: Default::default(),
            enabled: false,
            tool_call_timeout_ms: Some(4.0),
            startup_timeout_ms: 30_000.0,
            close_timeout_ms: Some(5.0),
            reconnect: None,
            tool_loading: EntryToolLoading::OnDemand,
        };
        let value = dsh_prelude::serde_json::to_value(entry).unwrap();
        assert_eq!(value["transport"], "streamable-http");
        assert_eq!(value["toolLoading"], "on-demand");
        assert_eq!(value["toolCallTimeoutMs"], 4.0);
        assert_eq!(value["startupTimeoutMs"], 30_000.0);
        assert_eq!(value["closeTimeoutMs"], 5.0);
    }
}
