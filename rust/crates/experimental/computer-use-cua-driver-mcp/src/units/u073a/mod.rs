//! Exclusive computer use through an installed Cua Driver MCP executable.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const PLUGIN_NAME: &str = "experimental-computer-use-cua-driver-mcp";
pub const PROVIDER_NAME: &str = "cua-driver-mcp";
pub const SERVER_NAME: &str = "cua-driver-mcp";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReconnectConfig {
    pub enabled: bool,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
    pub max_attempts: u32,
}

/// Installed executable and MCP connection overrides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaDriverMcpConfig {
    pub command: String,
    pub args: Vec<String>,
    pub tool_call_timeout_ms: Option<u64>,
    pub reconnect: Option<ReconnectConfig>,
}

impl Default for CuaDriverMcpConfig {
    fn default() -> Self {
        Self {
            command: "cua-driver".into(),
            args: vec!["mcp".into()],
            tool_call_timeout_ms: None,
            reconnect: None,
        }
    }
}

impl CuaDriverMcpConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("command must contain non-whitespace".into());
        }
        if self.tool_call_timeout_ms.is_some_and(|value| value == 0) {
            return Err("toolCallTimeoutMs must be at least 1".into());
        }
        if let Some(reconnect) = &self.reconnect {
            if reconnect.initial_delay_ms == 0
                || reconnect.max_delay_ms == 0
                || reconnect.max_attempts == 0
            {
                return Err("reconnect delays and maxAttempts must be at least 1".into());
            }
        }
        Ok(())
    }
}

/// Exact stdio MCP connection request constructed by the plugin. The host MCP
/// integration executes it with `failOnStartupError: true`; disposal order is
/// child teardown before computer-use reservation release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuaDriverMcpConnection {
    pub transport: String,
    pub server_name: String,
    pub command: String,
    pub args: Vec<String>,
    pub tool_call_timeout_ms: Option<u64>,
    pub reconnect: Option<ReconnectConfig>,
    pub fail_on_startup_error: bool,
}

pub fn connection(config: &CuaDriverMcpConfig) -> Result<CuaDriverMcpConnection, String> {
    config.validate()?;
    Ok(CuaDriverMcpConnection {
        transport: "stdio".into(),
        server_name: SERVER_NAME.into(),
        command: config.command.clone(),
        args: config.args.clone(),
        tool_call_timeout_ms: config.tool_call_timeout_ms,
        reconnect: config.reconnect.clone(),
        fail_on_startup_error: true,
    })
}
