//! Programmatic Tool Calling (PTC) executor (`run_code` transport, SDK d.ts generation,
//! subcall id allocation, and `tool/ptc-dispatch` event records).
//!
//! Ported from `packages/core/tool-executor-ptc/src/{index,config,errors,ptc,ptc-calls,run-code,ts-types,program-images,types}.ts`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

pub mod program_images;
pub mod ts_types;

pub use program_images::{ImageAttachmentRef, substitute_program_images};
pub use ts_types::{PtcProgramFormat, ToolSdkSchema, json_schema_to_ts, render_tools_sdk};

/// Reserved model-facing PTC tool name.
pub const RUN_CODE_TOOL_NAME: &str = "run_code";

/// Error code returned when the model calls a native tool directly under PTC mode.
pub const UNKNOWN_TOOL_CODE: &str = "UNKNOWN_TOOL";

/// PTC executor configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PtcExecutorConfig {
    pub timeout_ms: u64,
    pub max_output_bytes: usize,
    pub max_subcalls: usize,
}

impl Default for PtcExecutorConfig {
    fn default() -> Self {
        Self {
            timeout_ms: 120_000,
            max_output_bytes: 256 * 1024,
            max_subcalls: 128,
        }
    }
}

/// Payload recorded when one nested PTC tool dispatch starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PtcDispatchStartEvent {
    pub root_call_id: String,
    pub parent_call_id: String,
    pub sub_call_id: String,
    pub name: String,
    pub arguments: Value,
}

/// Structured error identity carried outside model-facing content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PtcDispatchError {
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Durable `tool/ptc-dispatch` payload logged when each started PTC subcall settles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PtcDispatchEvent {
    pub root_call_id: String,
    pub parent_call_id: String,
    pub sub_call_id: String,
    pub name: String,
    pub arguments: Value,
    pub is_error: bool,
    pub content: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<PtcDispatchError>,
}

/// Minimal tool descriptor used to render the PTC TypeScript SDK declarations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PtcToolDescriptor {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// Allocate deterministic subcall ids `<parent>:ptc:<n>` starting at 1.
#[derive(Debug)]
pub struct PtcSubcallAllocator {
    parent_call_id: String,
    counter: AtomicU64,
    max_subcalls: usize,
}

impl PtcSubcallAllocator {
    pub fn new(parent_call_id: impl Into<String>, max_subcalls: usize) -> Self {
        Self {
            parent_call_id: parent_call_id.into(),
            counter: AtomicU64::new(0),
            max_subcalls,
        }
    }

    pub fn next_id(&self) -> Result<String, String> {
        let n = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        if (n as usize) > self.max_subcalls {
            return Err(format!(
                "PTC subcall limit ({}) exceeded for parent call {}",
                self.max_subcalls, self.parent_call_id
            ));
        }
        Ok(format!("{}:ptc:{n}", self.parent_call_id))
    }
}

/// Build the single reserved `run_code` model-facing schema.
pub fn run_code_tool_schema() -> Value {
    json!({
        "name": RUN_CODE_TOOL_NAME,
        "description": "Execute a TypeScript/JavaScript program with access to the declared tool SDK.",
        "parameters": {
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Program source to execute in the PTC runtime."
                },
                "description": {
                    "type": "string",
                    "description": "Clear, concise description of what this program does in active voice, 5-10 words (shown in the UI). Examples: \"Count TODO markers across packages\"; \"Read failing test and its fixture\"; \"Rename config key in every cordis.yml\"."
                }
            },
            "required": ["code", "description"],
            "additionalProperties": false
        }
    })
}

/// Generate a TypeScript `.d.ts` declaration block describing all visible tools for the PTC model prompt.
pub fn generate_tool_sdk_dts(tools: &[PtcToolDescriptor]) -> String {
    let mut out = String::from("declare namespace tools {\n");
    for tool in tools {
        let ident = sanitize_ts_identifier(&tool.name);
        out.push_str("  /** ");
        out.push_str(&tool.description.replace("*/", "*\\/"));
        out.push_str(" */\n");
        let params_ts = json_schema_to_ts_type(&tool.parameters);
        out.push_str(&format!(
            "  function {ident}(input: {params_ts}): Promise<unknown>;\n"
        ));
    }
    out.push_str("}\n");
    out
}

