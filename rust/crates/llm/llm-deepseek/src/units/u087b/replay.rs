//! Minimal native thinking metadata; durable Harness blocks own all response text.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use dsh_llm_llm::units::u085a::{ContentBlock, LlmError, Message, MessageSource, ReplayEnvelope};

/// Index-aligned metadata retained alongside each emitted Harness block.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplayBlock {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

impl ReplayBlock {
    pub fn new(kind: &str) -> Self {
        Self {
            kind: kind.into(),
            signature: None,
        }
    }
}

/// Reject malformed JSON objects at provider and durable-data reads.
pub fn object(value: &Value, code: &str) -> Result<Map<String, Value>, LlmError> {
    value
        .as_object()
        .cloned()
        .ok_or_else(|| LlmError::new("DeepSeek Messages expected a JSON object", code))
}

pub fn object_or_malformed(value: &Value) -> Result<Map<String, Value>, LlmError> {
    object(value, "MALFORMED_RESPONSE")
}

/// Construct response metadata without duplicating the assistant text.
pub fn replay_state(model: &str, blocks: &[ReplayBlock]) -> ReplayEnvelope {
    ReplayEnvelope {
        response: json!({
            "kind": "deepseek-messages",
            "version": 1,
            "model": model,
        }),
        blocks: Some(
            blocks
                .iter()
                .map(|block| {
                    serde_json::to_value(block).expect("replay block serialization is infallible")
                })
                .collect(),
        ),
    }
}

fn invalid_replay(detail: impl AsRef<str>) -> LlmError {
    LlmError::new(
        format!("DeepSeek Messages replay: {}", detail.as_ref()),
        "INVALID_REPLAY_STATE",
    )
}

fn validate_replay(message: &Message, model: &str) -> Result<Option<Vec<ReplayBlock>>, LlmError> {
    let MessageSource::Model {
        model: source_model,
        replay_state: Some(raw),
        ..
    } = message.source()
    else {
        return Ok(None);
    };
    let envelope = object(raw, "INVALID_REPLAY_STATE")?;
    let response_value = envelope.get("response").cloned().unwrap_or(Value::Null);
    let response = object(&response_value, "INVALID_REPLAY_STATE")?;
    if response.get("kind").and_then(Value::as_str) != Some("deepseek-messages")
        || response.get("version").and_then(|value| {
            value.as_u64().or_else(|| {
                value.as_f64().and_then(|number| {
                    (number.is_finite() && number.fract() == 0.0 && number >= 0.0)
                        .then_some(number as u64)
                })
            })
        }) != Some(1)
    {
        return Err(invalid_replay("unsupported kind or version"));
    }
    if response.get("model").and_then(Value::as_str) != Some(source_model.as_str()) {
        return Err(invalid_replay(
            "model does not match assistant source model",
        ));
    }
    let blocks_value = envelope.get("blocks").and_then(Value::as_array);
    if blocks_value.is_none_or(|blocks| blocks.len() != message.content().len()) {
        return Err(invalid_replay("block count mismatch"));
    }
    let mut blocks = Vec::new();
    for (index, value) in blocks_value.expect("validated above").iter().enumerate() {
        let block = object(value, "INVALID_REPLAY_STATE")?;
        let kind = block.get("type").and_then(Value::as_str).unwrap_or("");
        let content_type = message.content()[index].block_type();
        if kind != content_type || !matches!(kind, "text" | "reasoning" | "tool-call") {
            return Err(invalid_replay("block type mismatch"));
        }
        let signature = block.get("signature");
        if signature.is_some() && (kind != "reasoning" || !signature.is_some_and(Value::is_string))
        {
            return Err(invalid_replay("invalid signature"));
        }
        blocks.push(ReplayBlock {
            kind: kind.into(),
            signature: signature.and_then(Value::as_str).map(str::to_owned),
        });
    }
    Ok((source_model == model).then_some(blocks))
}

/// Validate native replay, discarding unusable metadata before serializing durable content.
pub fn read_replay(
    message: &Message,
    model: &str,
    on_degrade: Option<&dyn Fn(&str)>,
) -> Option<Vec<ReplayBlock>> {
    match validate_replay(message, model) {
        Ok(blocks) => blocks,
        Err(error) => {
            if error.failure.code != "INVALID_REPLAY_STATE" {
                panic!("{error}");
            }
            if let Some(report) = on_degrade {
                report(&error.failure.message);
            }
            None
        }
    }
}

pub fn replay_block_type(block: &ContentBlock) -> Option<&'static str> {
    match block {
        ContentBlock::Text { .. } => Some("text"),
        ContentBlock::Reasoning { .. } => Some("reasoning"),
        ContentBlock::ToolCall { .. } => Some("tool-call"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::{ContentBlock, create_assistant_message};

    #[test]
    fn validates_matching_replay() {
        let state = replay_state(
            "m",
            &[ReplayBlock {
                kind: "reasoning".into(),
                signature: Some("sig".into()),
            }],
        );
        let raw = serde_json::to_value(&state).unwrap();
        let message = create_assistant_message(
            vec![ContentBlock::Reasoning { text: "why".into() }],
            "p",
            "m",
            Some(raw),
        );
        let blocks = read_replay(&message, "m", None).unwrap();
        assert_eq!(blocks[0].signature.as_deref(), Some("sig"));
        assert!(read_replay(&message, "other", None).is_none());
    }
}
