//! Playwright MCP process planning and validation.
//!
//! Environment scrubbing and argument construction mirror the TypeScript
//! provider; session-scoped mounting remains the narrow composition facade.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
    pub env: BTreeMap<String, String>,
    pub tool_call_timeout_ms: Option<u64>,
}

/// Validate settings and construct exact Playwright MCP arguments. Every
/// `PLAYWRIGHT_MCP_*` environment override is intentionally blanked.
pub fn playwright_mcp_spec(
    config: &BrowserMcpConfig,
    node_executable: impl Into<String>,
    playwright_cli: impl Into<String>,
    environment: impl IntoIterator<Item = (String, String)>,
) -> Result<SessionMcpSpec, String> {
    let env = environment
        .into_iter()
        .filter(|(key, _)| key.to_uppercase().starts_with("PLAYWRIGHT_MCP_"))
        .map(|(key, _)| (key, String::new()))
        .collect();
    let mut args = vec![playwright_cli.into(), "--browser".into(), "chromium".into()];
    let (exclusive, timeout) = match config {
        BrowserMcpConfig::Attach {
            endpoint,
            tool_call_timeout_ms,
        } => {
            if endpoint.trim().is_empty() {
                return Err("browser attach endpoint must not be empty".into());
            }
            args.push("--cdp-endpoint".into());
            args.push(endpoint.clone());
            (true, *tool_call_timeout_ms)
        }
        BrowserMcpConfig::Launch {
            headless,
            executable_path,
            tool_call_timeout_ms,
        } => {
            args.push("--isolated".into());
            if *headless {
                args.push("--headless".into());
            }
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
        name: "playwright-mcp",
        exclusive,
        command: node_executable.into(),
        args,
        env,
        tool_call_timeout_ms: timeout,
    })
}
