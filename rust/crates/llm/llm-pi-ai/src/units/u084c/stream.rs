//! pi-ai assistant event translation into the Harness streaming protocol.

use std::collections::HashMap;

use futures::{Stream, StreamExt};
use regex::Regex;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use dsh_llm_llm::units::u085a::{
    ContentBlock, FinishReason, LlmError, LlmFailure, StreamChunk, TokenUsage,
    is_context_window_exceeded_error, is_quota_exceeded_error,
};

use super::pi::{PiAssistantContent, PiAssistantMessage, PiUsage};
use super::replay::to_pi_replay_state;

pub const CONTEXT_WINDOW_EXCEEDED_CODE: &str = "CONTEXT_WINDOW_EXCEEDED";
pub const EMPTY_RESPONSE_CODE: &str = "EMPTY_RESPONSE";
pub const QUOTA_EXCEEDED_CODE: &str = "QUOTA";

/// Map pi-ai usage; cache fields appear only when non-zero because pi-ai
/// reports zero rather than absence.
pub fn map_usage(usage: &PiUsage) -> TokenUsage {
    TokenUsage {
        input_tokens: usage.input,
        output_tokens: usage.output,
        total_tokens: Some(usage.total_tokens),
        cache_read_tokens: (usage.cache_read > 0).then_some(usage.cache_read),
        cache_write_tokens: (usage.cache_write > 0).then_some(usage.cache_write),
        reasoning_tokens: None,
    }
}

fn regex_matches(pattern: &str, text: &str) -> bool {
    Regex::new(pattern).is_ok_and(|regex| regex.is_match(text))
}

/// Classify terminal pi-ai error text using the same status/wording precedence
/// as the TypeScript adapter.
pub fn classify_pi_ai_error(message: &str) -> &'static str {
    let leading = Regex::new(r"^[45]\d\d\b")
        .ok()
        .and_then(|regex| regex.find(message).map(|found| found.as_str()))
        .unwrap_or(message);
    let status_source = leading;
    if regex_matches(r"\b(?:401|403)\b", status_source) {
        return "AUTH";
    }
    if is_quota_exceeded_error(message) {
        return QUOTA_EXCEEDED_CODE;
    }
    if regex_matches(r"\b429\b", status_source) || regex_matches(r"(?i)rate.?limit", message) {
        return "RATE_LIMIT";
    }
    if regex_matches(r"\b413\b", status_source)
        || regex_matches(
            r"(?i)failed to buffer the request body:\s*length limit exceeded|payload too large|request body too large",
            message,
        )
    {
        return "INVALID_REQUEST";
    }
    if regex_matches(r"\b400\b", status_source) || regex_matches(r"(?i)invalid.?request", message) {
        return "INVALID_REQUEST";
    }
    if regex_matches(r"\b5\d\d\b", status_source) {
        return "SERVER";
    }
    if regex_matches(r"(?i)\btime(?:d)?\s*out\b|timeout", message) {
        return "TIMEOUT";
    }
    if regex_matches(r"(?i)stream ended (?:before|without)\b", message) {
        return "TRANSPORT";
    }
    if regex_matches(
        r"(?i)\b(?:network|connection|socket|fetch)\b|\bECONN[A-Z]+\b",
        message,
    ) || regex_matches(
        r"(?i)\b(?:other side closed|HTTP2 request did not get a response|WebSocket closed unexpectedly)\b",
        message,
    ) || regex_matches(r"(?i)\bterminated\b|premature close", message)
    {
        return "TRANSPORT";
    }
    "PI_AI_ERROR"
}

fn any_overflow_pattern(message: &str) -> bool {
    const PATTERNS: &[&str] = &[
        r"(?i)prompt (?:is )?too long",
        r"(?i)prompt exceeds max length",
        r"(?i)request_too_large",
        r"(?i)input is too long for requested model",
        r"(?i)exceeds the context window",
        r"(?i)exceeds (?:the )?(?:model'?s )?maximum context length(?: of [\d,]+ tokens?|\s*\([\d,]+\))",
        r"(?i)input token count.*exceeds the maximum",
        r"(?i)maximum prompt length is \d+",
        r"(?i)reduce the length of the messages",
        r"(?i)maximum context length is \d+ tokens",
        r"(?i)exceeds (?:the )?maximum allowed input length of [\d,]+ tokens?",
        r"(?i)input \(\d+ tokens\) is longer than the model'?s context length \(\d+ tokens\)",
        r"(?i)exceeds the limit of \d+",
        r"(?i)exceeds the available context size",
        r"(?i)greater than the context length",
        r"(?i)context window exceeds limit",
        r"(?i)exceeded model token limit",
        r"(?i)too large for model with \d+ maximum context length",
        r"(?i)prompt has [\d,]+ tokens?, but the configured context size is [\d,]+ tokens?",
        r"(?i)model_context_window_exceeded",
        r"(?i)prompt too long; exceeded (?:max )?context length",
        r"(?i)range of input length should be",
        r"(?i)context[_ ]length[_ ]exceeded",
        r"(?i)too many tokens",
        r"(?i)token limit exceeded",
    ];
    PATTERNS
        .iter()
        .any(|pattern| regex_matches(pattern, message))
}

