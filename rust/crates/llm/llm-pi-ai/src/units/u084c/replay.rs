//! Durable pi-ai replay metadata and assistant-history reconstruction.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use dsh_llm_llm::units::u085a::{ContentBlock, LlmError, Message, MessageSource, ReplayEnvelope};

use super::pi::{PiAssistantContent, PiAssistantMessage, PiUsage};
use super::prefix_binding::PrefixDigests;

/// Per-block half of the pi-ai replay envelope, one entry per content block.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum PiAiReplayBlock {
    #[serde(rename = "text")]
    Text {
        #[serde(skip_serializing_if = "Option::is_none", rename = "textSignature")]
        text_signature: Option<String>,
    },
    #[serde(rename = "reasoning")]
    Reasoning {
        #[serde(skip_serializing_if = "Option::is_none", rename = "thinkingSignature")]
        thinking_signature: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        redacted: Option<bool>,
    },
    #[serde(rename = "tool-call")]
    ToolCall {
        #[serde(skip_serializing_if = "Option::is_none", rename = "thoughtSignature")]
        thought_signature: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        namespace: Option<String>,
    },
}

/// Versioned response-level half of the pi-ai replay envelope.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PiAiReplayResponse {
    pub kind: String,
    pub version: u32,
    pub api: String,
    pub provider: String,
    /// Requested model identity, matching the durable assistant source.
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "responseModel")]
    pub response_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "responseId")]
    pub response_id: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        rename = "providerThinkingLevel"
    )]
    pub provider_thinking_level: Option<String>,
    #[serde(rename = "stopReason")]
    pub stop_reason: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "prefixDigest")]
    pub prefix_digest: Option<String>,
}

/// The validated halves of one pi-ai replay envelope.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PiAiReplayState {
    pub response: PiAiReplayResponse,
    pub blocks: Vec<PiAiReplayBlock>,
}

/// Provider-neutral assistant content plus its model source, the subset of
/// Harness `Message::Assistant` this conversion is typed to accept.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessAssistantMessage {
    pub content: Vec<ContentBlock>,
    pub provider: String,
    pub model: String,
    pub replay_state: Option<Value>,
}

impl HarnessAssistantMessage {
    pub fn from_message(message: &Message) -> Option<Self> {
        let Message::Assistant {
            content, source, ..
        } = message
        else {
            return None;
        };
        let MessageSource::Model {
            provider,
            model,
            replay_state,
        } = source
        else {
            return None;
        };
        Some(Self {
            content: content.clone(),
            provider: provider.clone(),
            model: model.clone(),
            replay_state: replay_state.clone(),
        })
    }
}

/// Parse tool-call argument JSON; malformed model JSON replays as `{}` exactly
/// as pi-ai's tolerant history reconstruction does.
pub fn parse_arguments(raw: &str) -> Value {
    match serde_json::from_str::<Value>(raw) {
        Ok(value) if value.is_object() => value,
        _ => json!({}),
    }
}

/// Zero usage value required by historical pi-ai messages.
pub fn empty_pi_usage() -> PiUsage {
    PiUsage::zero()
}

/// Project a successful pi-ai response into the minimal durable replay state.
/// Blocks are index-aligned with streamed content so assembly pruning remains
/// aligned.
pub fn to_pi_replay_state(
    message: &PiAssistantMessage,
    requested_model: Option<&str>,
    prefix_digest: Option<&str>,
) -> ReplayEnvelope {
    let response = PiAiReplayResponse {
        kind: "pi-ai".into(),
        version: 2,
        api: message.api.clone(),
        provider: message.provider.clone(),
        model: requested_model.unwrap_or(&message.model).to_owned(),
        response_model: message.response_model.clone(),
        response_id: message.response_id.clone(),
        provider_thinking_level: message.provider_thinking_level.clone(),
        stop_reason: message.stop_reason.clone(),
        prefix_digest: prefix_digest.map(str::to_owned),
    };
    let blocks = message
        .content
        .iter()
        .map(|block| match block {
            PiAssistantContent::Text { text_signature, .. } => PiAiReplayBlock::Text {
                text_signature: text_signature.clone(),
            },
            PiAssistantContent::Thinking {
                thinking_signature,
                redacted,
                ..
            } => PiAiReplayBlock::Reasoning {
                thinking_signature: thinking_signature.clone(),
                redacted: *redacted,
            },
            PiAssistantContent::ToolCall {
                thought_signature,
                namespace,
                ..
            } => PiAiReplayBlock::ToolCall {
                thought_signature: thought_signature.clone(),
                namespace: namespace.clone(),
            },
        })
        .map(|block| serde_json::to_value(block).unwrap_or(Value::Null))
        .collect();
    ReplayEnvelope {
        response: serde_json::to_value(response).unwrap_or(Value::Null),
        blocks: Some(blocks),
    }
}

