//! Trajectory-owned conversion from durable Session events to ledger view
//! data, ported from `trajectory-event-projection.ts`. The LLM and
//! conversation shapes arrive as narrow documented facades: only the fields
//! the projection reads, in the exact wire vocabulary.

use dsh_prelude::serde_json::Value as JsonValue;

/// Narrow facade over `dsh-llm` `ContentBlock`: the variants the projection
/// classifies, with every other block opaque.
#[derive(Clone, PartialEq, Debug)]
pub enum ContentBlock {
    /// Visible text.
    Text {
        /// The text.
        text: String,
    },
    /// Reasoning text.
    Reasoning {
        /// The text.
        text: String,
    },
    /// An image output.
    Image {
        /// Attachment reference as raw JSON.
        attachment: JsonValue,
    },
    /// A tool call.
    ToolCall {
        /// The call id, as recorded.
        id: JsonValue,
        /// The tool name.
        name: String,
        /// The raw argument JSON text.
        arguments: String,
    },
    /// Any merge-extensible block the projection does not classify.
    Other(JsonValue),
}

/// Trajectory-classified assistant content.
#[derive(Clone, PartialEq, Debug)]
pub enum AssistantBlock {
    /// Visible text.
    Text {
        /// The text.
        text: String,
    },
    /// Reasoning text.
    Reasoning {
        /// The text.
        text: String,
    },
    /// An image output.
    Image {
        /// Attachment reference as raw JSON.
        attachment: JsonValue,
    },
    /// A tool call.
    ToolCall {
        /// The call id as a string.
        call_id: String,
        /// The tool name.
        name: String,
        /// The raw argument JSON text.
        args_raw: String,
    },
    /// A block the projection does not classify, kept whole.
    Other(JsonValue),
}

/// Forms Trajectory presents structurally; unknown merge-extensible values
/// remain opaque.
pub const KNOWN_FORMS: [&str; 6] = [
    "instructions",
    "catalog",
    "snapshot",
    "notice",
    "relay",
    "recall",
];

fn as_record(value: &JsonValue) -> Option<&dsh_prelude::serde_json::Map<String, JsonValue>> {
    value.as_object()
}

fn read_string<'a>(
    record: &'a dsh_prelude::serde_json::Map<String, JsonValue>,
    key: &str,
) -> Option<&'a str> {
    record
        .get(key)
        .and_then(JsonValue::as_str)
        .filter(|value| !value.is_empty())
}

fn collect(
    source: &dsh_prelude::serde_json::Map<String, JsonValue>,
    member: &str,
    field: &str,
) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    if let Some(list) = source.get(member).and_then(JsonValue::as_array) {
        for entry in list {
            if let Some(record) = as_record(entry) {
                if let Some(value) = read_string(record, field) {
                    if !seen.iter().any(|existing| existing == value) {
                        seen.push(value.to_string());
                    }
                }
            }
        }
    }
    seen
}

fn joined(names: &[String]) -> Option<String> {
    if names.is_empty() {
        None
    } else {
        Some(names.join(", "))
    }
}

/// Read the target-supported presentation form from a durable message source,
/// or `None` for the opaque presentation.
pub fn context_form(source: &JsonValue) -> Option<String> {
    let record = as_record(source)?;
    let form = read_string(record, "form")?;
    if KNOWN_FORMS.contains(&form) {
        Some(form.to_string())
    } else {
        None
    }
}

/// The role half of a context producer label.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContextProducerRole {
    /// An injected context.
    Inject,
    /// A recalled session reference.
    Recall,
}

/// Role and label rendered by Trajectory for one context message.
pub struct ContextProducerView {
    /// The role.
    pub role: ContextProducerRole,
    /// The producer label, or the durable kind as fallback.
    pub label: Option<String>,
}

