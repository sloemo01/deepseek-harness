//! Non-step event rows: request admission, prompt/tool changes, and model-free prunes.

use dsh_prelude::serde_json::Value;

use super::contract::{ConversationLocation, SessionEventLike, StatsEventKind, StatsEventMetrics};
use super::text::js_len_f64;

/// Turn and step a Location resolves.
pub fn location_turn_step(location: Option<&ConversationLocation>) -> Option<(f64, Option<f64>)> {
    match location? {
        ConversationLocation::Turn { turn } => Some((turn.turn, None)),
        ConversationLocation::Step { turn, step } => Some((turn.turn, Some(step.step))),
        ConversationLocation::Unresolved => None,
    }
}

fn content_blocks(value: Option<&Value>) -> Vec<Value> {
    value.and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Text characters of a message content list.
fn content_chars(content: &[Value]) -> f64 {
    let mut chars = 0.0;
    for block in content {
        if block.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(text) = block.get("text").and_then(Value::as_str) {
                chars += js_len_f64(text);
            }
        }
    }
    chars
}

/// Tool names added or removed by one developer message.
fn tool_changes(content: &[Value]) -> (Vec<String>, Vec<String>) {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    for block in content {
        let Some(tool_name) = block.get("toolName").and_then(Value::as_str) else {
            continue;
        };
        match block.get("type").and_then(Value::as_str) {
            Some("tool-addition") => added.push(tool_name.to_owned()),
            Some("tool-removal") => removed.push(tool_name.to_owned()),
            _ => {}
        }
    }
    (added, removed)
}

fn as_string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

fn as_f64(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
}

fn as_bool(value: Option<&Value>) -> bool {
    value.and_then(Value::as_bool).unwrap_or(false)
}

/// Normalize one non-step event into row values.
pub fn event_metrics(
    event: &SessionEventLike,
    location: Option<&ConversationLocation>,
) -> Option<StatsEventMetrics> {
    let located = location_turn_step(location);
    let base = |kind: StatsEventKind| StatsEventMetrics {
        turn: located.map(|located| located.0),
        step: located.and_then(|located| located.1),
        time: event.time,
        ..StatsEventMetrics::base(kind, None, None, event.time)
    };
    match event.event_type() {
        "request/header" => {
            let header = event.data.get("header")?;
            let config = header.get("config")?;
            let mut metrics = base(StatsEventKind::RequestHeader);
            metrics.reason = as_string(event.data.get("reason"));
            metrics.series = as_bool(event.data.get("startsSeries"));
            metrics.provider = as_string(config.get("provider"));
            metrics.model = as_string(config.get("model"));
            metrics.tool_count = header
                .get("tools")
                .and_then(Value::as_array)
                .map(|tools| tools.len() as f64);
            Some(metrics)
        }
        "system/message" => {
            let content = content_blocks(
                event
                    .data
                    .get("message")
                    .and_then(|message| message.get("content")),
            );
            let chars = content_chars(&content);
            let action = if event.surface_op.as_deref() == Some("append") {
                "append"
            } else if chars == 0.0 {
                "clear"
            } else {
                "replace"
            };
            let mut metrics = base(StatsEventKind::SystemPrompt);
            metrics.surface_op = Some(action.to_owned());
            metrics.chars = Some(chars);
            Some(metrics)
        }
        "developer/message" => {
            let source_kind = event
                .data
                .get("message")
                .and_then(|message| message.get("source"))
                .and_then(|source| source.get("kind"))
                .and_then(Value::as_str);
            if source_kind != Some("tool-registry") {
                return None;
            }
            let content = content_blocks(
                event
                    .data
                    .get("message")
                    .and_then(|message| message.get("content")),
            );
            let (added, removed) = tool_changes(&content);
            if added.is_empty() && removed.is_empty() {
                return None;
            }
            let mut metrics = base(StatsEventKind::ToolSet);
            metrics.added = added;
            metrics.removed = removed;
            Some(metrics)
        }
        "compaction/prune" => {
            let mut metrics = base(StatsEventKind::ContextPrune);
            metrics.shadowed_tokens = as_f64(event.data.get("shadowedTokenCount"));
            Some(metrics)
        }
        "request/context" => {
            let mut metrics = base(StatsEventKind::RequestContext);
            metrics.provider = as_string(event.data.get("provider"));
            metrics.model = as_string(event.data.get("model"));
            metrics.status = as_string(event.data.get("systemPromptUpdate"));
            metrics.chars = as_f64(event.data.get("contextWindow"));
            Some(metrics)
        }
        "llm/retry" => {
            let mut metrics = base(StatsEventKind::ModelRetry);
            metrics.turn = as_f64(event.data.get("turn"));
            metrics.step = as_f64(event.data.get("step"));
            metrics.provider = as_string(event.data.get("provider"));
            metrics.status = as_string(event.data.get("mode"));
            metrics.retry = as_f64(event.data.get("retry"));
            metrics.delay_ms = as_f64(event.data.get("delayMs"));
            metrics.error = event
                .data
                .get("failure")
                .and_then(|failure| failure.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(metrics)
        }
        "assistant/attempt" => {
            let mut metrics = base(StatsEventKind::ModelAttempt);
            metrics.turn = as_f64(event.data.get("turn"));
            metrics.step = as_f64(event.data.get("step"));
            metrics.status = Some("attempt".to_owned());
            Some(metrics)
        }
        "user/message" => {
            let kind = event
                .data
                .get("source")
                .and_then(|source| source.get("kind"))
                .and_then(Value::as_str)?;
            if kind != "runtime-context" && kind != "time-context" {
                return None;
            }
            let content = content_blocks(event.data.get("content"));
            let mut metrics = base(StatsEventKind::ContextRefresh);
            metrics.status = Some(kind.to_owned());
            metrics.chars = Some(content_chars(&content));
            Some(metrics)
        }
        "approval/asked" => {
            let mut metrics = base(StatsEventKind::Approval);
            metrics.status = Some("asked".to_owned());
            metrics.label = as_string(event.data.get("toolName"));
            metrics.error = as_string(event.data.get("reason"));
            Some(metrics)
        }
        "approval/decided" => {
            let mut metrics = base(StatsEventKind::Approval);
            metrics.status = as_string(event.data.get("outcome"));
            Some(metrics)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn normalizes_header_and_system_prompt() {
        let header = SessionEventLike::new(
            "request/header",
            1.0,
            10.0,
            json!({"reason":"user","startsSeries":true,"header":{"config":{"provider":"deepseek","model":"deepseek-chat"},"tools":[{},{}]}}),
        );
        let metrics = event_metrics(&header, None).expect("header metrics");
        assert_eq!(metrics.kind, StatsEventKind::RequestHeader);
        assert_eq!(metrics.provider.as_deref(), Some("deepseek"));
        assert_eq!(metrics.tool_count, Some(2.0));
        assert!(metrics.series);

        let mut prompt = SessionEventLike::new(
            "system/message",
            2.0,
            20.0,
            json!({"message":{"content":[{"type":"text","text":"abc"}]}}),
        );
        prompt.surface_op = Some("append".into());
        let metrics = event_metrics(&prompt, None).expect("prompt metrics");
        assert_eq!(metrics.surface_op.as_deref(), Some("append"));
        assert_eq!(metrics.chars, Some(3.0));
    }

    #[test]
    fn rejects_irrelevant_developer_messages() {
        let event = SessionEventLike::new(
            "developer/message",
            1.0,
            1.0,
            json!({"message":{"source":{"kind":"other"},"content":[{"type":"tool-addition","toolName":"read"}]}}),
        );
        assert_eq!(event_metrics(&event, None), None);
    }
}
