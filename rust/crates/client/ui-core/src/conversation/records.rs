//! Finalized Conversation node records (`contract/records.ts`).
//!
//! Records are pure data folded from the loaded Session event window; the
//! assembler in [`crate::conversation::assembler`] owns their identity and ordering.

use serde_json::Value;

/// Request configuration recorded for one provider call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssistantRequestConfig {
    pub provider: String,
    pub model: String,
    pub purpose: Option<String>,
    pub thinking: Option<String>,
    pub reasoning_effort: Option<String>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub stop: Vec<String>,
}

/// Assistant content blocks sorted by what a UI target presents.
#[derive(Clone, Debug, PartialEq)]
pub enum AssistantBlock {
    Text(String),
    Reasoning(String),
    Image(Value),
    ToolCall {
        call_id: String,
        name: String,
        args_raw: String,
    },
    Other(Value),
}

impl AssistantBlock {
    /// Classify one wire content block (`{ type: 'text' | 'thinking' | 'image' | 'tool-call', ... }`).
    pub fn from_wire(block: &Value) -> Self {
        let kind = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let text = |key: &str| {
            block
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        match kind {
            "text" => Self::Text(text("text")),
            "thinking" | "reasoning" => Self::Reasoning(if block.get("thinking").is_some() {
                text("thinking")
            } else {
                text("text")
            }),
            "image" => Self::Image(block.get("attachment").cloned().unwrap_or(Value::Null)),
            "tool-call" => Self::ToolCall {
                call_id: block
                    .get("id")
                    .or_else(|| block.get("callId"))
                    .map(json_id)
                    .unwrap_or_default(),
                name: text("name"),
                args_raw: block
                    .get("arguments")
                    .map(|a| {
                        a.as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| a.to_string())
                    })
                    .unwrap_or_default(),
            },
            _ => Self::Other(block.clone()),
        }
    }
}

pub(crate) fn json_id(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Recorded boundaries used to derive assistant latency and throughput.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AssistantTiming {
    pub step_start_time: Option<i64>,
    pub first_token_time: Option<i64>,
    pub completed_time: i64,
}

/// Lifecycle of one durable model retry notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryState {
    Scheduled,
    Started,
    Cancelled,
}

/// Settlement of one slash command.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandOutcome {
    pub success: bool,
    pub text: Option<String>,
    pub source_event_seq: Option<u64>,
}

/// Failure identity carried outside model content on a failed tool result.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolFailure {
    pub name: String,
    pub code: String,
    pub reason: Option<String>,
}

/// Phase of a tool call that has no result yet.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolPhase {
    /// Named model call whose arguments are still streaming.
    Preparing,
    /// Dispatched call with complete arguments.
    Started,
    /// Settled call.
    Settled(ToolResult),
}

/// A settled tool result.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResult {
    pub seq: u64,
    pub time: i64,
    pub content: Vec<Value>,
    pub is_error: bool,
    pub error: Option<ToolFailure>,
    pub meta: Option<Value>,
}

/// One preparing, dispatched, or settled call, recursively owning its children.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCallBlock {
    pub call_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub turn: u64,
    pub step: u64,
    /// Unix epoch ms when the current stage began (call time for settled calls).
    pub time: i64,
    /// Raw argument text; a prefix while preparing.
    pub args_raw: String,
    pub phase: ToolPhase,
    pub sub_calls: Vec<ToolCallBlock>,
}

impl ToolCallBlock {
    /// Top-level field read over the (possibly partial) argument text.
    pub fn arg(&self, field: &str) -> Option<Value> {
        partial_json_object(&self.args_raw).and_then(|v| v.get(field).cloned())
    }

    pub fn is_running(&self) -> bool {
        !matches!(self.phase, ToolPhase::Settled(_))
    }
}

/// Parse a JSON object prefix by closing open strings, arrays, and objects.
pub fn partial_json_object(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return v.is_object().then_some(v);
    }
    let mut stack = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut last_complete = 0;
    for (i, ch) in text.char_indices() {
        if in_string {
            match (escaped, ch) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' | '[' => stack.push(ch),
            '}' | ']' => {
                stack.pop();
            }
            ',' => last_complete = i,
            _ => {}
        }
    }
    let mut candidates = vec![text.to_string()];
    if last_complete > 0 {
        candidates.push(text[..last_complete].to_string());
    }
    for base in candidates {
        let mut s = base.clone();
        if in_string && s.len() == text.len() {
            if escaped {
                s.pop();
            }
            s.push('"');
        }
        let mut st = Vec::new();
        let mut ins = false;
        let mut esc = false;
        for ch in s.chars() {
            if ins {
                match (esc, ch) {
                    (true, _) => esc = false,
                    (false, '\\') => esc = true,
                    (false, '"') => ins = false,
                    _ => {}
                }
                continue;
            }
            match ch {
                '"' => ins = true,
                '{' | '[' => st.push(ch),
                '}' | ']' => {
                    st.pop();
                }
                _ => {}
            }
        }
        for open in st.iter().rev() {
            s.push(if *open == '{' { '}' } else { ']' });
        }
        if let Ok(v) = serde_json::from_str::<Value>(&s) {
            if v.is_object() {
                return Some(v);
            }
        }
    }
    let _ = stack;
    None
}

