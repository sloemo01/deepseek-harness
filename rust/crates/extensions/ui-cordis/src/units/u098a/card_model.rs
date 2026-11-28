//! Replay-stable view models for Cordis lifecycle tool calls.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::events::{
    CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId, CordisDynamicRunMode,
};

/// Lifecycle of the tool call itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisToolState {
    Running,
    Ok,
    Error,
    Stopped,
}

/// Frozen `cordis_define` presentation data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisDefineCard {
    pub plugin_id: Option<CordisDynamicPluginId>,
    pub package_id: Option<CordisDynamicPackageId>,
    pub name: Option<String>,
    pub purpose: Option<String>,
    pub host_code: Option<String>,
    pub client_code: Option<String>,
    pub output: Option<String>,
    pub error_summary: Option<String>,
    pub state: CordisToolState,
}

/// Frozen `cordis_run` presentation data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRunCard {
    pub plugin_id: Option<CordisDynamicPluginId>,
    pub package_id: Option<CordisDynamicPackageId>,
    pub plugin_run_id: Option<CordisDynamicPluginRunId>,
    pub mode: Option<CordisDynamicRunMode>,
    pub seq: Option<u64>,
    pub output: Option<String>,
    pub error_summary: Option<String>,
    pub state: CordisToolState,
}

/// Frozen `cordis_stop` or `cordis_undefine` presentation data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisActionCard {
    pub plugin_id: Option<CordisDynamicPluginId>,
    pub output: Option<String>,
    pub error_summary: Option<String>,
    pub state: CordisToolState,
}

/// The start-phase tool call slice consumed before a result exists.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedToolCall {
    pub phase: String,
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub args_raw: String,
    #[serde(default)]
    pub turn: u64,
    #[serde(default)]
    pub step: u64,
    #[serde(default)]
    pub time: u64,
}

/// A tool call reference retained on a settled result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallReference {
    pub name: String,
    pub args_raw: String,
}

/// Transport error attached to a tool result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallError {
    pub name: String,
    pub code: String,
}

/// Settled tool-result slice. `content` intentionally remains JSON: non-text
/// parts are displayed through the same two-space JSON rendering as the Web UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultNode {
    pub kind: String,
    pub seq: u64,
    pub time: u64,
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub call: Option<ToolCallReference>,
    #[serde(default)]
    pub call_time: u64,
    #[serde(default)]
    pub content: Vec<Value>,
    #[serde(default)]
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolCallError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Active or settled tool-call block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolCallBlock {
    Result(ToolResultNode),
    Started(StartedToolCall),
}

impl ToolCallBlock {
    pub fn started(
        call_id: impl Into<String>,
        name: impl Into<String>,
        args_raw: impl Into<String>,
    ) -> Self {
        Self::Started(StartedToolCall {
            phase: "start".to_owned(),
            call_id: call_id.into(),
            name: name.into(),
            args_raw: args_raw.into(),
            turn: 1,
            step: 1,
            time: 1,
        })
    }

    pub fn result(
        call_id: impl Into<String>,
        name: impl Into<String>,
        args_raw: impl Into<String>,
        seq: u64,
    ) -> Self {
        let name = name.into();
        let args_raw = args_raw.into();
        Self::Result(ToolResultNode {
            kind: "tool-result".to_owned(),
            seq,
            time: 2,
            call_id: call_id.into(),
            name: name.clone(),
            call: Some(ToolCallReference { name, args_raw }),
            call_time: 1,
            content: Vec::new(),
            is_error: false,
            error: None,
            meta: None,
        })
    }

    fn is_settled(&self) -> bool {
        matches!(self, Self::Result(_))
    }

    fn settled_result(&self) -> Option<&ToolResultNode> {
        match self {
            Self::Result(result) => Some(result),
            Self::Started(_) => None,
        }
    }
}

fn first_line(text: &str) -> String {
    match text.find('\n') {
        Some(newline) => text[..newline].to_owned(),
        None => text.to_owned(),
    }
}

