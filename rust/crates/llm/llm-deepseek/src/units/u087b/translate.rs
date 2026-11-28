//! Translate Messages events while preserving block order and replay metadata.

use std::collections::HashMap;

use futures::Stream;
use serde_json::Value;

use dsh_llm_llm::units::u085a::{
    ContentBlock, FinishReason, LlmError, LlmFailure, StreamChunk, TokenUsage,
};

use super::replay::{ReplayBlock, object_or_malformed, replay_state};

#[derive(Clone, Debug)]
struct BlockState {
    index: usize,
    content: ContentBlock,
    replay: ReplayBlock,
    closed: bool,
    json: String,
}

const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// JSON numbers have one numeric type in JavaScript: integral finite values
/// written as `1` or `1.0` are both safe integers.
fn safe_nonnegative_integer(value: &Value) -> Option<u64> {
    if let Some(number) = value.as_u64() {
        return (number <= MAX_SAFE_INTEGER).then_some(number);
    }
    value.as_f64().and_then(|number| {
        (number.is_finite()
            && number >= 0.0
            && number.fract() == 0.0
            && number <= MAX_SAFE_INTEGER as f64)
            .then_some(number as u64)
    })
}

/// JavaScript `String(value)` for the JSON values that can appear in provider envelopes.
fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(value)) => value.to_string(),
        Some(Value::Number(value)) => value.to_string(),
        Some(Value::String(value)) => value.clone(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|value| match value {
                Value::Null => String::new(),
                _ => js_string(Some(value)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

fn malformed(detail: impl AsRef<str>) -> LlmError {
    LlmError::new(
        format!("DeepSeek Messages stream: {}", detail.as_ref()),
        "MALFORMED_RESPONSE",
    )
}

/// Decode a required string from provider JSON.
pub fn string(value: &Value) -> Result<String, LlmError> {
    value.as_str().map(str::to_owned).ok_or_else(|| {
        LlmError::new(
            "DeepSeek Messages expected a string field",
            "MALFORMED_RESPONSE",
        )
    })
}

fn index_of(event: &serde_json::Map<String, Value>) -> Result<usize, LlmError> {
    let value = event.get("index").unwrap_or(&Value::Null);
    safe_nonnegative_integer(value)
        .filter(|index| *index <= usize::MAX as u64)
        .map(|index| index as usize)
        .ok_or_else(|| malformed("invalid block index"))
}

fn update_usage(usage: &mut TokenUsage, raw: &Value) -> Result<(), LlmError> {
    let fields = object_or_malformed(raw)?;
    for (wire, local) in [
        ("input_tokens", "input"),
        ("output_tokens", "output"),
        ("cache_read_input_tokens", "cache-read"),
        ("cache_creation_input_tokens", "cache-write"),
    ] {
        let Some(value) = fields.get(wire) else {
            continue;
        };
        let Some(number) = safe_nonnegative_integer(value) else {
            return Err(malformed(format!("invalid {wire}")));
        };
        match local {
            "input" => usage.input_tokens = number,
            "output" => usage.output_tokens = number,
            "cache-read" => usage.cache_read_tokens = Some(number),
            _ => usage.cache_write_tokens = Some(number),
        }
    }
    Ok(())
}

fn start_block(
    event: &serde_json::Map<String, Value>,
    index: usize,
) -> Result<BlockState, LlmError> {
    let native = object_or_malformed(event.get("content_block").unwrap_or(&Value::Null))?;
    let kind = native.get("type").and_then(Value::as_str);
    let (content, replay) = match kind {
        Some("text") => (
            ContentBlock::Text {
                text: string(native.get("text").unwrap_or(&Value::Null))?,
            },
            ReplayBlock::new("text"),
        ),
        Some("thinking") => {
            let signature = native
                .get("signature")
                .map(|value| string(value))
                .transpose()?;
            (
                ContentBlock::Reasoning {
                    text: string(native.get("thinking").unwrap_or(&Value::Null))?,
                },
                ReplayBlock {
                    kind: "reasoning".into(),
                    signature,
                },
            )
        }
        Some("tool_use") => {
            let id = string(native.get("id").unwrap_or(&Value::Null))?;
            let name = string(native.get("name").unwrap_or(&Value::Null))?;
            if id.is_empty() || name.is_empty() {
                return Err(malformed("empty tool identity"));
            }
            let input = object_or_malformed(native.get("input").unwrap_or(&Value::Null))?;
            (
                ContentBlock::ToolCall {
                    id,
                    name,
                    arguments: serde_json::to_string(&input).unwrap_or_else(|_| "{}".into()),
                },
                ReplayBlock::new("tool-call"),
            )
        }
        _other => {
            return Err(LlmError::new(
                format!(
                    "DeepSeek Messages does not support response block {}",
                    js_string(native.get("type"))
                ),
                "UNSUPPORTED_CONTENT",
            ));
        }
    };
    Ok(BlockState {
        index,
        content,
        replay,
        closed: false,
        json: String::new(),
    })
}

fn delta_chunk(block: &mut BlockState, raw: &Value) -> Result<Option<StreamChunk>, LlmError> {
    let delta = object_or_malformed(raw)?;
    let kind = delta.get("type").and_then(Value::as_str);
    match (kind, &mut block.content) {
        (Some("text_delta"), ContentBlock::Text { text }) => {
            let delta_text = string(delta.get("text").unwrap_or(&Value::Null))?;
            text.push_str(&delta_text);
            Ok(Some(StreamChunk::TextDelta {
                index: block.index,
                text: delta_text,
            }))
        }
        (Some("thinking_delta"), ContentBlock::Reasoning { text }) => {
            let delta_text = string(delta.get("thinking").unwrap_or(&Value::Null))?;
            text.push_str(&delta_text);
            Ok(Some(StreamChunk::ReasoningDelta {
                index: block.index,
                text: delta_text,
            }))
        }
        (Some("signature_delta"), ContentBlock::Reasoning { .. }) => {
            let signature = string(delta.get("signature").unwrap_or(&Value::Null))?;
            block
                .replay
                .signature
                .get_or_insert_with(String::new)
                .push_str(&signature);
            Ok(None)
        }
        (Some("input_json_delta"), ContentBlock::ToolCall { id, .. }) => {
            let arguments_delta = string(delta.get("partial_json").unwrap_or(&Value::Null))?;
            block.json.push_str(&arguments_delta);
            Ok(Some(StreamChunk::ToolCallDelta {
                index: block.index,
                id: id.clone(),
                name: None,
                arguments_delta,
            }))
        }
        (_kind, content) => Err(malformed(format!(
            "unsupported delta {} for {}",
            js_string(delta.get("type")),
            content.block_type()
        ))),
    }
}

/// Build the failure for a `refusal` stop, keeping the provider's explanation.
fn refusal(details: Option<&Value>) -> LlmError {
    let explanation = details
        .and_then(Value::as_object)
        .and_then(|fields| fields.get("explanation"))
        .and_then(Value::as_str)
        .filter(|explanation| !explanation.is_empty());
    LlmError::new(
        format!(
            "DeepSeek refused to answer under its content safety review{}",
            explanation
                .map(|text| format!(": {text}"))
                .unwrap_or_default()
        ),
        "CONTENT_REFUSED",
    )
}

fn stop_reason(raw: &Value) -> Result<FinishReason, LlmError> {
    match raw.as_str() {
        Some("end_turn" | "stop_sequence") => Ok(FinishReason::Stop),
        Some("tool_use") => Ok(FinishReason::ToolCalls),
        Some("max_tokens") => Ok(FinishReason::MaxTokens),
        _ => Err(malformed(format!(
            "unsupported stop reason {}",
            js_string(Some(raw))
        ))),
    }
}

pub struct TranslationOutput {
    pub chunks: Vec<StreamChunk>,
    /// Error thrown after `chunks` are yielded, used for billed refusals.
    pub trailing_error: Option<LlmError>,
    pub finished: bool,
}

impl TranslationOutput {
    fn chunks(chunks: Vec<StreamChunk>) -> Self {
        Self {
            chunks,
            trailing_error: None,
            finished: false,
        }
    }
}

/// Stateful exact Messages event translator.
#[derive(Default)]
pub struct DeepSeekMessagesTranslator {
    model: String,
    blocks: HashMap<usize, BlockState>,
    order: Vec<usize>,
    usage: TokenUsage,
    started: bool,
    reason: Option<FinishReason>,
    refusal: Option<LlmError>,
    finished: bool,
}

impl DeepSeekMessagesTranslator {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            ..Self::default()
        }
    }

    fn block_mut(&mut self, wire: usize) -> Result<&mut BlockState, LlmError> {
        match self.blocks.get_mut(&wire) {
            Some(block) if !block.closed => Ok(block),
            _ => Err(malformed("delta/stop without an open block")),
        }
    }

    /// Push one decoded event. Unknown envelope event types are ignored exactly
    /// as Anthropic forward-compatible events are.
    pub fn push(&mut self, raw: &Value) -> Result<TranslationOutput, LlmError> {
        let event = object_or_malformed(raw)?;
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "message_start" {
            if self.started {
                return Err(malformed("duplicate message_start"));
            }
            let message = object_or_malformed(event.get("message").unwrap_or(&Value::Null))?;
            update_usage(
                &mut self.usage,
                message.get("usage").unwrap_or(&Value::Null),
            )?;
            self.started = true;
            return Ok(TranslationOutput::chunks(vec![]));
        }
        if !matches!(
            kind,
            "content_block_start"
                | "content_block_delta"
                | "content_block_stop"
                | "message_delta"
                | "message_stop"
        ) {
            return Ok(TranslationOutput::chunks(vec![]));
        }
        if !self.started {
            return Err(malformed("event precedes message_start"));
        }
        match kind {
            "content_block_start" => {
                let wire_index = index_of(&event)?;
                if self.blocks.contains_key(&wire_index) || self.reason.is_some() {
                    return Err(malformed(
                        "block starts after settlement or repeats an index",
                    ));
                }
                let block = start_block(&event, self.order.len())?;
                let canonical = block.index;
                let mut chunks = vec![StreamChunk::BlockStart {
                    index: canonical,
                    block_type: block.content.block_type().into(),
                }];
                match &block.content {
                    ContentBlock::Text { text } if !text.is_empty() => {
                        chunks.push(StreamChunk::TextDelta {
                            index: canonical,
                            text: text.clone(),
                        });
                    }
                    ContentBlock::Reasoning { text } if !text.is_empty() => {
                        chunks.push(StreamChunk::ReasoningDelta {
                            index: canonical,
                            text: text.clone(),
                        });
                    }
                    ContentBlock::ToolCall { id, name, .. } => {
                        chunks.push(StreamChunk::ToolCallDelta {
                            index: canonical,
                            id: id.clone(),
                            name: Some(name.clone()),
                            arguments_delta: String::new(),
                        });
                    }
                    _ => {}
                }
                self.order.push(wire_index);
                self.blocks.insert(wire_index, block);
                Ok(TranslationOutput::chunks(chunks))
            }
            "content_block_delta" => {
                let wire_index = index_of(&event)?;
                let block = self.block_mut(wire_index)?;
                let chunk = delta_chunk(block, event.get("delta").unwrap_or(&Value::Null))?;
                Ok(TranslationOutput::chunks(chunk.into_iter().collect()))
            }
            "content_block_stop" => {
                let wire_index = index_of(&event)?;
                let block = self.block_mut(wire_index)?;
                block.closed = true;
                if let ContentBlock::ToolCall { arguments, .. } = &mut block.content {
                    if !block.json.is_empty() {
                        *arguments = block.json.clone();
                    }
                }
                Ok(TranslationOutput::chunks(vec![StreamChunk::BlockEnd {
                    index: block.index,
                    block: block.content.clone(),
                }]))
            }
            "message_delta" => {
                let delta = object_or_malformed(event.get("delta").unwrap_or(&Value::Null))?;
                if delta.get("stop_reason").and_then(Value::as_str) == Some("refusal") {
                    self.refusal = Some(refusal(delta.get("stop_details")));
                } else if let Some(raw) = delta.get("stop_reason").filter(|value| !value.is_null())
                {
                    self.reason = Some(stop_reason(raw)?);
                }
                if let Some(usage) = event.get("usage") {
                    update_usage(&mut self.usage, usage)?;
                }
                Ok(TranslationOutput::chunks(vec![]))
            }
            "message_stop" => {
                self.usage.total_tokens = Some(self.usage.accounted_total());
                if let Some(error) = &self.refusal {
                    return Ok(TranslationOutput {
                        chunks: vec![StreamChunk::Usage { usage: self.usage }],
                        trailing_error: Some(error.clone()),
                        finished: true,
                    });
                }
                if self.reason.is_none() || self.blocks.values().any(|block| !block.closed) {
                    return Err(malformed(
                        "message_stop without settled blocks and stop reason",
                    ));
                }
                let reason = self.reason.clone().expect("validated above");
                if self.blocks.is_empty() && reason.kind() == "stop" {
                    return Err(LlmError::new(
                        "DeepSeek Messages returned no content",
                        "EMPTY_RESPONSE",
                    ));
                }
                if reason.kind() != "max-tokens" {
                    for wire in &self.order {
                        let block = self.blocks.get(wire).expect("order and map are aligned");
                        if let ContentBlock::ToolCall { arguments, .. } = &block.content {
                            match serde_json::from_str::<Value>(arguments) {
                                Err(_) => return Err(malformed("tool input is invalid JSON")),
                                Ok(value) => {
                                    object_or_malformed(&value)?;
                                }
                            }
                        }
                    }
                }
                let replay_blocks: Vec<_> = self
                    .order
                    .iter()
                    .map(|wire| {
                        self.blocks
                            .get(wire)
                            .expect("order and map are aligned")
                            .replay
                            .clone()
                    })
                    .collect();
                self.finished = true;
                Ok(TranslationOutput {
                    chunks: vec![
                        StreamChunk::Usage { usage: self.usage },
                        StreamChunk::Finish {
                            reason,
                            replay_state: Some(replay_state(&self.model, &replay_blocks)),
                        },
                    ],
                    trailing_error: None,
                    finished: true,
                })
            }
            _ => unreachable!(),
        }
    }

    pub fn finish_input(&self) -> Result<(), LlmError> {
        if self.finished {
            Ok(())
        } else {
            Err(LlmError::new(
                "DeepSeek Messages stream ended before message_stop",
                "STREAM_CLOSED",
            ))
        }
    }
}

/// Translate decoded SSE data into the Harness stream protocol.
/// Each item is either one stream chunk or the error thrown at that position.
pub fn translate_events<S>(
    events: S,
    model: String,
) -> impl Stream<Item = Result<StreamChunk, LlmError>>
where
    S: Stream<Item = Result<Value, LlmError>>,
{
    async_stream::stream! {
        use futures::StreamExt;
        let mut events = std::pin::pin!(events);
        let mut translator = DeepSeekMessagesTranslator::new(model);
        let mut done = false;
        while let Some(event) = events.next().await {
            if done { break; }
            let event = match event {
                Ok(event) => event,
                Err(error) => {
                    yield Err(error);
                    done = true;
                    continue;
                }
            };
            match translator.push(&event) {
                Ok(output) => {
                    for chunk in output.chunks {
                        yield Ok(chunk);
                    }
                    if let Some(error) = output.trailing_error {
                        yield Err(error);
                        done = true;
                    } else if output.finished {
                        // Replace the placeholder finish with exact model replay metadata.
                        done = true;
                    }
                }
                Err(error) => {
                    yield Err(error);
                    done = true;
                }
            }
        }
        if !done {
            if let Err(error) = translator.finish_input() {
                yield Err(error);
            }
        }
    }
}

/// Translate a model-named sequence exactly. This wrapper exists because Rust
/// cannot mutate an already-yielded value; it is the integration-facing exact
/// stream implementation.
pub fn translate_events_for_model<S>(
    events: S,
    model: String,
) -> impl Stream<Item = Result<StreamChunk, LlmError>>
where
    S: Stream<Item = Result<Value, LlmError>>,
{
    async_stream::stream! {
        use futures::StreamExt;
        let mut events = std::pin::pin!(events);
        let mut translator = ModelTranslator::new(model);
        while let Some(event) = events.next().await {
            let event = match event {
                Ok(event) => event,
                Err(error) => {
                    yield Err(error);
                    return;
                }
            };
            match translator.push(&event) {
                Ok(output) => {
                    for chunk in output.chunks {
                        yield Ok(chunk);
                    }
                    if let Some(error) = output.trailing_error {
                        yield Err(error);
                        return;
                    }
                    if output.finished { return; }
                }
                Err(error) => {
                    yield Err(error);
                    return;
                }
            }
        }
        if let Err(error) = translator.inner.finish_input() {
            yield Err(error);
        }
    }
}

struct ModelTranslator {
    inner: DeepSeekMessagesTranslator,
    model: String,
}

impl ModelTranslator {
    fn new(model: String) -> Self {
        Self {
            inner: DeepSeekMessagesTranslator::default(),
            model,
        }
    }

    fn push(&mut self, raw: &Value) -> Result<TranslationOutput, LlmError> {
        let mut output = self.inner.push(raw)?;
        if output.finished && output.trailing_error.is_none() {
            for chunk in &mut output.chunks {
                if let StreamChunk::Finish { replay_state, .. } = chunk {
                    let blocks: Vec<_> = self
                        .inner
                        .order
                        .iter()
                        .map(|wire| {
                            self.inner
                                .blocks
                                .get(wire)
                                .expect("order and map are aligned")
                                .replay
                                .clone()
                        })
                        .collect();
                    *replay_state = Some(super::replay::replay_state(&self.model, &blocks));
                }
            }
        }
        Ok(output)
    }
}

#[allow(dead_code)]
fn failure(_: LlmFailure) {}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use futures::StreamExt;
    use serde_json::json;

    #[tokio::test]
    async fn translates_ordered_blocks_usage_and_replay() {
        let events = vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":2}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hi"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"c1","name":"tool","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"x\":1}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":3}}),
            json!({"type":"message_stop"}),
        ];
        let chunks: Vec<_> = translate_events(
            futures::stream::iter(events.into_iter().map(Ok)),
            "m".to_owned(),
        )
        .collect()
        .await;
        assert!(
            chunks.iter().all(Result::is_ok),
            "unexpected errors: {chunks:?}"
        );
        let chunks: Vec<_> = chunks.into_iter().map(Result::unwrap).collect();
        assert_eq!(chunks[0].chunk_type(), "block-start");
        assert!(matches!(&chunks[1], StreamChunk::TextDelta { text, .. } if text == "hi"));
        let finish = chunks.last().expect("finish chunk");
        let StreamChunk::Finish {
            reason,
            replay_state,
        } = finish
        else {
            panic!("last chunk is not finish")
        };
        assert_eq!(reason, &FinishReason::ToolCalls);
        let state = replay_state.as_ref().expect("replay state");
        assert_eq!(state.response["model"], json!("m"));
        assert_eq!(state.blocks.as_ref().unwrap().len(), 2);
        let usage = chunks
            .iter()
            .find_map(|chunk| match chunk {
                StreamChunk::Usage { usage } => Some(usage),
                _ => None,
            })
            .expect("usage");
        assert_eq!(usage.input_tokens, 2);
        assert_eq!(usage.output_tokens, 3);
        assert_eq!(usage.total_tokens, Some(5));
    }

    #[tokio::test]
    async fn reports_stream_closed_after_partial_response() {
        let events = vec![json!({"type":"message_start","message":{"usage":{"input_tokens":1}}})];
        let chunks: Vec<_> = translate_events(
            futures::stream::iter(events.into_iter().map(Ok)),
            "m".to_owned(),
        )
        .collect()
        .await;
        assert_eq!(chunks.len(), 1);
        let error = chunks[0].as_ref().unwrap_err();
        assert_eq!(error.failure.code, "STREAM_CLOSED");
        assert_eq!(
            error.failure.message,
            "DeepSeek Messages stream ended before message_stop"
        );
    }
}