fn invalid_replay(message: impl Into<String>) -> LlmError {
    LlmError::new(
        format!("invalid pi-ai replay state: {}", message.into()),
        "INVALID_REPLAY_STATE",
    )
}

fn non_empty_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<String, LlmError> {
    match object.get(key).and_then(Value::as_str) {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => Err(invalid_replay(format!("{key} must be a non-empty string"))),
    }
}

fn optional_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<String>, LlmError> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        _ => Err(invalid_replay(format!("{key} must be a string"))),
    }
}

/// Validate the durable adapter-private envelope before it reaches pi-ai.
pub fn read_replay_state(value: &Value) -> Result<PiAiReplayState, LlmError> {
    let Some(envelope) = value.as_object() else {
        return Err(invalid_replay("expected a replay envelope"));
    };
    let Some(response) = envelope.get("response").and_then(Value::as_object) else {
        return Err(invalid_replay("expected a response object"));
    };
    if response.get("kind").and_then(Value::as_str) != Some("pi-ai") {
        return Err(invalid_replay("unknown state kind"));
    }
    if response.get("version").and_then(Value::as_u64) != Some(2) {
        return Err(invalid_replay(format!(
            "unsupported version {}",
            response.get("version").unwrap_or(&Value::Null)
        )));
    }
    let api = non_empty_string(response, "api")?;
    let provider = non_empty_string(response, "provider")?;
    let model = non_empty_string(response, "model")?;
    let stop_reason = response
        .get("stopReason")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !["stop", "length", "toolUse", "error", "aborted"].contains(&stop_reason) {
        return Err(invalid_replay("unknown stopReason"));
    }
    let response_model = optional_string(response, "responseModel")?;
    let response_id = optional_string(response, "responseId")?;
    let provider_thinking_level = optional_string(response, "providerThinkingLevel")?;
    let prefix_digest = optional_string(response, "prefixDigest")?;
    let Some(blocks) = envelope.get("blocks").and_then(Value::as_array) else {
        return Err(invalid_replay("blocks must be an array"));
    };
    let mut validated = Vec::with_capacity(blocks.len());
    for (index, raw) in blocks.iter().enumerate() {
        let Some(block) = raw.as_object() else {
            return Err(invalid_replay(format!("block {index} must be an object")));
        };
        let kind = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        for signature in [
            "textSignature",
            "thinkingSignature",
            "thoughtSignature",
            "namespace",
        ] {
            if block.get(signature).is_some_and(|value| !value.is_string()) {
                return Err(invalid_replay(format!(
                    "block {index} {signature} must be a string"
                )));
            }
        }
        if block
            .get("redacted")
            .is_some_and(|value| !value.is_boolean())
        {
            return Err(invalid_replay(format!(
                "block {index} redacted must be boolean"
            )));
        }
        let string = |key: &str| block.get(key).and_then(Value::as_str).map(str::to_owned);
        validated.push(match kind {
            "text" => PiAiReplayBlock::Text {
                text_signature: string("textSignature"),
            },
            "reasoning" => PiAiReplayBlock::Reasoning {
                thinking_signature: string("thinkingSignature"),
                redacted: block.get("redacted").and_then(Value::as_bool),
            },
            "tool-call" => PiAiReplayBlock::ToolCall {
                thought_signature: string("thoughtSignature"),
                namespace: string("namespace"),
            },
            _ => return Err(invalid_replay(format!("block {index} has an unknown type"))),
        });
    }
    Ok(PiAiReplayState {
        response: PiAiReplayResponse {
            kind: "pi-ai".into(),
            version: 2,
            api,
            provider,
            model,
            response_model,
            response_id,
            provider_thinking_level,
            stop_reason: stop_reason.into(),
            prefix_digest,
        },
        blocks: validated,
    })
}

