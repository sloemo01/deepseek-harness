//! Default one-shot summarization, stream assembly, and durable checkpoint framing.

use std::{
    collections::BTreeMap,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures::{StreamExt, stream::BoxStream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use super::types::RouteTarget;

/// Exact provider/model pair that receives one summarization request.
pub type SummaryRoute = RouteTarget;

/// Tags wrapping the structured summary inside the landed checkpoint node.
pub const SUMMARY_OPEN_TAG: &str = "<compacted-summary>";
pub const SUMMARY_CLOSE_TAG: &str = "</compacted-summary>";

/// The summarization directive, delivered as the FINAL user message after the
/// replayed conversation rather than as a distinct summarizer system prompt.
/// Keeping the conversation's own system prompt, tools, and message prefix in
/// front of it makes the auxiliary call a genuine prefix of the last routed
/// request, so the provider's KV cache is reused instead of invalidated.
pub const COMPACTION_INSTRUCTION: &str = concat!(
    "You are now acting as a compaction engine for this AI coding assistant. Condense the conversation ABOVE into a structured checkpoint that lets another model resume the work with no loss of essential context.\n",
    "\n",
    "Output EXACTLY the Markdown structure below: keep every section, in order. Use terse bullets, not prose paragraphs. Write \"(none)\" for an empty section — never drop a section.\n",
    "\n",
    "## Primary Request and Intent\n",
    "- [the user's original and evolving goals; quote verbatim where the exact wording matters]\n",
    "\n",
    "## Key Technical Concepts\n",
    "- [technologies, frameworks, patterns, and conventions in play]\n",
    "\n",
    "## Files and Code\n",
    "- [exact path: why it matters, key changes or snippets]\n",
    "\n",
    "## Errors and Fixes\n",
    "- [error: how it was resolved, plus any related user feedback]\n",
    "\n",
    "## Pending Jobs\n",
    "- [explicitly requested work not yet completed]\n",
    "\n",
    "## Current Work\n",
    "- [precisely what was in progress at this checkpoint]\n",
    "\n",
    "## Next Step\n",
    "- [the single next action, directly in line with the most recent request, or \"(none)\"]\n",
    "\n",
    "## Critical Context\n",
    "- [decisions and their rationale, constraints, user preferences, open questions, data needed to continue]\n",
    "\n",
    "Rules:\n",
    "- Write concise English engineering prose. Preserve exact file paths, commands, error strings, identifiers, numeric values, function signatures, and syntax fragments.\n",
    "- Capture user feedback and explicit instructions faithfully, especially corrections.\n",
    "- Do NOT mention this summarization request or that the context was compacted.\n",
    "- Output only the checkpoint text: do not call any tool or take any other action.\n",
    "- If the conversation already contains a <compacted-summary> block, it is a PRIOR checkpoint. Do not copy it forward verbatim: preserve still-true facts, drop stale ones, and merge newer information into a single consolidated summary under the same structure."
);

/// Framing that makes the replacement user message established context.
pub const CHECKPOINT_PREAMBLE: &str = "This is an automatically generated checkpoint condensing an earlier span of the conversation to free up context. Treat the captured context as established background and build on it without restating it. Continue the task directly from the messages that follow, without acknowledging this checkpoint.";

/// Merge-extensible model content block.  The migration uses a transparent JSON
/// object rather than a closed Rust enum because plugins can add content block
/// variants; compaction only needs exact equality, type inspection, and text access.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContentBlock(pub Value);

impl ContentBlock {
    pub fn new(value: Value) -> Self {
        Self(value)
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self(json!({ "type": "text", "text": text.into() }))
    }

    pub fn reasoning(text: impl Into<String>) -> Self {
        Self(json!({ "type": "reasoning", "text": text.into() }))
    }

    pub fn tool_call(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Self {
        Self(json!({
            "type": "tool-call",
            "id": id.into(),
            "name": name.into(),
            "arguments": arguments.into(),
        }))
    }

    pub fn kind(&self) -> &str {
        self.0.get("type").and_then(Value::as_str).unwrap_or("")
    }

    pub fn text_value(&self) -> Option<&str> {
        self.0.get("text").and_then(Value::as_str)
    }

    pub fn is_text(&self) -> bool {
        self.kind() == "text"
    }

    pub fn is_image(&self) -> bool {
        self.kind() == "image"
    }
}

/// Durable conversation message facade used by this migration unit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Message {
    pub role: String,
    #[serde(default)]
    pub content: Vec<ContentBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Message {
    pub fn user(content: Vec<ContentBlock>) -> Self {
        Self {
            role: "user".into(),
            content,
            ..Self::default()
        }
    }

    pub fn system(content: Vec<ContentBlock>) -> Self {
        Self {
            role: "system".into(),
            content,
            ..Self::default()
        }
    }

    pub fn assistant(content: Vec<ContentBlock>) -> Self {
        Self {
            role: "assistant".into(),
            content,
            ..Self::default()
        }
    }
}

/// Provider-reported usage for one summarization request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
}

/// Cancellation token shared with the stream adapter seam.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl PartialEq for CancellationToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
            || self.is_cancelled() == other.is_cancelled()
    }
}