fn non_overflow_pattern(message: &str) -> bool {
    regex_matches(r"(?i)^(Throttling error|Service unavailable):", message)
        || regex_matches(r"(?i)rate limit", message)
        || regex_matches(r"(?i)too many requests", message)
}

/// Exact pi-ai `isContextOverflow` heuristic, including silent z.ai overflow
/// and Xiaomi MiMo length-stop overflow.
pub fn pi_ai_context_overflow(message: &PiAssistantMessage, context_window: Option<u64>) -> bool {
    if message.stop_reason == "error" {
        if let Some(error) = &message.error_message {
            if !non_overflow_pattern(error) {
                if any_overflow_pattern(error)
                    || (message.provider == "cerebras"
                        && regex_matches(
                            r"(?i)^4(?:00|13)\s*(?:status code)?\s*\(no body\)",
                            error,
                        ))
                {
                    return true;
                }
            }
        }
    }
    if let Some(context_window) = context_window.filter(|window| *window > 0) {
        let input = message.usage.input + message.usage.cache_read;
        if message.stop_reason == "stop" && input > context_window {
            return true;
        }
        if message.stop_reason == "length"
            && message.usage.output == 0
            && (input as u128) >= (context_window as u128) * 99 / 100
        {
            return true;
        }
    }
    false
}

fn failure(message: impl Into<String>, code: impl Into<String>) -> LlmFailure {
    LlmFailure::new(message, code)
}

/// Map a terminal pi-ai event to the Harness finish reason.
pub fn map_stop_reason(message: &PiAssistantMessage, context_window: Option<u64>) -> FinishReason {
    let pi_ai_overflow = pi_ai_context_overflow(message, context_window);
    let harness_overflow = message.stop_reason == "error"
        && message
            .error_message
            .as_deref()
            .is_some_and(is_context_window_exceeded_error);
    if pi_ai_overflow || harness_overflow {
        return FinishReason::Error {
            failure: failure(
                message.error_message.clone().unwrap_or_else(|| {
                    format!(
                        "pi-ai detected context overflow for model \"{}\"",
                        message.model
                    )
                }),
                CONTEXT_WINDOW_EXCEEDED_CODE,
            ),
        };
    }
    match message.stop_reason.as_str() {
        "stop" => {
            if message.content.is_empty() {
                FinishReason::Error {
                    failure: failure(
                        format!(
                            "model \"{}\" returned a completed response with no content",
                            message.model
                        ),
                        EMPTY_RESPONSE_CODE,
                    ),
                }
            } else {
                FinishReason::Stop
            }
        }
        "length" => FinishReason::MaxTokens,
        "toolUse" => FinishReason::ToolCalls,
        "pending" => FinishReason::Error {
            failure: failure(
                format!("pi-ai stream for model \"{}\" ended pending", message.model),
                "PI_AI_ERROR",
            ),
        },
        "deferred" => FinishReason::Error {
            failure: failure(
                format!(
                    "pi-ai deferred response for model \"{}\" is not supported",
                    message.model
                ),
                "PI_AI_ERROR",
            ),
        },
        "aborted" => FinishReason::Aborted {
            failure: failure(
                message
                    .error_message
                    .clone()
                    .unwrap_or_else(|| "pi-ai stream aborted".into()),
                "ABORTED",
            ),
        },
        "error" => {
            let text = message
                .error_message
                .clone()
                .unwrap_or_else(|| "pi-ai stream error".into());
            FinishReason::Error {
                failure: failure(text.clone(), classify_pi_ai_error(&text)),
            }
        }
        other => FinishReason::Other(serde_json::json!({
            "kind": "error",
            "failure": {
                "message": format!("pi-ai stream for model \"{}\" ended with unknown stopReason \"{other}\"", message.model),
                "code": "PI_AI_ERROR",
            }
        })),
    }
}

fn parse_assistant(value: Option<&Value>) -> Result<PiAssistantMessage, LlmError> {
    serde_json::from_value(value.cloned().unwrap_or(Value::Null)).map_err(|error| {
        LlmError::new(
            format!("pi-ai terminal event carried a malformed assistant message: {error}"),
            "MALFORMED_RESPONSE",
        )
    })
}