fn string_at(source: &Map<String, Value>, key: &str) -> Option<String> {
    match source.get(key) {
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        _ => None,
    }
}

fn object_at<'a>(source: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    source.get(key).and_then(Value::as_object)
}

fn parse_args(args_raw: &str) -> Option<Map<String, Value>> {
    serde_json::from_str::<Value>(args_raw)
        .ok()
        .and_then(|value| value.as_object().cloned())
}

fn result_text(block: &ToolResultNode) -> Option<String> {
    let text = block
        .content
        .iter()
        .map(|item| {
            if item.get("type").and_then(Value::as_str) == Some("text") {
                item.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            } else {
                serde_json::to_string_pretty(item).unwrap_or_else(|_| "null".to_owned())
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !text.is_empty() {
        return Some(text);
    }
    block
        .error
        .as_ref()
        .map(|error| format!("{}: {}", error.name, error.code))
}

fn state_of(block: &ToolCallBlock) -> CordisToolState {
    let Some(result) = block.settled_result() else {
        return CordisToolState::Running;
    };
    if result
        .error
        .as_ref()
        .is_some_and(|error| error.code == "interrupted")
    {
        return CordisToolState::Stopped;
    }
    if result.is_error {
        CordisToolState::Error
    } else {
        CordisToolState::Ok
    }
}

fn meta_object(block: &ToolCallBlock) -> Option<Map<String, Value>> {
    let result = block.settled_result()?;
    if result.is_error {
        return None;
    }
    result.meta.as_ref()?.as_object().cloned()
}

fn args_raw(block: &ToolCallBlock) -> String {
    match block {
        ToolCallBlock::Started(started) => started.args_raw.clone(),
        ToolCallBlock::Result(result) => result
            .call
            .as_ref()
            .map(|call| call.args_raw.clone())
            .unwrap_or_default(),
    }
}

fn output_of(block: &ToolCallBlock) -> Option<String> {
    block.settled_result().and_then(result_text)
}

/// Derive one Define card from its frozen call/result slice.
pub fn cordis_define_card(block: &ToolCallBlock) -> CordisDefineCard {
    let settled = block.is_settled();
    let raw = args_raw(block);
    let args = parse_args(&raw);
    let code = args.as_ref().and_then(|args| object_at(args, "code"));
    let state = state_of(block);
    let output = settled.then(|| output_of(block)).flatten();
    let meta = meta_object(block);
    let raw_name = if raw.is_empty() {
        None
    } else {
        Some(first_line(&raw))
    };
    CordisDefineCard {
        plugin_id: meta
            .as_ref()
            .and_then(|meta| string_at(meta, "pluginId"))
            .map(CordisDynamicPluginId),
        package_id: meta
            .as_ref()
            .and_then(|meta| string_at(meta, "packageId"))
            .map(CordisDynamicPackageId),
        name: args
            .as_ref()
            .and_then(|args| string_at(args, "name"))
            .or(raw_name),
        purpose: args.as_ref().and_then(|args| string_at(args, "purpose")),
        host_code: code.and_then(|code| string_at(code, "host")),
        client_code: code.and_then(|code| string_at(code, "client")),
        output: output.clone(),
        error_summary: if state == CordisToolState::Error {
            output.as_deref().map(first_line)
        } else {
            None
        },
        state,
    }
}

/// Derive one Run card and its successful activation metadata.
pub fn cordis_run_card(block: &ToolCallBlock) -> CordisRunCard {
    let settled = block.is_settled();
    let raw = args_raw(block);
    let args = parse_args(&raw);
    let meta = meta_object(block);
    let state = state_of(block);
    let output = settled.then(|| output_of(block)).flatten();
    let raw_mode = args.as_ref().and_then(|args| string_at(args, "mode"));
    let args_plugin_id = args.as_ref().and_then(|args| string_at(args, "pluginId"));
    let args_package_id = args.as_ref().and_then(|args| string_at(args, "packageId"));
    CordisRunCard {
        plugin_id: meta
            .as_ref()
            .and_then(|meta| string_at(meta, "pluginId"))
            .or(args_plugin_id)
            .map(CordisDynamicPluginId),
        package_id: meta
            .as_ref()
            .and_then(|meta| string_at(meta, "packageId"))
            .or(args_package_id)
            .map(CordisDynamicPackageId),
        plugin_run_id: meta
            .as_ref()
            .and_then(|meta| string_at(meta, "pluginRunId"))
            .map(CordisDynamicPluginRunId),
        mode: match raw_mode.as_deref() {
            Some("run") => Some(CordisDynamicRunMode::Run),
            Some("update") => Some(CordisDynamicRunMode::Update),
            _ => None,
        },
        seq: block.settled_result().map(|result| result.seq),
        output: output.clone(),
        error_summary: if state == CordisToolState::Error {
            output.as_deref().map(first_line)
        } else {
            None
        },
        state,
    }
}

/// Derive one Stop or Remove card from its frozen call/result slice.
pub fn cordis_action_card(block: &ToolCallBlock) -> CordisActionCard {
    let settled = block.is_settled();
    let args = parse_args(&args_raw(block));
    let state = state_of(block);
    let output = settled.then(|| output_of(block)).flatten();
    CordisActionCard {
        plugin_id: args
            .as_ref()
            .and_then(|args| string_at(args, "pluginId").or_else(|| string_at(args, "id")))
            .map(CordisDynamicPluginId),
        output: output.clone(),
        error_summary: if state == CordisToolState::Error {
            output.as_deref().map(first_line)
        } else {
            None
        },
        state,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ARGS: &str = "{\"name\":\"clock\",\"purpose\":\"顶栏时钟\",\"code\":{\"client\":\"return {}\",\"host\":\"harness.handle('now', () => Date.now())\"}}";

    #[test]
    fn define_card_reads_arguments_and_running_state() {
        let card = cordis_define_card(&ToolCallBlock::started("call-1", "cordis_define", ARGS));
        assert_eq!(card.name.as_deref(), Some("clock"));
        assert_eq!(card.purpose.as_deref(), Some("顶栏时钟"));
        assert_eq!(card.client_code.as_deref(), Some("return {}"));
        assert!(
            card.host_code
                .as_deref()
                .is_some_and(|host| host.contains("harness.handle"))
        );
        assert_eq!(card.state, CordisToolState::Running);
        assert_eq!(card.plugin_id, None);
        assert_eq!(card.output, None);
    }

    #[test]
    fn truncated_arguments_degrade_to_raw_first_line() {
        let card = cordis_define_card(&ToolCallBlock::started(
            "call-1",
            "cordis_define",
            "{\"name\":\"clo",
        ));
        assert_eq!(card.name.as_deref(), Some("{\"name\":\"clo"));
        assert_eq!(card.purpose, None);
    }

    #[test]
    fn result_meta_and_error_lifecycle_match_the_web_model() {
        let mut block = ToolCallBlock::result("call-1", "cordis_define", ARGS, 2);
        let ToolCallBlock::Result(result) = &mut block else {
            unreachable!()
        };
        result.content =
            vec![json!({"type":"text","text":"SyntaxError: unexpected token\n  at line 3"})];
        result.is_error = true;
        result.meta = Some(json!({"pluginId":"dyn-1","packageId":"pkg-1"}));

        let card = cordis_define_card(&block);
        assert_eq!(card.state, CordisToolState::Error);
        assert_eq!(
            card.error_summary.as_deref(),
            Some("SyntaxError: unexpected token")
        );
        assert_eq!(
            card.plugin_id, None,
            "error metadata is intentionally ignored"
        );
    }

    #[test]
    fn non_text_result_content_is_pretty_json() {
        let mut block = ToolCallBlock::result("call-1", "cordis_define", ARGS, 2);
        let ToolCallBlock::Result(result) = &mut block else {
            unreachable!()
        };
        result.content = vec![json!({"type":"reasoning","text":"weighing it"})];
        let output = cordis_define_card(&block).output.expect("output");
        assert!(output.contains("\"type\": \"reasoning\""));
    }
}