/// Checkpoint-correlated compaction evidence carried by an integrated manual
/// `/compact` command. This is the checkpoint summary only; before the
/// replacement lands the command keeps its ordinary lifecycle presentation.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandCompaction {
    pub seq: u64,
    pub time: i64,
    pub summary_event_seq: Option<u64>,
    pub shadowed_item_count: Option<u64>,
    pub shadowed_token_count: Option<u64>,
}

/// Finalized conversation node union; `seq` orders the flow.
#[derive(Clone, Debug, PartialEq)]
pub enum ConversationNode {
    User {
        message_id: Option<String>,
        seq: u64,
        time: i64,
        content: Vec<Value>,
        source: Value,
    },
    Assistant {
        seq: u64,
        message_id: Option<String>,
        time: i64,
        turn: u64,
        step: u64,
        blocks: Vec<AssistantBlock>,
        usage: Option<Value>,
        request_config: Option<AssistantRequestConfig>,
        timing: Option<AssistantTiming>,
        interrupted: bool,
    },
    Steering {
        message_id: String,
        seq: u64,
        time: i64,
        content: Vec<Value>,
        source: Value,
    },
    Context {
        seq: u64,
        time: i64,
        content: Vec<Value>,
        source: Value,
        producer: Option<String>,
    },
    ModelRetry {
        seq: u64,
        time: i64,
        data: Value,
        retry_state: RetryState,
    },
    TurnError {
        seq: u64,
        time: i64,
        turn: u64,
        step: u64,
        message: String,
        code: Option<String>,
    },
    TurnMaxTokens {
        seq: u64,
        time: i64,
        turn: u64,
        step: u64,
    },
    Tool {
        seq: u64,
        block: ToolCallBlock,
    },
    Command {
        seq: u64,
        time: i64,
        command_id: String,
        name: Option<String>,
        args: Option<String>,
        outcome: Option<CommandOutcome>,
        compaction: Option<Box<CommandCompaction>>,
    },
    Compaction {
        seq: u64,
        time: i64,
        summary_event_seq: Option<u64>,
        shadowed_item_count: Option<u64>,
        shadowed_token_count: Option<u64>,
        progress: Option<CompactionProgress>,
    },
    Unknown {
        seq: u64,
        time: i64,
        kind: String,
        data: Value,
    },
}

impl ConversationNode {
    pub fn seq(&self) -> u64 {
        match self {
            Self::User { seq, .. }
            | Self::Assistant { seq, .. }
            | Self::Steering { seq, .. }
            | Self::Context { seq, .. }
            | Self::ModelRetry { seq, .. }
            | Self::TurnError { seq, .. }
            | Self::TurnMaxTokens { seq, .. }
            | Self::Tool { seq, .. }
            | Self::Command { seq, .. }
            | Self::Compaction { seq, .. }
            | Self::Unknown { seq, .. } => *seq,
        }
    }
}

/// Automatic compaction progress without a committed replacement checkpoint.
/// Terminal states never animate; `Landed` is represented by `None` on the node.
#[derive(Clone, Debug, PartialEq)]
pub enum CompactionProgress {
    Running,
    Interrupted,
    Ended { error: Option<String> },
}

/// In-progress assistant output (chunk accumulator product).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartialAssistant {
    pub turn: u64,
    pub step: u64,
    pub blocks: Vec<AssistantBlock>,
}

/// One todo item from `todo_write` (`dsh-tool-todo`).
#[derive(Clone, Debug, PartialEq)]
pub struct TodoItem {
    pub content: String,
    pub status: String,
    pub active_form: Option<String>,
}

/// Plain text of user content blocks, joined by blank lines.
pub fn content_text(content: &[Value]) -> String {
    content
        .iter()
        .filter_map(|b| {
            (b.get("type").and_then(Value::as_str) == Some("text"))
                .then(|| b.get("text")?.as_str())
                .flatten()
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partial_arguments_close_open_strings() {
        let v = partial_json_object(r#"{"path": "src/ma"#).unwrap();
        assert_eq!(v["path"], json!("src/ma"));
        let v = partial_json_object(r#"{"a": 1, "b": [1, 2"#).unwrap();
        assert_eq!(v["b"], json!([1, 2]));
        assert!(partial_json_object("[1").is_none());
    }

    #[test]
    fn classifies_wire_blocks() {
        assert_eq!(
            AssistantBlock::from_wire(&json!({"type":"text","text":"hi"})),
            AssistantBlock::Text("hi".into())
        );
        assert!(matches!(
            AssistantBlock::from_wire(
                &json!({"type":"tool-call","id":"c1","name":"bash","arguments":"{}"})
            ),
            AssistantBlock::ToolCall { .. }
        ));
    }
}
