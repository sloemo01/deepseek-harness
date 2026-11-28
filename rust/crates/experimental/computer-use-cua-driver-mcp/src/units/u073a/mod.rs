//! Exclusive computer-use provider backed by an installed Cua Driver MCP child.
//!
//! This module owns configuration validation and process planning. The runtime
//! composition layer performs the exclusive reservation and MCP child lifecycle.

use serde::{Deserialize, Serialize};

/// Reserved computer-use provider identity.
pub const PROVIDER_NAME: &str = "cua-driver-mcp";

/// MCP reconnection policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconnectConfig {
    pub enabled: bool,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
    pub max_attempts: u64,
}

/// Installed executable and MCP connection overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CuaDriverConfig {
    #[serde(default = "default_command")]
    pub command: String,
    #[serde(default = "default_args")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_timeout_ms: Option<u64>,
    pub reconnect: Option<ReconnectConfig>,
}

fn default_command() -> String {
    "cua-driver".into()
}
fn default_args() -> Vec<String> {
    vec!["mcp".into()]
}

impl Default for CuaDriverConfig {
    fn default() -> Self {
        Self {
            command: default_command(),
            args: default_args(),
            tool_call_timeout_ms: None,
            reconnect: None,
        }
    }
}

/// Validated stdio MCP process plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuaDriverMcpPlan {
    pub server_name: &'static str,
    pub provider_name: &'static str,
    pub command: String,
    pub args: Vec<String>,
    pub tool_call_timeout_ms: Option<u64>,
    pub reconnect: Option<ReconnectConfig>,
    pub fail_on_startup_error: bool,
}

/// Validate executable and reconnect settings before activation.
pub fn plan_cua_driver_mcp(config: CuaDriverConfig) -> Result<CuaDriverMcpPlan, String> {
    if config.command.trim().is_empty() {
        return Err("cua-driver command must contain non-whitespace text".into());
    }
    if config.tool_call_timeout_ms == Some(0) {
        return Err("toolCallTimeoutMs must be at least 1".into());
    }
    if let Some(reconnect) = &config.reconnect {
        if reconnect.initial_delay_ms == 0
            || reconnect.max_delay_ms == 0
            || reconnect.max_attempts == 0
        {
            return Err("reconnect delays and attempts must be at least 1".into());
        }
    }
    Ok(CuaDriverMcpPlan {
        server_name: PROVIDER_NAME,
        provider_name: PROVIDER_NAME,
        command: config.command,
        args: config.args,
        tool_call_timeout_ms: config.tool_call_timeout_ms,
        reconnect: config.reconnect,
        fail_on_startup_error: true,
    })
}
