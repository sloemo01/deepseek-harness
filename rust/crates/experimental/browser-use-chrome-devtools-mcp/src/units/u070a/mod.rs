//! Chrome DevTools MCP process planning and validation.
//!
//! The composition layer mounts the returned session-scoped MCP specification;
//! argument construction is native Rust and mirrors the provider exactly.

use serde::{Deserialize, Serialize};

/// Fixed Chromium launch or existing-browser attachment settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum BrowserMcpConfig {
    Attach {
        endpoint: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        tool_call_timeout_ms: Option<u64>,
    },
    Launch {
        headless: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        executable_path: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tool_call_timeout_ms: Option<u64>,
    },
}

/// Session-scoped MCP server process specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMcpSpec {
    pub name: &'static str,
    pub exclusive: bool,
    pub command: String,
    pub args: Vec<String>,
    pub tool_call_timeout_ms: Option<u64>,
}

/// Validate settings and construct the exact CLI arguments.
pub fn chrome_devtools_mcp_spec(
    config: &BrowserMcpConfig,
    node_executable: impl Into<String>,
    chrome_devtools_cli: impl Into<String>,
) -> Result<SessionMcpSpec, String> {
    let mut args = vec![chrome_devtools_cli.into(), "--no-usage-statistics".into()];
    let (exclusive, timeout) = match config {
        BrowserMcpConfig::Attach {
            endpoint,
            tool_call_timeout_ms,
        } => {
            if endpoint.trim().is_empty() {
                return Err("browser attach endpoint must not be empty".into());
            }
            args.push(
                if endpoint.starts_with("ws:") || endpoint.starts_with("wss:") {
                    "--ws-endpoint"
                } else {
                    "--browser-url"
                }
                .into(),
            );
            args.push(endpoint.clone());
            (true, *tool_call_timeout_ms)
        }
        BrowserMcpConfig::Launch {
            headless,
            executable_path,
            tool_call_timeout_ms,
        } => {
            args.push("--isolated".into());
            args.push(format!("--headless={headless}"));
            if let Some(path) = executable_path {
                if path.trim().is_empty() {
                    return Err("browser executablePath must not be empty".into());
                }
                args.push("--executable-path".into());
                args.push(path.clone());
            }
            (false, *tool_call_timeout_ms)
        }
    };
    Ok(SessionMcpSpec {
        name: "chrome-devtools-mcp",
        exclusive,
        command: node_executable.into(),
        args,
        tool_call_timeout_ms: timeout,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attach_selects_websocket_flag() {
        let spec = chrome_devtools_mcp_spec(
            &BrowserMcpConfig::Attach {
                endpoint: "wss://x".into(),
                tool_call_timeout_ms: None,
            },
            "node",
            "cli.js",
        )
        .unwrap();
        assert!(
            spec.args
                .windows(2)
                .any(|pair| pair == ["--ws-endpoint", "wss://x"])
        );
    }
}