fn sanitize_ts_identifier(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn json_schema_to_ts_type(schema: &Value) -> String {
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => "string".into(),
        Some("number") | Some("integer") => "number".into(),
        Some("boolean") => "boolean".into(),
        Some("array") => {
            let item = schema
                .get("items")
                .map(json_schema_to_ts_type)
                .unwrap_or_else(|| "unknown".into());
            format!("Array<{item}>")
        }
        Some("object") => {
            let Some(props) = schema.get("properties").and_then(Value::as_object) else {
                return "Record<string, unknown>".into();
            };
            let required: std::collections::HashSet<&str> = schema
                .get("required")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut fields = Vec::new();
            for (k, v) in props {
                let opt = if required.contains(k.as_str()) {
                    ""
                } else {
                    "?"
                };
                fields.push(format!("{k}{opt}: {}", json_schema_to_ts_type(v)));
            }
            format!("{{ {} }}", fields.join("; "))
        }
        _ => "unknown".into(),
    }
}

/// Narrow cross-lane facade to the PTC guest runtime (`packages/ptc-runtime/*`).
#[async_trait]
pub trait PtcRuntimeFacade: Send + Sync {
    async fn run_program(
        &self,
        parent_call_id: &str,
        code: &str,
        timeout_ms: u64,
    ) -> Result<Value, String>;
}

/// PTC tool executor: exposes only `run_code` and rejects direct native tool calls with `UNKNOWN_TOOL`.
pub struct PtcToolExecutor {
    config: PtcExecutorConfig,
    runtime: Arc<dyn PtcRuntimeFacade>,
}

impl PtcToolExecutor {
    pub fn new(config: PtcExecutorConfig, runtime: Arc<dyn PtcRuntimeFacade>) -> Self {
        Self { config, runtime }
    }

    pub fn describe(&self, tools: &[PtcToolDescriptor]) -> (Value, String) {
        (run_code_tool_schema(), generate_tool_sdk_dts(tools))
    }

    pub async fn execute_call(
        &self,
        call_id: &str,
        tool_name: &str,
        args: &Value,
    ) -> Result<Value, (String, String)> {
        if tool_name != RUN_CODE_TOOL_NAME {
            return Err((
                UNKNOWN_TOOL_CODE.to_owned(),
                format!(
                    "Direct native tool call `{tool_name}` is not exposed in PTC mode; use `{RUN_CODE_TOOL_NAME}`"
                ),
            ));
        }
        let Some(code) = args.get("code").and_then(Value::as_str) else {
            return Err((
                "INVALID_ARGUMENTS".to_owned(),
                "run_code requires a string `code` field".to_owned(),
            ));
        };
        if args
            .get("description")
            .and_then(Value::as_str)
            .is_none_or(|description| description.trim().is_empty())
        {
            return Err((
                "INVALID_ARGUMENTS".to_owned(),
                "invalid description: expected a non-empty string".to_owned(),
            ));
        }
        self.runtime
            .run_program(call_id, code, self.config.timeout_ms)
            .await
            .map_err(|msg| ("TOOL_EXECUTION_FAILED".to_owned(), msg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubRuntime;

    #[async_trait]
    impl PtcRuntimeFacade for StubRuntime {
        async fn run_program(
            &self,
            _parent_call_id: &str,
            code: &str,
            _timeout_ms: u64,
        ) -> Result<Value, String> {
            Ok(json!({ "executed": code.len() }))
        }
    }

    #[test]
    fn subcall_ids_and_dts_generation() {
        let alloc = PtcSubcallAllocator::new("call_1", 2);
        assert_eq!(alloc.next_id().unwrap(), "call_1:ptc:1");
        assert_eq!(alloc.next_id().unwrap(), "call_1:ptc:2");
        assert!(alloc.next_id().is_err());

        let dts = generate_tool_sdk_dts(&[PtcToolDescriptor {
            name: "fs-read".into(),
            description: "Read a file".into(),
            parameters: json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }),
        }]);
        assert!(dts.contains("function fs_read(input: { path: string }): Promise<unknown>;"));
    }

    #[test]
    fn rejects_direct_native_tool_calls_with_unknown_tool() {
        let rt = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let exec = PtcToolExecutor::new(PtcExecutorConfig::default(), Arc::new(StubRuntime));
            let err = exec
                .execute_call("c1", "bash", &json!({}))
                .await
                .unwrap_err();
            assert_eq!(err.0, UNKNOWN_TOOL_CODE);

            let ok = exec
                .execute_call(
                    "c2",
                    RUN_CODE_TOOL_NAME,
                    &json!({ "code": "return 1", "description": "Return one" }),
                )
                .await
                .unwrap();
            assert_eq!(ok["executed"], 8);
        });
    }
}