impl CancellationToken {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub fn throw_if_cancelled(&self) -> Result<(), HarnessError> {
        if self.is_cancelled() {
            return Err(HarnessError::cancelled("operation cancelled"));
        }
        Ok(())
    }
}

/// A single model request, fully assembled.  Tool schemas and tool-history
/// entries remain JSON because their authoritative owners are the llm/tools crates.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GenerateOptions {
    pub provider: String,
    pub model: String,
    pub messages: Vec<Message>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_history: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// Cancellation is process-local and deliberately never serialized.
    #[serde(skip)]
    pub signal: Option<CancellationToken>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Structured LLM failure used by the compaction summarization seam.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{message}")]
pub struct HarnessError {
    pub message: String,
    pub code: Option<String>,
}

impl HarnessError {
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
        }
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new(message, "CANCELLED")
    }

    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
        }
    }
}

/// Why a model response stopped.  This remains a struct because the underlying
/// contract is merge-extensible: adapters may surface provider-specific kinds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishReason {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Value>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl FinishReason {
    pub fn stop() -> Self {
        Self {
            kind: "stop".into(),
            failure: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn max_tokens() -> Self {
        Self {
            kind: "max-tokens".into(),
            failure: None,
            extra: BTreeMap::new(),
        }
    }

    pub fn failure(kind: impl Into<String>, failure: Value) -> Self {
        Self {
            kind: kind.into(),
            failure: Some(failure),
            extra: BTreeMap::new(),
        }
    }
}

impl Default for FinishReason {
    fn default() -> Self {
        Self::stop()
    }
}

/// Compact provider stream vocabulary needed by the block assembler.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum StreamChunk {
    BlockStart {
        index: usize,
        block_type: String,
    },
    TextDelta {
        index: usize,
        text: String,
    },
    ReasoningDelta {
        index: usize,
        text: String,
    },
    ToolCallDelta {
        index: usize,
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        arguments_delta: String,
    },
    BlockEnd {
        index: usize,
        block: ContentBlock,
    },
    Usage {
        usage: TokenUsage,
    },
    Finish {
        reason: FinishReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        replay_state: Option<Value>,
    },
}

#[derive(Clone, Debug)]
struct PartialBlock {
    block_type: String,
    text: String,
    tool_call_id: Option<String>,
    tool_call_name: Option<String>,
    tool_call_arguments: String,
    block: Option<ContentBlock>,
}

/// Incremental assembler for provider stream chunks.  First close wins, open
/// text/reasoning/tool-call blocks assemble from their deltas, and max-token
/// truncation drops tool calls that cannot be executed safely.
#[derive(Clone, Debug, Default)]
pub struct BlockAssembler {
    partials: BTreeMap<usize, PartialBlock>,
    order: Vec<usize>,
    usage: Option<TokenUsage>,
    finish: Option<FinishReason>,
    replay_state: Option<Value>,
}

impl BlockAssembler {
    pub fn push(&mut self, chunk: StreamChunk) {
        match chunk {
            StreamChunk::BlockStart { index, block_type } => {
                if !self.partials.contains_key(&index) {
                    self.order.push(index);
                    self.partials.insert(
                        index,
                        PartialBlock {
                            block_type,
                            text: String::new(),
                            tool_call_id: None,
                            tool_call_name: None,
                            tool_call_arguments: String::new(),
                            block: None,
                        },
                    );
                }
            }
            StreamChunk::TextDelta { index, text } => {
                let partial = self.ensure(index, "text");
                if partial.block.is_none() {
                    partial.text.push_str(&text);
                }
            }
            StreamChunk::ReasoningDelta { index, text } => {
                let partial = self.ensure(index, "reasoning");
                if partial.block.is_none() {
                    partial.text.push_str(&text);
                }
            }
            StreamChunk::ToolCallDelta {
                index,
                id,
                name,
                arguments_delta,
            } => {
                let partial = self.ensure(index, "tool-call");
                if partial.block.is_none() {
                    partial.tool_call_id = Some(id);
                    if let Some(name) = name {
                        partial.tool_call_name = Some(name);
                    }
                    partial.tool_call_arguments.push_str(&arguments_delta);
                }
            }
            StreamChunk::BlockEnd { index, block } => {
                let partial = self.ensure(index, block.kind());
                if partial.block.is_none() {
                    partial.block = Some(block);
                }
            }
            StreamChunk::Usage { usage } => self.usage = Some(usage),
            StreamChunk::Finish {
                reason,
                replay_state,
            } => {
                self.finish = Some(reason);
                self.replay_state = replay_state;
            }
        }
    }

