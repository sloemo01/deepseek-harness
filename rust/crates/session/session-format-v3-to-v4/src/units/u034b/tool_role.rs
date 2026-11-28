//! First-class tool-role messages in the V4 representation.

use super::common::{event_seq, event_type, format_error, refusal};
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{SessionFormatEvent, SessionFormatJsonObject};

fn extension_fields(
    value: &SessionFormatJsonObject,
    fields: &[&str],
    owner: &str,
) -> SessionFormatJsonObject {
    value
        .iter()
        .filter(|(key, _)| !fields.contains(&key.as_str()))
        .map(|(key, field)| (format!("plugin:{owner}:{key}"), field.clone()))
        .collect()
}

fn result_content(value: Option<&Value>, subject: &str) -> Result<Vec<Value>, SessionFormatError> {
    let Some(content) = value.and_then(Value::as_array) else {
        return Err(format_error(format!(
            "{subject} tool-result content must be an array"
        )));
    };
    if content
        .iter()
        .any(|block| block.as_object().and_then(|b| b.get("type")) == Some(&json!("tool-result")))
    {
        return Err(refusal(format!(
            "{subject} contains a nested tool-result unsupported by this converter"
        )));
    }
    Ok(content.clone())
}

/// Lift one released-V3 wrapper tool/result row into the first-class V4 message.
pub fn lift_tool_result(
    event: &SessionFormatEvent,
) -> Result<SessionFormatEvent, SessionFormatError> {
    if event_type(event) != "tool/result" {
        return Ok(event.clone());
    }
    let Some(data) = event.get("data").and_then(Value::as_object) else {
        return Ok(event.clone());
    };
    let Some(message) = data.get("message").and_then(Value::as_object) else {
        return Ok(event.clone());
    };
    if message.get("role") != Some(&json!("user")) {
        return Ok(event.clone());
    }
    let subject = format!(
        "format v3 {} at seq {}",
        event_type(event),
        event_seq(event)
    );
    let source = message.get("source").and_then(Value::as_object);
    let call_id = source.and_then(|s| s.get("callId")).and_then(Value::as_str);
    let content = message.get("content").and_then(Value::as_array);
    let wrapper = content
        .filter(|content| content.len() == 1)
        .and_then(|content| content.first())
        .and_then(Value::as_object);
    let valid_identity = message
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty())
        && source.is_some_and(|source| source.get("kind") == Some(&json!("tool")))
        && call_id.is_some_and(|id| !id.is_empty())
        && wrapper.is_some_and(|wrapper| {
            wrapper.get("type") == Some(&json!("tool-result"))
                && wrapper.get("toolCallId").and_then(Value::as_str) == call_id
        });
    if !valid_identity {
        return Err(format_error(format!(
            "{subject} requires exactly one tool-result wrapper matching its tool source"
        )));
    }
    let wrapper = wrapper.unwrap();
    if let Some(is_error) = wrapper.get("isError") {
        if !is_error.is_boolean() {
            return Err(format_error(format!(
                "{subject} tool-result isError must be boolean"
            )));
        }
    }
    let mut target = SessionFormatJsonObject::new();
    target.insert("role".into(), json!("tool"));
    target.insert(
        "source".into(),
        message.get("source").cloned().unwrap_or(Value::Null),
    );
    target.insert("toolCallId".into(), json!(call_id.unwrap()));
    target.insert(
        "content".into(),
        Value::Array(result_content(wrapper.get("content"), &subject)?),
    );
    if let Some(is_error) = wrapper.get("isError") {
        target.insert("isError".into(), is_error.clone());
    }
    target.insert(
        "id".into(),
        message.get("id").cloned().unwrap_or(Value::Null),
    );
    target.extend(extension_fields(
        message,
        &["id", "role", "source", "content"],
        "message",
    ));
    target.extend(extension_fields(
        wrapper,
        &["type", "toolCallId", "content", "isError"],
        "result",
    ));
    let mut new_data = data.clone();
    new_data.insert("message".into(), Value::Object(target));
    let mut out = event.clone();
    out.insert("data".into(), Value::Object(new_data));
    Ok(out)
}

/// Validate the native V4 first-class tool-role message of one tool/result row.
pub fn assert_v4_tool_result_message(event: &SessionFormatEvent) -> Result<(), SessionFormatError> {
    if event_type(event) != "tool/result" {
        return Ok(());
    }
    let subject = format!(
        "format v4 {} at seq {}",
        event_type(event),
        event_seq(event)
    );
    let data = event
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| format_error(format!("{subject} data must be an object")))?;
    let message = data
        .get("message")
        .and_then(Value::as_object)
        .ok_or_else(|| format_error(format!("{subject} message must be an object")))?;
    if message
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(format_error(format!(
            "{subject} requires a first-class message with a string id"
        )));
    }
    if message.get("role") != Some(&json!("tool")) {
        return Err(format_error(format!(
            "{subject} requires a tool-role message"
        )));
    }
    let source = message.get("source").and_then(Value::as_object);
    let tool_call_id = message.get("toolCallId").and_then(Value::as_str);
    if tool_call_id.is_none_or(str::is_empty)
        || source.and_then(|s| s.get("callId")).and_then(Value::as_str) != tool_call_id
    {
        return Err(format_error(format!(
            "{subject} requires toolCallId matching its tool source"
        )));
    }
    if !source.is_some_and(|source| source.get("kind") == Some(&json!("tool"))) {
        return Err(format_error(format!("{subject} requires a tool source")));
    }
    let Some(content) = message.get("content").and_then(Value::as_array) else {
        return Err(format_error(format!("{subject} requires array content")));
    };
    if content
        .iter()
        .any(|block| block.as_object().and_then(|b| b.get("type")) == Some(&json!("tool-result")))
    {
        return Err(format_error(format!(
            "{subject} content must not contain a released tool-result wrapper"
        )));
    }
    if let Some(is_error) = message.get("isError") {
        if !is_error.is_boolean() {
            return Err(format_error(format!(
                "{subject} isError must be boolean when present"
            )));
        }
    }
    if data.contains_key("error") && message.get("isError") != Some(&json!(true)) {
        return Err(format_error(format!(
            "{subject} carries error metadata for a non-error tool result"
        )));
    }
    Ok(())
}