/// Convert provider-neutral blocks without trusting them as same-model replay.
pub fn foreign_assistant(
    message: &HarnessAssistantMessage,
) -> Result<PiAssistantMessage, LlmError> {
    let mut content = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text } => content.push(PiAssistantContent::Text {
                text: text.clone(),
                text_signature: None,
            }),
            ContentBlock::Reasoning { text } => content.push(PiAssistantContent::Thinking {
                thinking: text.clone(),
                thinking_signature: None,
                redacted: None,
            }),
            ContentBlock::ToolCall {
                id,
                name,
                arguments,
            } => content.push(PiAssistantContent::ToolCall {
                id: id.clone(),
                name: name.clone(),
                arguments: parse_arguments(arguments),
                thought_signature: None,
                namespace: None,
            }),
            ContentBlock::Image { .. } => {
                return Err(LlmError::new(
                    "pi-ai chat history cannot represent structured assistant image output",
                    "UNSUPPORTED_CONTENT",
                ));
            }
            _ => {}
        }
    }
    Ok(PiAssistantMessage::foreign(
        message.provider.clone(),
        message.model.clone(),
        content,
    ))
}

/// Recombine durable Harness content with validated pi-ai replay metadata.
pub fn replayed_assistant(
    message: &HarnessAssistantMessage,
    raw_state: &Value,
    prefix_digests: Option<&mut PrefixDigests>,
) -> Result<PiAssistantMessage, LlmError> {
    let state = read_replay_state(raw_state)?;
    if state.response.provider != message.provider {
        return Err(invalid_replay("provider does not match assistant source"));
    }
    if state.response.model != message.model {
        return Err(invalid_replay("model does not match assistant source"));
    }
    if state.blocks.len() != message.content.len() {
        return Err(invalid_replay(
            "block count does not match assistant content",
        ));
    }
    let mut content = Vec::with_capacity(message.content.len());
    for (index, block) in message.content.iter().enumerate() {
        let replay = &state.blocks[index];
        match (block, replay) {
            (ContentBlock::Text { text }, PiAiReplayBlock::Text { text_signature }) => {
                content.push(PiAssistantContent::Text {
                    text: text.clone(),
                    text_signature: text_signature.clone(),
                });
            }
            (
                ContentBlock::Reasoning { text },
                PiAiReplayBlock::Reasoning {
                    thinking_signature,
                    redacted,
                },
            ) => content.push(PiAssistantContent::Thinking {
                thinking: text.clone(),
                thinking_signature: thinking_signature.clone(),
                redacted: *redacted,
            }),
            (
                ContentBlock::ToolCall {
                    id,
                    name,
                    arguments,
                },
                PiAiReplayBlock::ToolCall {
                    thought_signature,
                    namespace,
                },
            ) => content.push(PiAssistantContent::ToolCall {
                id: id.clone(),
                name: name.clone(),
                arguments: parse_arguments(arguments),
                thought_signature: thought_signature.clone(),
                namespace: namespace.clone(),
            }),
            (
                ContentBlock::Text { .. }
                | ContentBlock::Reasoning { .. }
                | ContentBlock::ToolCall { .. },
                _,
            ) => {
                return Err(invalid_replay(format!(
                    "block {index} does not match assistant content"
                )));
            }
            _ => {
                return Err(invalid_replay(format!(
                    "block {index} has an unsupported Harness type"
                )));
            }
        }
    }
    let assistant = PiAssistantMessage {
        role: "assistant".into(),
        content,
        api: state.response.api,
        provider: state.response.provider,
        model: state.response.model,
        response_model: state.response.response_model,
        response_id: state.response.response_id,
        provider_thinking_level: state.response.provider_thinking_level,
        thinking_level: None,
        usage: empty_pi_usage(),
        stop_reason: state.response.stop_reason,
        error_message: None,
        raw_stop_reason: None,
        end_turn: None,
        timestamp: 0.0,
        duration_ms: None,
        extra: Default::default(),
    };
    if let (Some(digest), Some(digests)) = (state.response.prefix_digest, prefix_digests) {
        digests.set(&assistant, digest);
    }
    Ok(assistant)
}

