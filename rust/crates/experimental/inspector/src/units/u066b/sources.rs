//! Operations and values exchanged with a Client realm's read-only source
//! catalog.
//!
//! Port of `shared/bridge/messages/sources/commands.ts`. The wire codec in
//! `codec.ts` validates exactly these shapes; serialization here uses the same
//! field names and discriminator values.

use serde::{Deserialize, Serialize};

use crate::units::u066b::cdp::RuntimeScript;

/// Script metadata that excludes the Worker-owned execution-context id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientScriptDescriptor {
    pub script_key: String,
    pub url: String,
    pub hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_map_url: Option<String>,
    pub start_line: f64,
    pub start_column: f64,
    pub end_line: f64,
    pub end_column: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_module: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
}

/// Strip the Worker-owned execution-context id from one catalog script.
impl From<&RuntimeScript> for ClientScriptDescriptor {
    fn from(script: &RuntimeScript) -> Self {
        Self {
            script_key: script.script_key.clone(),
            url: script.url.clone(),
            hash: script.hash.clone(),
            build_id: script.build_id.clone(),
            source_map_url: script.source_map_url.clone(),
            start_line: script.start_line,
            start_column: script.start_column,
            end_line: script.end_line,
            end_column: script.end_column,
            is_module: script.is_module,
            length: script.length,
        }
    }
}

/// Content stored for one Client script.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientSourceContentKind {
    #[serde(rename = "source")]
    Source,
    #[serde(rename = "source-map")]
    SourceMap,
}

/// Read-only operation accepted by the Client source catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ClientSourceCommand {
    #[serde(rename = "list-scripts")]
    ListScripts,
    #[serde(rename = "get-content-chunk")]
    GetContentChunk {
        #[serde(rename = "scriptKey")]
        script_key: String,
        content: ClientSourceContentKind,
        offset: f64,
        #[serde(rename = "maxBytes")]
        max_bytes: f64,
    },
}

/// Successful result of one Client source operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ClientSourceResult {
    #[serde(rename = "list-scripts")]
    ListScripts {
        scripts: Vec<ClientScriptDescriptor>,
    },
    #[serde(rename = "get-content-chunk")]
    GetContentChunk {
        #[serde(rename = "scriptKey")]
        script_key: String,
        content: ClientSourceContentKind,
        available: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<f64>,
        #[serde(
            rename = "nextOffset",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        next_offset: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        eof: Option<bool>,
    },
}

/// Deliberate failure returned by the Client source catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientSourceError {
    pub code: ClientSourceErrorCode,
    pub message: String,
}

/// Stable error codes returned by the Client source catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientSourceErrorCode {
    #[serde(rename = "invalid-request")]
    InvalidRequest,
    #[serde(rename = "script-not-found")]
    ScriptNotFound,
    #[serde(rename = "load-failed")]
    LoadFailed,
    #[serde(rename = "result-too-large")]
    ResultTooLarge,
    #[serde(rename = "internal-error")]
    InternalError,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn command_wire_format() {
        let command = ClientSourceCommand::GetContentChunk {
            script_key: "k".into(),
            content: ClientSourceContentKind::SourceMap,
            offset: 0.0,
            max_bytes: 1024.0,
        };
        assert_eq!(
            serde_json::to_value(&command).unwrap(),
            json!({
                "op": "get-content-chunk",
                "scriptKey": "k",
                "content": "source-map",
                "offset": 0,
                "maxBytes": 1024
            })
        );
    }

    #[test]
    fn unavailable_result_has_no_chunk_fields() {
        let result = ClientSourceResult::GetContentChunk {
            script_key: "k".into(),
            content: ClientSourceContentKind::Source,
            available: false,
            offset: None,
            next_offset: None,
            data: None,
            eof: None,
        };
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({
                "op": "get-content-chunk",
                "scriptKey": "k",
                "content": "source",
                "available": false
            })
        );
    }
}
