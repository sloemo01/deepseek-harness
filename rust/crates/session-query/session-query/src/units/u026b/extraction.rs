//! First-party semantic text extraction for session-query consumers.

use serde_json::Value;

use super::types::SessionEvent;

fn string<'a>(value: Option<&'a Value>) -> Option<&'a str> {
    value.and_then(Value::as_str)
}

fn array<'a>(value: Option<&'a Value>) -> Option<&'a [Value]> {
    value.and_then(Value::as_array).map(Vec::as_slice)
}

fn join_text(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn block_text(block: &Value) -> Vec<String> {
    match string(block.get("type")) {
        Some("text") => string(block.get("text"))
            .map(str::to_owned)
            .into_iter()
            .collect(),
        Some("reasoning") => Vec::new(),
        Some("tool-call") => [
            string(block.get("name")).unwrap_or_default().to_owned(),
            string(block.get("arguments"))
                .unwrap_or_default()
                .to_owned(),
        ]
        .into_iter()
        .collect(),
        // ContentBlockMap is merge-extensible. Unknown blocks do not become
        // searchable merely because their payload happens to contain strings.
        _ => Vec::new(),
    }
}

fn content_text(content: Option<&Value>) -> String {
    let Some(blocks) = array(content) else {
        return String::new();
    };
    join_text(blocks.iter().flat_map(block_text))
}

fn turn_end_text(reason: Option<&Value>) -> String {
    match string(reason.and_then(|reason| reason.get("kind"))) {
        Some("error") => join_text([
            "error".to_owned(),
            string(
                reason
                    .and_then(|reason| reason.get("error"))
                    .and_then(|error| error.get("message")),
            )
            .unwrap_or_default()
            .to_owned(),
        ]),
        Some("aborted") => "aborted".into(),
        Some(kind @ ("max-tokens" | "interrupted")) => kind.into(),
        // Unknown outcomes stay out until their owner defines which detail is
        // semantic rather than structural.
        _ => String::new(),
    }
}

/// Extract searchable semantic text from one first-party session event.
///
/// Structural boundaries, embedded raw streams, request envelopes, and unknown
/// declaration-merged events contribute no text.
pub fn extract_session_event_text(event: &SessionEvent) -> String {
    match event.event_type.as_str() {
        "user/message" => content_text(event.data.get("content")),
        "assistant/message" => content_text(
            event
                .data
                .get("message")
                .and_then(|message| message.get("content")),
        ),
        "tool/call" => join_text([
            string(event.data.get("name"))
                .unwrap_or_default()
                .to_owned(),
            string(event.data.get("arguments"))
                .unwrap_or_default()
                .to_owned(),
        ]),
        "tool/result" => join_text([
            content_text(
                event
                    .data
                    .get("message")
                    .and_then(|message| message.get("content")),
            ),
            string(event.data.get("error").and_then(|error| error.get("name")))
                .unwrap_or_default()
                .to_owned(),
            string(event.data.get("error").and_then(|error| error.get("code")))
                .unwrap_or_default()
                .to_owned(),
        ]),
        "todo/write" => join_text(
            array(event.data.get("todos"))
                .unwrap_or_default()
                .iter()
                .flat_map(|todo| {
                    [
                        string(todo.get("status")).unwrap_or_default().to_owned(),
                        string(todo.get("content")).unwrap_or_default().to_owned(),
                    ]
                }),
        ),
        "turn/end" => turn_end_text(event.data.get("reason")),
        "turn/start" | "step/start" | "step/end" | "assistant/attempt" | "request/header" => {
            String::new()
        }
        // SessionEventMap is merge-extensible. Unknown events remain
        // non-searchable until a concrete first-party consumer defines semantics.
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn extraction_matches_first_party_semantics() {
        let event = SessionEvent {
            event_type: "assistant/message".into(),
            seq: 0,
            time: 0,
            data: json!({"message":{"content":[
                {"type":"text","text":" hello "},
                {"type":"reasoning","text":"hidden"},
                {"type":"tool-call","name":"run","arguments":"{}"}
            ]}}),
            surface_op: None,
            source_event_seqs: vec![],
            extra: Default::default(),
        };
        assert_eq!(extract_session_event_text(&event), "hello\nrun\n{}");
    }
}