/// Convert one durable Harness assistant message into pi-ai history. Invalid
/// or foreign replay state degrades only that message to provider-neutral
/// history after invoking `on_degrade` with the diagnostic reason.
pub fn to_pi_assistant(
    message: &HarnessAssistantMessage,
    mut on_degrade: Option<impl FnMut(&str)>,
    prefix_digests: Option<&mut PrefixDigests>,
) -> Result<PiAssistantMessage, LlmError> {
    let Some(raw_state) = &message.replay_state else {
        return foreign_assistant(message);
    };
    match replayed_assistant(message, raw_state, prefix_digests) {
        Ok(assistant) => Ok(assistant),
        Err(error) if error.failure.code == "INVALID_REPLAY_STATE" => {
            if let Some(callback) = on_degrade.as_mut() {
                callback(&error.failure.message);
            }
            foreign_assistant(message)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn harness() -> HarnessAssistantMessage {
        HarnessAssistantMessage {
            content: vec![
                ContentBlock::Text {
                    text: "hello".into(),
                },
                ContentBlock::ToolCall {
                    id: "call".into(),
                    name: "tool".into(),
                    arguments: "{\"x\":1}".into(),
                },
            ],
            provider: "anthropic".into(),
            model: "claude".into(),
            replay_state: None,
        }
    }

    #[test]
    fn malformed_tool_arguments_replay_as_empty_object() {
        assert_eq!(parse_arguments("not json"), json!({}));
        assert_eq!(parse_arguments("[]"), json!({}));
        assert_eq!(parse_arguments("{\"x\":1}"), json!({"x": 1}));
    }

    #[test]
    fn foreign_assistant_converts_blocks_and_uses_foreign_api() {
        let assistant = foreign_assistant(&harness()).unwrap();
        assert_eq!(assistant.api, "dsh-foreign");
        assert_eq!(assistant.stop_reason, "toolUse");
        assert_eq!(assistant.content.len(), 2);
    }

    #[test]
    fn replay_roundtrip_restores_signatures_and_records_digest() {
        let state = json!({
            "response": {
                "kind": "pi-ai", "version": 2, "api": "anthropic-messages",
                "provider": "anthropic", "model": "claude", "stopReason": "toolUse",
                "prefixDigest": "digest"
            },
            "blocks": [
                {"type":"text","textSignature":"ts"},
                {"type":"tool-call","thoughtSignature":"sig","namespace":"ns"}
            ]
        });
        let mut input = harness();
        input.replay_state = Some(state);
        let mut digests = PrefixDigests::default();
        let assistant = to_pi_assistant(&input, None::<fn(&str)>, Some(&mut digests)).unwrap();
        assert_eq!(assistant.api, "anthropic-messages");
        assert_eq!(digests.get(&assistant), Some("digest"));
    }

    #[test]
    fn invalid_replay_degrades_to_foreign_with_reason() {
        let mut input = harness();
        input.replay_state = Some(json!({"response":{"kind":"other"},"blocks":[]}));
        let mut reasons = Vec::new();
        let assistant = to_pi_assistant(
            &input,
            Some(|reason: &str| reasons.push(reason.to_owned())),
            None,
        )
        .unwrap();
        assert_eq!(assistant.api, "dsh-foreign");
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains("invalid pi-ai replay state"));
    }
}
