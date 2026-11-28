//! MCP server configuration shapes, defaults, and explicit resolution.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
pub const DEFAULT_TOOL_CALL_TIMEOUT_MS: u64 = 60_000;
pub const DEFAULT_CLOSE_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH: usize = 160;
pub const DEFAULT_MAX_INSTRUCTION_BYTES: usize = 32_768;
pub const DEFAULT_OAUTH_REQUEST_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_OAUTH_AUTHORIZATION_TIMEOUT_MS: u64 = 600_000;

/// Valid `serverName`, kept below the public tool-name budget:
/// `[A-Za-z0-9_-]{1,32}`.
pub fn valid_server_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Reconnect-policy section shared by both transports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconnectConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_delay_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u64>,
}

/// Fully resolved reconnect policy captured at plugin load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedReconnectPolicy {
    pub enabled: bool,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
    pub max_attempts: u64,
}

pub const RECONNECT_DEFAULTS: ResolvedReconnectPolicy = ResolvedReconnectPolicy {
    enabled: true,
    initial_delay_ms: 500,
    max_delay_ms: 30_000,
    max_attempts: 10,
};

/// The one explicit resolve step from raw reconnect config to the policy the
/// supervisor runs. Every default and bound is re-judged here so programmatic
/// construction cannot bypass schema normalization.
pub fn resolve_reconnect_policy(
    config: Option<&ReconnectConfig>,
    path: &str,
) -> Result<ResolvedReconnectPolicy, String> {
    let enabled = config.and_then(|config| config.enabled).unwrap_or(RECONNECT_DEFAULTS.enabled);
    let initial_delay_ms = config
        .and_then(|config| config.initial_delay_ms)
        .unwrap_or(RECONNECT_DEFAULTS.initial_delay_ms);
    let max_delay_ms = config
        .and_then(|config| config.max_delay_ms)
        .unwrap_or(RECONNECT_DEFAULTS.max_delay_ms);
    let max_attempts = config
        .and_then(|config| config.max_attempts)
        .unwrap_or(RECONNECT_DEFAULTS.max_attempts);
    if initial_delay_ms == 0 || initial_delay_ms > MAX_TIMER_DELAY_MS {
        return Err(format!(
            "{path}.initialDelayMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
        ));
    }
    if max_delay_ms == 0 || max_delay_ms > MAX_TIMER_DELAY_MS {
        return Err(format!(
            "{path}.maxDelayMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
        ));
    }
    if initial_delay_ms > max_delay_ms {
        return Err(format!(
            "{path}.initialDelayMs must be less than or equal to maxDelayMs"
        ));
    }
    if max_attempts == 0 {
        return Err(format!("{path}.maxAttempts must be a positive integer"));
    }
    Ok(ResolvedReconnectPolicy {
        enabled,
        initial_delay_ms,
        max_delay_ms,
        max_attempts,
    })
}

/// One server's OAuth credential identity and authorization budgets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthConfig {
    pub credential_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub request_timeout_ms: u64,
    pub authorization_timeout_ms: u64,
}

impl McpOAuthConfig {
    /// Resolve budgets and validate the credential key exactly as OAuthSchema does.
    pub fn resolve(
        credential_key: impl Into<String>,
        client_id: Option<String>,
        scope: Option<String>,
        request_timeout_ms: Option<u64>,
        authorization_timeout_ms: Option<u64>,
    ) -> Result<Self, String> {
        let credential_key = credential_key.into();
        if !credential_key.starts_with("mcp-client/") {
            return Err("oauth.credentialKey must match ^mcp-client/".into());
        }
        if client_id.as_deref().is_some_and(str::is_empty) {
            return Err("oauth.clientId must contain non-whitespace text".into());
        }
        let request_timeout_ms =
            request_timeout_ms.unwrap_or(DEFAULT_OAUTH_REQUEST_TIMEOUT_MS);
        let authorization_timeout_ms =
            authorization_timeout_ms.unwrap_or(DEFAULT_OAUTH_AUTHORIZATION_TIMEOUT_MS);
        if request_timeout_ms == 0 || request_timeout_ms > MAX_TIMER_DELAY_MS {
            return Err("oauth.requestTimeoutMs is outside the timer range".into());
        }
        if authorization_timeout_ms == 0 || authorization_timeout_ms > MAX_TIMER_DELAY_MS {
            return Err("oauth.authorizationTimeoutMs is outside the timer range".into());
        }
        Ok(Self {
            credential_key,
            client_id,
            scope,
            request_timeout_ms,
            authorization_timeout_ms,
        })
    }
}

/// Eager or agent-selected tool registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum McpToolLoading {
    Eager,
    OnDemand,
}

/// Config for connecting to an MCP server via a spawned child process over stdio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StdioConfig {
    pub server_name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default = "default_tool_call_timeout")]
    pub tool_call_timeout_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup_timeout_ms: Option<u64>,
    #[serde(default = "default_close_timeout")]
    pub close_timeout_ms: u64,
    #[serde(default)]
    pub expand_templates: bool,
    #[serde(default)]
    pub fail_on_startup_error: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_instruction_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect: Option<ReconnectConfig>,
    #[serde(default = "default_tool_loading")]
    pub tool_loading: McpToolLoading,
    #[serde(default = "default_catalog_description_max_length")]
    pub catalog_description_max_length: usize,
}