    fn ensure(&mut self, index: usize, block_type: &str) -> &mut PartialBlock {
        if !self.partials.contains_key(&index) {
            self.order.push(index);
            self.partials.insert(
                index,
                PartialBlock {
                    block_type: block_type.to_owned(),
                    text: String::new(),
                    tool_call_id: None,
                    tool_call_name: None,
                    tool_call_arguments: String::new(),
                    block: None,
                },
            );
        }
        self.partials.get_mut(&index).expect("inserted partial")
    }

    fn assemble(partial: &PartialBlock, index: usize) -> Result<ContentBlock, HarnessError> {
        if let Some(block) = &partial.block {
            return Ok(block.clone());
        }
        match partial.block_type.as_str() {
            "text" => Ok(ContentBlock::text(partial.text.clone())),
            "reasoning" => Ok(ContentBlock::reasoning(partial.text.clone())),
            "tool-call" => Ok(ContentBlock::tool_call(
                partial
                    .tool_call_id
                    .clone()
                    .unwrap_or_else(|| format!("call-{index}")),
                partial.tool_call_name.clone().unwrap_or_default(),
                partial.tool_call_arguments.clone(),
            )),
            other => Err(HarnessError::plain(format!(
                "cannot assemble incomplete block of type \"{other}\""
            ))),
        }
    }

    /// Assemble all blocks seen so far, in stream order.
    pub fn blocks(&self) -> Result<Vec<ContentBlock>, HarnessError> {
        let mut all = Vec::with_capacity(self.order.len());
        for index in &self.order {
            let partial = self.partials.get(index).ok_or_else(|| {
                HarnessError::plain(format!(
                    "BlockAssembler invariant violated: no partial for index {index}"
                ))
            })?;
            all.push(Self::assemble(partial, *index)?);
        }
        if self.finish_reason().is_max_tokens() {
            all.retain(|block| block.kind() != "tool-call");
        }
        Ok(all)
    }

    pub fn usage(&self) -> Option<TokenUsage> {
        self.usage
    }

    /// Finish reason from the `finish` chunk; `stop` when the stream ended without one.
    pub fn finish_reason(&self) -> FinishReason {
        self.finish.clone().unwrap_or_else(FinishReason::stop)
    }

    pub fn replay_state(&self) -> Option<&Value> {
        self.replay_state.as_ref()
    }
}

impl FinishReason {
    pub fn is_max_tokens(&self) -> bool {
        self.kind == "max-tokens"
    }
}

/// The replayed conversation surface the summarizer condenses.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SummarizationInput {
    /// The conversation's tool schemas, reused for prefix-cache alignment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    /// The derived system head, when present, followed by the shadowed region in surface order.
    pub messages: Vec<Message>,
}

/// Safe summary content plus the exact auxiliary call envelope recorded with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryResult {
    pub summary: Vec<ContentBlock>,
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// Provider-reported usage for this summarization request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    /// Complete provider output before the text-only summary projection.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Vec<ContentBlock>>,
    /// Identifies exactly one call through this context's LLM seam.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm_stream_call: Option<bool>,
}

/// Narrow LLM streaming seam consumed by this unit.  The owning llm crate adapts
/// provider implementations to this exact chunk vocabulary; returning a stream
/// preserves incremental consumption and cancellation behavior.
pub trait LlmStreamProvider: Send + Sync {
    fn stream(&self, options: GenerateOptions) -> BoxStream<'static, StreamChunk>;
}

