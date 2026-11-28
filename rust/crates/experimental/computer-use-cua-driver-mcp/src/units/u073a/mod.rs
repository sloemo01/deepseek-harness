//! Exclusive computer-use provider backed by an installed Cua Driver MCP child.
//!
//! This module owns configuration validation and process planning. The runtime
//! composition layer performs the exclusive reservation and MCP child lifecycle.

use serde::{Deserialize, Serialize};

/// Cordis plugin identity for the installed Cua Driver provider.
pub const PLUGIN_NAME: &str = "experimental-computer-use-cua-driver-mcp";

/// Reserved computer-use provider identity.
pub const PROVIDER_NAME: &str = "cua-driver-mcp";

/// Services the shared reservation and tool registry must provide before connection.
pub const INJECT: [&str; 2] = ["computerUse", "tools"];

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    pub transport: &'static str,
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
        transport: "stdio",
        command: config.command,
        args: config.args,
        tool_call_timeout_ms: config.tool_call_timeout_ms,
        reconnect: config.reconnect,
        fail_on_startup_error: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json;

    #[test]
    fn plugin_identity_matches_typescript_exports() {
        assert_eq!(PLUGIN_NAME, "experimental-computer-use-cua-driver-mcp");
        assert_eq!(INJECT, ["computerUse", "tools"]);
    }

    #[test]
    fn defaults_match_schema() {
        let config = CuaDriverConfig::default();
        assert_eq!(config.command, "cua-driver");
        assert_eq!(config.args, ["mcp"]);
        assert_eq!(config.tool_call_timeout_ms, None);
        assert_eq!(config.reconnect, None);
    }

    #[test]
    fn plan_uses_stdio_and_fails_on_startup_error() {
        let plan = plan_cua_driver_mcp(CuaDriverConfig::default()).unwrap();
        assert_eq!(plan.server_name, "cua-driver-mcp");
        assert_eq!(plan.provider_name, "cua-driver-mcp");
        assert_eq!(plan.transport, "stdio");
        assert!(plan.fail_on_startup_error);
    }

    #[test]
    fn whitespace_only_command_is_rejected() {
        let config = CuaDriverConfig {
            command: "  \t ".into(),
            ..Default::default()
        };
        assert!(plan_cua_driver_mcp(config).is_err());
    }

    #[test]
    fn zero_timeout_is_rejected() {
        let config = CuaDriverConfig {
            tool_call_timeout_ms: Some(0),
            ..Default::default()
        };
        assert!(plan_cua_driver_mcp(config).is_err());
    }

    #[test]
    fn zero_reconnect_values_are_rejected() {
        for reconnect in [
            ReconnectConfig {
                enabled: true,
                initial_delay_ms: 0,
                max_delay_ms: 1,
                max_attempts: 1,
            },
            ReconnectConfig {
                enabled: true,
                initial_delay_ms: 1,
                max_delay_ms: 0,
                max_attempts: 1,
            },
            ReconnectConfig {
                enabled: true,
                initial_delay_ms: 1,
                max_delay_ms: 1,
                max_attempts: 0,
            },
        ] {
            let config = CuaDriverConfig {
                reconnect: Some(reconnect),
                ..Default::default()
            };
            assert!(plan_cua_driver_mcp(config).is_err());
        }
    }

    #[test]
    fn valid_overrides_pass_through() {
        let config = CuaDriverConfig {
            command: "/opt/cua/driver".into(),
            args: vec!["mcp".into(), "--verbose".into()],
            tool_call_timeout_ms: Some(5000),
            reconnect: Some(ReconnectConfig {
                enabled: false,
                initial_delay_ms: 100,
                max_delay_ms: 2000,
                max_attempts: 3,
            }),
        };
        let plan = plan_cua_driver_mcp(config.clone()).unwrap();
        assert_eq!(plan.command, "/opt/cua/driver");
        assert_eq!(plan.args, ["mcp", "--verbose"]);
        assert_eq!(plan.tool_call_timeout_ms, Some(5000));
        assert_eq!(plan.reconnect, config.reconnect);
    }

    #[test]
    fn partial_json_deserializes_with_defaults() {
        let config: CuaDriverConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(config, CuaDriverConfig::default());
        let config: CuaDriverConfig =
            serde_json::from_str(r#"{"command":"x","toolCallTimeoutMs":7}"#).unwrap();
        assert_eq!(config.command, "x");
        assert_eq!(config.tool_call_timeout_ms, Some(7));
    }

    #[test]
    fn camel_case_keys_round_trip() {
        let config = CuaDriverConfig {
            tool_call_timeout_ms: Some(42),
            ..Default::default()
        };
        let json = serde_json::to_value(&config).unwrap();
        assert_eq!(json["toolCallTimeoutMs"], 42);
        assert!(json.get("tool_call_timeout_ms").is_none());
    }
}