/// Config for connecting to an MCP server over Streamable HTTP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamableHttpConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuthConfig>,
    pub server_name: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_tool_call_timeout")]
    pub tool_call_timeout_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup_timeout_ms: Option<u64>,
    #[serde(default = "default_close_timeout")]
    pub close_timeout_ms: u64,
    #[serde(default)]
    pub expand_templates: bool,
    #[serde(default)]
    pub fail_on_startup_error: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_instruction_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconnect: Option<ReconnectConfig>,
    #[serde(default = "default_tool_loading")]
    pub tool_loading: McpToolLoading,
    #[serde(default = "default_catalog_description_max_length")]
    pub catalog_description_max_length: usize,
}

const fn default_tool_call_timeout() -> u64 {
    DEFAULT_TOOL_CALL_TIMEOUT_MS
}
const fn default_close_timeout() -> u64 {
    DEFAULT_CLOSE_TIMEOUT_MS
}
const fn default_tool_loading() -> McpToolLoading {
    McpToolLoading::Eager
}
const fn default_catalog_description_max_length() -> usize {
    DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH
}

/// One server's resolved configuration discriminated on `transport`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "kebab-case")]
pub enum Config {
    Stdio(StdioConfig),
    StreamableHttp(StreamableHttpConfig),
}

impl Config {
    pub fn server_name(&self) -> &str {
        match self {
            Self::Stdio(config) => &config.server_name,
            Self::StreamableHttp(config) => &config.server_name,
        }
    }

    /// Validate fields whose failure must name the offending configuration row.
    pub fn validate(&self) -> Result<(), String> {
        if !valid_server_name(self.server_name()) {
            return Err("serverName must match [A-Za-z0-9_-]{1,32}".into());
        }
        let (tool_timeout, startup, close, reconnect, catalog) = match self {
            Self::Stdio(config) => (
                config.tool_call_timeout_ms,
                config.startup_timeout_ms,
                config.close_timeout_ms,
                config.reconnect.as_ref(),
                config.catalog_description_max_length,
            ),
            Self::StreamableHttp(config) => (
                config.tool_call_timeout_ms,
                config.startup_timeout_ms,
                config.close_timeout_ms,
                config.reconnect.as_ref(),
                config.catalog_description_max_length,
            ),
        };
        if tool_timeout == 0 || tool_timeout > MAX_TIMER_DELAY_MS {
            return Err("toolCallTimeoutMs is outside the timer range".into());
        }
        if startup.is_some_and(|value| value == 0 || value > MAX_TIMER_DELAY_MS) {
            return Err("startupTimeoutMs is outside the timer range".into());
        }
        if close == 0 || close > MAX_TIMER_DELAY_MS {
            return Err("closeTimeoutMs is outside the timer range".into());
        }
        if catalog < 4 {
            return Err("catalogDescriptionMaxLength must be at least 4".into());
        }
        resolve_reconnect_policy(reconnect, "reconnect")?;
        if has_oauth_with_authorization_header(self) {
            return Err("oauth cannot be combined with an Authorization header".into());
        }
        Ok(())
    }
}

/// Whether a server configures OAuth beside its own Authorization header,
/// which an instance refuses. Header names are ASCII case-insensitive.
pub fn has_oauth_with_authorization_header(config: &Config) -> bool {
    match config {
        Config::StreamableHttp(config) => {
            config.oauth.is_some()
                && config
                    .headers
                    .keys()
                    .any(|name| name.eq_ignore_ascii_case("authorization"))
        }
        Config::Stdio(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_defaults_and_bounds_are_rejudged() {
        assert_eq!(
            resolve_reconnect_policy(None, "reconnect").unwrap(),
            RECONNECT_DEFAULTS
        );
        let bad = ReconnectConfig {
            enabled: None,
            initial_delay_ms: Some(10),
            max_delay_ms: Some(1),
            max_attempts: None,
        };
        assert!(resolve_reconnect_policy(Some(&bad), "reconnect").is_err());
    }

    #[test]
    fn authorization_header_detection_is_case_insensitive() {
        let mut headers = BTreeMap::new();
        headers.insert("AuThOrIzAtIoN".to_owned(), "x".to_owned());
        let config = Config::StreamableHttp(StreamableHttpConfig {
            oauth: Some(
                McpOAuthConfig::resolve("mcp-client/a", None, None, None, None).unwrap(),
            ),
            server_name: "a".into(),
            url: "https://example.test/mcp".into(),
            headers,
            tool_call_timeout_ms: DEFAULT_TOOL_CALL_TIMEOUT_MS,
            startup_timeout_ms: None,
            close_timeout_ms: DEFAULT_CLOSE_TIMEOUT_MS,
            expand_templates: false,
            fail_on_startup_error: false,
            max_instruction_bytes: None,
            reconnect: None,
            tool_loading: McpToolLoading::Eager,
            catalog_description_max_length: DEFAULT_CATALOG_DESCRIPTION_MAX_LENGTH,
        });
        assert!(has_oauth_with_authorization_header(&config));
    }
}