/// Run the default cache-reusing summarization call: replay the conversation
/// prefix, then append the compaction instruction as the final user message so
/// the provider's warm prefix cache is reused.
pub async fn summarize_with_llm(
    llm: &dyn LlmStreamProvider,
    summarization_provider: &str,
    summarization_model: &str,
    max_tokens: u64,
    input: &SummarizationInput,
    tool_history: Option<Value>,
    session_id: Option<String>,
    conversation: Option<&SummaryRoute>,
    signal: Option<CancellationToken>,
) -> Result<SummaryResult, HarnessError> {
    let configured = if summarization_provider.is_empty() {
        None
    } else {
        Some(SummaryRoute {
            provider: summarization_provider.to_owned(),
            model: summarization_model.to_owned(),
        })
    };
    let target = configured.or_else(|| conversation.cloned()).ok_or_else(|| {
        HarnessError::plain(
            "no provider/model available for summarization: set both BasicCompactionConfig summarization fields, route one request, or set both AgentOptions fields",
        )
    })?;

    if let Some(signal) = &signal {
        signal.throw_if_cancelled()?;
    }

    let mut messages = input.messages.clone();
    messages.push(Message::user(vec![ContentBlock::text(
        COMPACTION_INSTRUCTION,
    )]));
    let options = GenerateOptions {
        provider: target.provider.clone(),
        model: target.model.clone(),
        messages,
        tools: input.tools.clone(),
        tool_history,
        max_tokens: Some(max_tokens),
        session_id,
        purpose: Some("compaction".into()),
        signal: signal.clone(),
        ..GenerateOptions::default()
    };
    let mut stream = llm.stream(options.clone());
    let mut assembler = BlockAssembler::default();
    while let Some(chunk) = stream.next().await {
        if let Some(signal) = &signal {
            signal.throw_if_cancelled()?;
        }
        assembler.push(chunk);
    }
    if let Some(error) = finish_error(&assembler.finish_reason()) {
        return Err(error);
    }

    let raw_output = assembler.blocks()?;
    let summary = summary_text(&raw_output)?;
    if !summary.iter().any(|block| {
        block
            .text_value()
            .is_some_and(|text| !text.trim().is_empty())
    }) {
        return Err(HarnessError::plain(
            "summarization produced no text summary content",
        ));
    }
    Ok(SummaryResult {
        summary,
        raw_output: Some(raw_output),
        llm_stream_call: Some(true),
        provider: options.provider,
        model: options.model,
        max_tokens: Some(max_tokens),
        usage: assembler.usage(),
    })
}

/// Wrap raw summary blocks in the durable checkpoint framing.
pub fn frame_summary(summary: &[ContentBlock]) -> Vec<ContentBlock> {
    let mut framed = Vec::with_capacity(summary.len() + 2);
    framed.push(ContentBlock::text(format!(
        "{CHECKPOINT_PREAMBLE}\n\n{SUMMARY_OPEN_TAG}"
    )));
    framed.extend(summary.iter().cloned());
    framed.push(ContentBlock::text(SUMMARY_CLOSE_TAG));
    framed
}

/// Map a terminal summarization finish to its fail-closed error.
fn finish_error(finish: &FinishReason) -> Option<HarnessError> {
    match finish.kind.as_str() {
        "error" | "aborted" => {
            let failure = finish.failure.as_ref();
            let message = failure
                .and_then(|failure| failure.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("summarization stream failed");
            let code = failure
                .and_then(|failure| failure.get("code"))
                .and_then(Value::as_str);
            Some(HarnessError {
                message: message.to_owned(),
                code: code.map(str::to_owned),
            })
        }
        "max-tokens" => Some(HarnessError::new(
            "summarization truncated at the token cap (incomplete checkpoint)",
            "MAX_TOKENS",
        )),
        _ => None,
    }
}

/// Reject visual output and keep only text before synthesizing a user message.
pub fn summary_text(blocks: &[ContentBlock]) -> Result<Vec<ContentBlock>, HarnessError> {
    if blocks.iter().any(ContentBlock::is_image) {
        return Err(HarnessError::new(
            "compaction summary cannot contain image output",
            "UNSUPPORTED_CONTENT",
        ));
    }
    Ok(blocks
        .iter()
        .filter(|block| block.is_text())
        .cloned()
        .collect())
}

impl fmt::Display for ContentBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembler_concatenates_stream_order() {
        let mut assembler = BlockAssembler::default();
        assembler.push(StreamChunk::BlockStart {
            index: 2,
            block_type: "text".into(),
        });
        assembler.push(StreamChunk::TextDelta {
            index: 2,
            text: "a".into(),
        });
        assembler.push(StreamChunk::TextDelta {
            index: 2,
            text: "b".into(),
        });
        assembler.push(StreamChunk::BlockStart {
            index: 1,
            block_type: "text".into(),
        });
        assembler.push(StreamChunk::TextDelta {
            index: 1,
            text: "c".into(),
        });
        let blocks = assembler.blocks().unwrap();
        assert_eq!(blocks[0].text_value(), Some("ab"));
        assert_eq!(blocks[1].text_value(), Some("c"));
    }

    #[test]
    fn frame_is_exact_checkpoint_shape() {
        let framed = frame_summary(&[ContentBlock::text("summary")]);
        assert_eq!(framed.len(), 3);
        assert!(framed[0].text_value().unwrap().ends_with(SUMMARY_OPEN_TAG));
        assert_eq!(framed[2].text_value(), Some(SUMMARY_CLOSE_TAG));
    }
}