/// Project a durable message source to the Trajectory row's role and producer
/// label.
pub fn context_producer(source: &JsonValue) -> ContextProducerView {
    let Some(record) = as_record(source) else {
        return ContextProducerView {
            role: ContextProducerRole::Inject,
            label: None,
        };
    };
    let Some(kind) = read_string(record, "kind") else {
        return ContextProducerView {
            role: ContextProducerRole::Inject,
            label: None,
        };
    };
    match kind {
        "session-reference" => ContextProducerView {
            role: ContextProducerRole::Recall,
            label: joined(&collect(record, "references", "label"))
                .or_else(|| Some(kind.to_string())),
        },
        "agent-instructions" => ContextProducerView {
            role: ContextProducerRole::Inject,
            label: joined(&collect(record, "changes", "path")).or_else(|| Some(kind.to_string())),
        },
        "skill-invocation" => ContextProducerView {
            role: ContextProducerRole::Inject,
            label: read_string(record, "name")
                .map(str::to_string)
                .or_else(|| Some(kind.to_string())),
        },
        // MessageSourceMap is merge-extensible; keep an unknown producer
        // visible by its durable kind.
        _ => ContextProducerView {
            role: ContextProducerRole::Inject,
            label: Some(kind.to_string()),
        },
    }
}

/// Classify one finalized Assistant block for Trajectory rendering.
pub fn to_assistant_block(block: &ContentBlock) -> AssistantBlock {
    match block {
        ContentBlock::Text { text } => AssistantBlock::Text { text: text.clone() },
        ContentBlock::Reasoning { text } => AssistantBlock::Reasoning { text: text.clone() },
        ContentBlock::Image { attachment } => AssistantBlock::Image {
            attachment: attachment.clone(),
        },
        ContentBlock::ToolCall {
            id,
            name,
            arguments,
        } => AssistantBlock::ToolCall {
            call_id: match id {
                JsonValue::String(text) => text.clone(),
                other => other.to_string(),
            },
            name: name.clone(),
            args_raw: arguments.clone(),
        },
        ContentBlock::Other(value) => AssistantBlock::Other(value.clone()),
    }
}

/// Classify finalized Assistant content for Trajectory rendering, in source
/// order.
pub fn to_assistant_blocks(content: &[ContentBlock]) -> Vec<AssistantBlock> {
    content.iter().map(to_assistant_block).collect()
}

/// Create the initial Trajectory block for one streamed Assistant block kind,
/// ready to receive deltas.
pub fn empty_assistant_block(block_type: &str) -> AssistantBlock {
    match block_type {
        "text" => AssistantBlock::Text {
            text: String::new(),
        },
        "reasoning" => AssistantBlock::Reasoning {
            text: String::new(),
        },
        "tool-call" => AssistantBlock::ToolCall {
            call_id: String::new(),
            name: String::new(),
            args_raw: String::new(),
        },
        _ => AssistantBlock::Other(JsonValue::Null),
    }
}

/// Display-safe failure fields retained by Trajectory projections.
pub struct DisplayFailure {
    /// Stable provider code.
    pub code: Option<String>,
    /// Sanitized message.
    pub message: String,
}

/// Convert a durable failure to locale-independent fields safe for
/// Trajectory. Provider AUTH messages may echo a masked or partially
/// preserved credential: keep the raw diagnostic in the Session log, but
/// never retain it in UI state.
pub fn display_failure(failure: &JsonValue) -> DisplayFailure {
    if !failure.is_object() {
        return DisplayFailure {
            code: None,
            message: match failure {
                JsonValue::String(text) => text.clone(),
                other => other.to_string(),
            },
        };
    }
    let code = failure.get("code").and_then(JsonValue::as_str);
    if code == Some("AUTH") {
        return DisplayFailure {
            code: Some("AUTH".to_string()),
            message: String::new(),
        };
    }
    DisplayFailure {
        code: code.map(str::to_string),
        message: failure
            .get("message")
            .and_then(JsonValue::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| failure.to_string()),
    }
}

/// Narrow facade over `dsh-llm` `StreamChunk`: the variants the timing rule
/// inspects.
pub enum StreamChunk {
    /// Visible text delta.
    TextDelta {
        /// The delta text.
        text: String,
    },
    /// Reasoning delta.
    ReasoningDelta {
        /// The delta text.
        text: String,
    },
    /// Tool-call delta.
    ToolCallDelta {
        /// The arguments delta.
        arguments_delta: String,
        /// The tool name, on the first delta.
        name: Option<String>,
    },
    /// Any other chunk.
    Other,
}

/// Whether a stream chunk carries visible model output for Trajectory
/// timing: a non-empty text, reasoning, or tool-call delta.
pub fn is_token_delta(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::TextDelta { text } | StreamChunk::ReasoningDelta { text } => !text.is_empty(),
        StreamChunk::ToolCallDelta {
            arguments_delta,
            name,
        } => !arguments_delta.is_empty() || name.is_some(),
        StreamChunk::Other => false,
    }
}
