//! Released V3 plugin-source conversion and declared message traversal.

use super::common::{event_type, format_error};
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::{SessionFormatEvent, SessionFormatJsonObject};

/// Visit only messages carried by first-party event payloads.
pub fn map_event_messages<F>(
    event: &SessionFormatEvent,
    mut transform: F,
) -> Result<SessionFormatEvent, SessionFormatError>
where
    F: FnMut(SessionFormatJsonObject) -> Result<SessionFormatJsonObject, SessionFormatError>,
{
    let Some(data) = event.get("data").and_then(Value::as_object) else {
        return Ok(event.clone());
    };
    let kind = event_type(event);
    if kind == "user/message" {
        let mapped = transform(data.clone())?;
        if mapped == *data {
            return Ok(event.clone());
        }
        let mut out = event.clone();
        out.insert("data".into(), Value::Object(mapped));
        return Ok(out);
    }
    if matches!(
        kind,
        "developer/message" | "system/message" | "assistant/message" | "tool/result"
    ) {
        let Some(message) = data.get("message").and_then(Value::as_object) else {
            return Err(format_error(format!("{kind} requires a message")));
        };
        let mapped = transform(message.clone())?;
        if mapped == *message {
            return Ok(event.clone());
        }
        let mut new_data = data.clone();
        new_data.insert("message".into(), Value::Object(mapped));
        let mut out = event.clone();
        out.insert("data".into(), Value::Object(new_data));
        return Ok(out);
    }
    let key = match kind {
        "agent/inbox/spliced" => "inserted",
        "session/title-llm-request" => "messages",
        _ => return Ok(event.clone()),
    };
    let Some(messages) = data.get(key).and_then(Value::as_array) else {
        return Err(format_error(format!("{kind} requires message array")));
    };
    let mut changed = false;
    let mut mapped = Vec::with_capacity(messages.len());
    for message in messages {
        let Some(message_object) = message.as_object() else {
            return Err(format_error(format!("{kind} requires message objects")));
        };
        let next = transform(message_object.clone())?;
        if Value::Object(next.clone()) != *message {
            changed = true;
        }
        mapped.push(Value::Object(next));
    }
    if !changed {
        return Ok(event.clone());
    }
    let mut new_data = data.clone();
    new_data.insert(key.into(), Value::Array(mapped));
    let mut out = event.clone();
    out.insert("data".into(), Value::Object(new_data));
    Ok(out)
}

fn renamed_producer(plugin: &str) -> Option<&'static str> {
    match plugin {
        "compact" => Some("compact-checkpoint"),
        "tools-code-mode" | "tools-ptc" => Some("ptc-mode"),
        "dsh-compaction-basic" => Some("compact-basic"),
        "@deepseek-ai/dsh-system-prompt" => Some("runtime-context"),
        _ => None,
    }
}

fn same_name_producer(plugin: &str) -> bool {
    matches!(
        plugin,
        "agent-instructions"
            | "session-reference"
            | "team-message"
            | "goal"
            | "skill-invocation"
            | "skill-catalog"
            | "coordinator"
            | "subagent-report"
            | "subagent-settled"
            | "webhook"
            | "agent-message"
            | "model-selection"
            | "plan-mode"
            | "time-context"
            | "tmux-context"
            | "user-approval"
            | "repeat-tool-reminder"
            | "tool-cordis"
            | "cordis-host-runner"
            | "tool-goal"
            | "tool-jobs"
            | "hooks-codex"
            | "hooks-claude-code"
            | "schedule"
            | "dsh-session-title-llm"
    )
}

fn producer_kind(plugin: &str, role: Option<&Value>) -> String {
    if plugin == "@deepseek-ai/dsh-system-prompt" && role == Some(&json!("system")) {
        return "system-prompt".into();
    }
    if let Some(renamed) = renamed_producer(plugin) {
        return renamed.into();
    }
    if same_name_producer(plugin) {
        return plugin.into();
    }
    format!("plugin:{plugin}")
}

/// Lift one released V3 plugin source into the current producer-owned shape.
pub fn rewrite_plugin_source(
    source: &SessionFormatJsonObject,
    seq: u64,
    role: Option<&Value>,
) -> Result<SessionFormatJsonObject, SessionFormatError> {
    let Some(plugin) = source.get("plugin").and_then(Value::as_str) else {
        return Err(format_error(format!(
            "plugin source at seq {seq} is not canonical: plugin requires a string"
        )));
    };
    let kind = producer_kind(plugin, role);
    let mut out = SessionFormatJsonObject::new();
    for (key, value) in source {
        if key == "plugin" {
            continue;
        }
        if key == "kind" {
            out.insert(key.clone(), json!(kind));
        } else {
            out.insert(key.clone(), value.clone());
        }
    }
    if !out.contains_key("kind") {
        out.insert("kind".into(), json!(kind));
    }
    Ok(out)
}

/// Convert released plugin wrappers while retaining every direct source kind.
pub fn rewrite_v3_message_source(
    source: &SessionFormatJsonObject,
    seq: u64,
    role: Option<&Value>,
) -> Result<SessionFormatJsonObject, SessionFormatError> {
    let Some(kind) = source.get("kind").and_then(Value::as_str) else {
        return Err(format_error(format!(
            "message source at seq {seq} requires a nonempty kind"
        )));
    };
    if kind.is_empty() {
        return Err(format_error(format!(
            "message source at seq {seq} requires a nonempty kind"
        )));
    }
    if kind == "plugin" {
        rewrite_plugin_source(source, seq, role)
    } else {
        Ok(source.clone())
    }
}