/// Stateful translator for one pi-ai event stream.
pub struct PiStreamTranslator {
    tool_ids: HashMap<usize, (String, String)>,
    arguments_error: Option<String>,
    context_window: Option<u64>,
    caller_signal: Option<CancellationToken>,
    requested_model: Option<String>,
    prefix_digest: Option<String>,
}

#[derive(Debug)]
pub struct Translation {
    pub chunks: Vec<StreamChunk>,
    pub terminal: bool,
}

impl PiStreamTranslator {
    pub fn new(
        context_window: Option<u64>,
        caller_signal: Option<CancellationToken>,
        requested_model: Option<String>,
        prefix_digest: Option<String>,
    ) -> Self {
        Self {
            tool_ids: HashMap::new(),
            arguments_error: None,
            context_window,
            caller_signal,
            requested_model,
            prefix_digest,
        }
    }

    /// Translate one structural pi-ai event. Events are represented in their
    /// exact JSON shape so provider-specific optional members survive.
    pub fn process(&mut self, event: &Value) -> Result<Translation, LlmError> {
        let kind = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let index = event
            .get("contentIndex")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize;
        let mut chunks = Vec::new();
        let mut terminal = false;
        match kind {
            "start" => {}
            "text_start" => chunks.push(StreamChunk::BlockStart {
                index,
                block_type: "text".into(),
            }),
            "text_delta" => chunks.push(StreamChunk::TextDelta {
                index,
                text: event
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            }),
            "text_end" => chunks.push(StreamChunk::BlockEnd {
                index,
                block: ContentBlock::Text {
                    text: event
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                },
            }),
            "thinking_start" => chunks.push(StreamChunk::BlockStart {
                index,
                block_type: "reasoning".into(),
            }),
            "thinking_delta" => chunks.push(StreamChunk::ReasoningDelta {
                index,
                text: event
                    .get("delta")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            }),
            "thinking_end" => chunks.push(StreamChunk::BlockEnd {
                index,
                block: ContentBlock::Reasoning {
                    text: event
                        .get("content")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                },
            }),
            "toolcall_start" => {
                let partial = event
                    .get("partial")
                    .and_then(|partial| partial.get("content"))
                    .and_then(Value::as_array)
                    .and_then(|content| content.get(index));
                let is_tool = partial
                    .and_then(|part| part.get("type"))
                    .and_then(Value::as_str)
                    == Some("toolCall");
                let id = if is_tool {
                    partial
                        .and_then(|part| part.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                } else {
                    String::new()
                };
                let name = if is_tool {
                    partial
                        .and_then(|part| part.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                } else {
                    String::new()
                };
                self.tool_ids.insert(index, (id, name));
                chunks.push(StreamChunk::BlockStart {
                    index,
                    block_type: "tool-call".into(),
                });
            }
            "toolcall_delta" => {
                let (id, name) = self.tool_ids.get(&index).cloned().unwrap_or_default();
                chunks.push(StreamChunk::ToolCallDelta {
                    index,
                    id,
                    name: (!name.is_empty()).then_some(name),
                    arguments_delta: event
                        .get("delta")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                });
            }
            "toolcall_end" => {
                let tool = event.get("toolCall").cloned().unwrap_or(Value::Null);
                if let Some(arguments_error) = tool.get("argumentsError").and_then(Value::as_str) {
                    if self.arguments_error.is_none() {
                        let name = tool.get("name").and_then(Value::as_str).unwrap_or_default();
                        self.arguments_error =
                            Some(format!("Tool call \"{name}\": {arguments_error}"));
                    }
                } else {
                    chunks.push(StreamChunk::BlockEnd {
                        index,
                        block: ContentBlock::ToolCall {
                            id: tool
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                            name: tool
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                            arguments: serde_json::to_string(
                                tool.get("arguments").unwrap_or(&Value::Null),
                            )
                            .unwrap_or_else(|_| "null".into()),
                        },
                    });
                }
            }
            "done" => {
                let message = parse_assistant(event.get("message"))?;
                chunks.push(StreamChunk::Usage {
                    usage: map_usage(&message.usage),
                });
                if let Some(error) = &self.arguments_error {
                    if message.stop_reason != "length" {
                        return Err(LlmError::new(error.clone(), "MALFORMED_RESPONSE"));
                    }
                }
                chunks.push(StreamChunk::Finish {
                    reason: map_stop_reason(&message, self.context_window),
                    replay_state: Some(to_pi_replay_state(
                        &message,
                        self.requested_model.as_deref(),
                        self.prefix_digest.as_deref(),
                    )),
                });
                terminal = true;
            }
            "error" => {
                let mut message = parse_assistant(event.get("error"))?;
                if self
                    .caller_signal
                    .as_ref()
                    .is_some_and(CancellationToken::is_cancelled)
                {
                    message.stop_reason = "aborted".into();
                }
                chunks.push(StreamChunk::Usage {
                    usage: map_usage(&message.usage),
                });
                chunks.push(StreamChunk::Finish {
                    reason: map_stop_reason(&message, self.context_window),
                    replay_state: None,
                });
                terminal = true;
            }
            _ => {}
        }
        Ok(Translation { chunks, terminal })
    }
}

/// Translate an asynchronous pi-ai event stream into Harness chunks. The
/// stream ends after the first terminal event; a source that ends without one
/// yields `STREAM_CLOSED` as its terminal error.
pub fn to_stream_chunks(
    events: impl Stream<Item = Value> + Send + 'static,
    context_window: Option<u64>,
    caller_signal: Option<CancellationToken>,
    requested_model: Option<String>,
    prefix_digest: Option<String>,
) -> impl Stream<Item = Result<StreamChunk, LlmError>> + Send + 'static {
    async_stream::try_stream! {
        let mut translator = PiStreamTranslator::new(
            context_window,
            caller_signal,
            requested_model,
            prefix_digest,
        );
        futures::pin_mut!(events);
        let mut terminal = false;
        while let Some(event) = events.next().await {
            let translated = translator.process(&event)?;
            terminal |= translated.terminal;
            for chunk in translated.chunks {
                yield chunk;
            }
            if terminal {
                return;
            }
        }
        if !terminal {
            Err::<StreamChunk, LlmError>(LlmError::new("pi-ai event stream ended without done/error", "STREAM_CLOSED"))?;
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::units::u084c::pi::PiCost;

    fn assistant(stop: &str) -> PiAssistantMessage {
        PiAssistantMessage {
            role: "assistant".into(),
            content: vec![PiAssistantContent::Text {
                text: "ok".into(),
                text_signature: None,
            }],
            api: "openai-completions".into(),
            provider: "openai".into(),
            model: "gpt".into(),
            response_model: None,
            response_id: None,
            provider_thinking_level: None,
            thinking_level: None,
            usage: PiUsage {
                input: 1,
                output: 1,
                cache_read: 0,
                cache_write: 0,
                total_tokens: 2,
                cost: PiCost::zero(),
            },
            stop_reason: stop.into(),
            error_message: None,
            raw_stop_reason: None,
            end_turn: None,
            timestamp: 0.0,
            duration_ms: None,
            extra: Default::default(),
        }
    }

    #[test]
    fn usage_keeps_exact_totals_and_omits_zero_cache() {
        let usage = map_usage(&assistant("stop").usage);
        assert_eq!(usage.total_tokens, Some(2));
        assert!(usage.cache_read_tokens.is_none());
    }

    #[test]
    fn error_classification_follows_status_and_wording() {
        assert_eq!(classify_pi_ai_error("401 unauthorized"), "AUTH");
        assert_eq!(classify_pi_ai_error("429 too many requests"), "RATE_LIMIT");
        assert_eq!(classify_pi_ai_error("500 internal error"), "SERVER");
        assert_eq!(
            classify_pi_ai_error("stream ended before message_stop"),
            "TRANSPORT"
        );
        assert_eq!(classify_pi_ai_error("mystery"), "PI_AI_ERROR");
    }

    #[test]
    fn terminal_done_emits_usage_finish_and_replay() {
        let message = assistant("stop");
        let event = json!({"type":"done","message": message});
        let mut translator =
            PiStreamTranslator::new(None, None, Some("requested".into()), Some("digest".into()));
        let translated = translator.process(&event).unwrap();
        assert!(translated.terminal);
        assert_eq!(translated.chunks.len(), 2);
        assert!(matches!(translated.chunks[0], StreamChunk::Usage { .. }));
        assert!(matches!(translated.chunks[1], StreamChunk::Finish { .. }));
    }

    #[test]
    fn malformed_completed_tool_arguments_fail_after_usage() {
        let mut message = assistant("stop");
        message.usage.input = 0;
        let mut translator = PiStreamTranslator::new(None, None, None, None);
        translator.process(&json!({
            "type":"toolcall_end", "contentIndex":0,
            "toolCall":{"id":"x","name":"bad","arguments":{},"argumentsError":"unexpected token"}
        })).unwrap();
        let error = translator
            .process(&json!({"type":"done","message":message}))
            .unwrap_err();
        assert_eq!(error.failure.code, "MALFORMED_RESPONSE");
        assert!(error.failure.message.contains("Tool call \"bad\""));
    }
}
