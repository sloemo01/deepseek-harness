//! V3 content tags and request-tool fields admitted before V4 interpretation.

use super::common::{event_seq, event_type, format_error, refusal};
use super::sources::map_event_messages;
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{SessionFormatEvent, SessionFormatJsonObject};

const V3_BLOCK_TYPES: &[&str] = &[
    "text",
    "reasoning",
    "image",
    "file",
    "tool-call",
    "tool-result",
];

fn migrate_block(value: &Value, subject: &str) -> Result<Value, SessionFormatError> {
    let Some(block) = value.as_object() else {
        return Err(format_error(format!(
            "{subject} requires content blocks with string type tags"
        )));
    };
    let Some(kind) = block.get("type").and_then(Value::as_str) else {
        return Err(format_error(format!(
            "{subject} requires content blocks with string type tags"
        )));
    };
    if V3_BLOCK_TYPES.contains(&kind) {
        return Ok(value.clone());
    }
    let mut out = block.clone();
    out.insert("type".into(), json!(format!("plugin:{kind}")));
    Ok(Value::Object(out))
}

/// Convert declared content tags while keeping arguments and extension data opaque.
pub fn migrate_v3_content(
    value: Option<&Value>,
    subject: &str,
) -> Result<Vec<Value>, SessionFormatError> {
    let Some(blocks) = value.and_then(Value::as_array) else {
        return Err(format_error(format!("{subject} content must be an array")));
    };
    blocks
        .iter()
        .enumerate()
        .map(|(index, block)| migrate_block(block, &format!("{subject}[{index}]")))
        .collect()
}

fn migrate_message(
    mut message: SessionFormatJsonObject,
    subject: &str,
) -> Result<SessionFormatJsonObject, SessionFormatError> {
    let original = message.get("content").cloned();
    let converted = migrate_v3_content(original.as_ref(), subject)?;
    if Some(&Value::Array(converted.clone())) != original.as_ref() {
        message.insert("content".into(), Value::Array(converted));
    }
    Ok(message)
}

fn migrate_chunk(value: &Value, subject: &str) -> Result<Value, SessionFormatError> {
    let Some(chunk) = value.as_object() else {
        return Ok(value.clone());
    };
    if chunk.get("type") == Some(&json!("block-end")) {
        let block = migrate_block(
            chunk.get("block").unwrap_or(&Value::Null),
            &format!("{subject}.block"),
        )?;
        if Some(&block) == chunk.get("block") {
            return Ok(value.clone());
        }
        let mut out = chunk.clone();
        out.insert("block".into(), block);
        return Ok(Value::Object(out));
    }
    if chunk.get("type") != Some(&json!("block-start")) {
        return Ok(value.clone());
    }
    let Some(original) = chunk.get("blockType").and_then(Value::as_str) else {
        return Err(format_error(format!(
            "{subject} blockType must be a string"
        )));
    };
    if V3_BLOCK_TYPES.contains(&original) {
        return Ok(value.clone());
    }
    let mut out = chunk.clone();
    out.insert("blockType".into(), json!(format!("plugin:{original}")));
    Ok(Value::Object(out))
}

/// Convert declared V3 extension content and stream tags after result lifting.
pub fn migrate_v3_event_content(
    event: &SessionFormatEvent,
) -> Result<SessionFormatEvent, SessionFormatError> {
    let subject = format!(
        "format v3 {} at seq {}",
        event_type(event),
        event_seq(event)
    );
    let mut mapped = map_event_messages(event, |message| migrate_message(message, &subject))?;
    let Some(data) = mapped.get("data").and_then(Value::as_object).cloned() else {
        return Ok(mapped);
    };
    let mut data = data;
    let kind = event_type(&mapped);
    if kind == "compaction/summary" {
        let summary = migrate_v3_content(data.get("summary"), &format!("{subject}.summary"))?;
        data.insert("summary".into(), Value::Array(summary));
        if data.contains_key("rawOutput") {
            let raw = migrate_v3_content(data.get("rawOutput"), &format!("{subject}.rawOutput"))?;
            data.insert("rawOutput".into(), Value::Array(raw));
        }
    } else if kind == "tool/ptc-dispatch" {
        let content = migrate_v3_content(data.get("content"), &format!("{subject}.content"))?;
        data.insert("content".into(), Value::Array(content));
    } else if kind == "team/message/queued" {
        if let Some(message) = data.get("message").and_then(Value::as_object).cloned() {
            data.insert(
                "message".into(),
                Value::Object(migrate_message(message, &subject)?),
            );
        }
    }
    if kind == "request/header" {
        if let Some(header) = data.get("header").and_then(Value::as_object) {
            if let Some(tools) = header.get("tools").and_then(Value::as_array) {
                for (index, tool) in tools.iter().enumerate() {
                    if tool
                        .as_object()
                        .is_some_and(|tool| tool.contains_key("deferLoading"))
                    {
                        return Err(refusal(format!(
                            "{subject}.header.tools[{index}] contains deferLoading, which is only defined in V4"
                        )));
                    }
                }
            }
        }
    }
    if matches!(kind, "assistant/message" | "assistant/attempt") {
        if let Some(stream) = data.get("stream").and_then(Value::as_array).cloned() {
            let mut converted = Vec::with_capacity(stream.len());
            for (index, entry) in stream.iter().enumerate() {
                if entry.as_object().and_then(|e| e.get("type")) != Some(&json!("chunk")) {
                    converted.push(entry.clone());
                    continue;
                }
                let entry_object = entry.as_object().unwrap();
                let chunk = migrate_chunk(
                    entry_object.get("chunk").unwrap_or(&Value::Null),
                    &format!("{subject}.stream[{index}]"),
                )?;
                let mut next = entry_object.clone();
                next.insert("chunk".into(), chunk);
                converted.push(Value::Object(next));
            }
            data.insert("stream".into(), Value::Array(converted));
        }
    }
    mapped.insert("data".into(), Value::Object(data));
    Ok(mapped)
}
