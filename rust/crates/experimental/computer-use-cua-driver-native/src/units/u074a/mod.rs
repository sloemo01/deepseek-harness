//! In-process Cua Driver native SDK catalog validation, tool adaptation and guidance.

use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json, thiserror,
};

pub const PLUGIN_NAME: &str = "experimental-computer-use-cua-driver-native";
pub const PROVIDER_NAME: &str = "cua-driver-native";
pub const SYSTEM_PROMPT_SECTION: &str = "computer-use:cua-driver-native";

/// Verbatim model-facing guidance published by the TypeScript plugin.
pub const GUIDANCE: &str = "Cua Driver native computer-use tools operate the host desktop. Discover the exact app and window, then get a fresh window snapshot before acting. Use element_token from that snapshot, or coordinates from its screenshot. A new snapshot of that window invalidates its earlier element tokens. Select either target or the legacy pid/window_id fields; do not combine them.\n\nPrefer background delivery. A refusal does not authorize a foreground retry. Verify the requested outcome from fresh state after an action; a delivered click alone does not prove the outcome. After cancellation, inspect current state before retrying because completed input is not rolled back. Other sessions and applications may change the same desktop.\n\nOn macOS, cursor-overlay operations may return facility_unavailable even when screenshots and input work.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CuaDriverErrorCode {
    CuaDriverFailed,
    CuaDriverInvalidResult,
}
impl CuaDriverErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CuaDriverFailed => "CUA_DRIVER_FAILED",
            Self::CuaDriverInvalidResult => "CUA_DRIVER_INVALID_RESULT",
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct CuaDriverError {
    pub message: String,
    pub code: CuaDriverErrorCode,
}
impl CuaDriverError {
    pub fn new(message: impl Into<String>, code: CuaDriverErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeToolDescription {
    pub name: String,
    pub description: Option<String>,
    pub input_schema: serde_json::Map<String, serde_json::Value>,
    pub output_schema: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NativeToolCatalog {
    pub tools: Vec<NativeToolDescription>,
}

/// Narrow native SDK facade. The concrete UniFFI binding is supplied by host integration.
#[async_trait]
pub trait NativeCuaDriver: Send + Sync {
    async fn list_tools_json(&self) -> Result<String, String>;
    async fn call_tool(&self, raw_name: &str, arguments_json: String) -> Result<String, String>;
    async fn shutdown(&self) -> Result<(), String>;
}

/// Public adapted tool metadata. `public_name` is the model-visible function name;
/// `raw_name` is sent back to the SDK unchanged.
#[derive(Clone, Debug, PartialEq)]
pub struct AdaptedCuaTool {
    pub public_name: String,
    pub raw_name: String,
    pub description: String,
    pub input_schema: serde_json::Map<String, serde_json::Value>,
    pub output_schema: Option<serde_json::Value>,
}

/// DeepSeek's function-name alphabet and maximum length are protocol constants.
pub fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn parse_catalog(json: &str) -> Result<NativeToolCatalog, CuaDriverError> {
    serde_json::from_str(json).map_err(|_error| {
        CuaDriverError::new(
            format!("Cua Driver tool catalog is not valid JSON: {error}"),
            CuaDriverErrorCode::CuaDriverInvalidResult,
        )
    })
}

pub fn adapt_catalog(catalog: &NativeToolCatalog) -> Result<Vec<AdaptedCuaTool>, String> {
    let mut out = Vec::new();
    for tool in &catalog.tools {
        if tool.name.is_empty() {
            return Err("Cua Driver listed a tool with an empty name".into());
        }
        let public_name = format!("cua_driver_native__{}", tool.name);
        if !valid_tool_name(&public_name) {
            return Err(format!(
                "Cua Driver tool \"{}\" exceeds the supported function-name format",
                tool.name
            ));
        }
        if out
            .iter()
            .any(|existing: &AdaptedCuaTool| existing.public_name == public_name)
        {
            return Err(format!(
                "Cua Driver listed tool \"{}\" more than once",
                tool.name
            ));
        }
        out.push(AdaptedCuaTool {
            public_name,
            raw_name: tool.name.clone(),
            description: tool.description.clone().unwrap_or_default(),
            input_schema: tool.input_schema.clone(),
            output_schema: tool.output_schema.clone(),
        });
    }
    Ok(out)
}

/// Call one adapted tool and enforce the MCP adapter contract: SDK output must itself be JSON.
pub async fn call_adapted_tool(
    driver: &dyn NativeCuaDriver,
    tool: &AdaptedCuaTool,
    arguments: &serde_json::Value,
) -> Result<serde_json::Value, CuaDriverError> {
    let arguments_json = serde_json::to_string(arguments).expect("JSON value serializes");
    let raw = driver
        .call_tool(&tool.raw_name, arguments_json)
        .await
        .map_err(|message| CuaDriverError::new(message, CuaDriverErrorCode::CuaDriverFailed))?;
    serde_json::from_str(&raw).map_err(|_error| {
        CuaDriverError::new(
            format!(
                "Cua Driver tool \"{}\" returned a result that is not JSON",
                tool.raw_name
            ),
            CuaDriverErrorCode::CuaDriverInvalidResult,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapted_names_are_unique_and_protocol_safe() {
        let catalog = NativeToolCatalog {
            tools: vec![NativeToolDescription {
                name: "click".into(),
                description: None,
                input_schema: Default::default(),
                output_schema: None,
            }],
        };
        let tools = adapt_catalog(&catalog).unwrap();
        assert_eq!(tools[0].public_name, "cua_driver_native__click");
        assert!(valid_tool_name(&tools[0].public_name));
    }
}
