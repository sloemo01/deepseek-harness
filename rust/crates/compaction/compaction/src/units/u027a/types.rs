//! Compaction result and durable `compaction/*` event payload vocabulary.

use dsh_core::ids::SessionSeq;
use dsh_llm_llm::units::u085a::{ContentBlock, TokenUsage};
use serde::{Deserialize, Serialize};

use super::brand::{CommandId, CompactionId};

/// Why automatic policy is asking a backend to consider compaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompactionTrigger {
    Pressure,
    ContextOverflow,
}

/// Inclusive surface-position span shadowed by one replacement.
///
/// `start` and `end` are the first and last surface nodes in surface order, not
/// a numeric sequence interval; after replacement, `start` can be numerically
/// greater than `end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowedRange {
    pub start: SessionSeq,
    pub end: SessionSeq,
}

/// Payload of the log-only `compaction/start` lock marker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionStart {
    pub compaction_id: CompactionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_command_id: Option<CommandId>,
    /// Owner turn number, or JSON `null` for a standalone manual transaction.
    pub turn: Option<u64>,
}

/// Payload of the log-only `compaction/end` lock-release marker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionEnd {
    pub compaction_id: CompactionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_command_id: Option<CommandId>,
    pub turn: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Completed summary, its inputs, and its model-call facts.
///
/// The TypeScript payload is a union: an LLM-stream summary requires complete
/// `rawOutput` and `llmStreamCall: true`; an unmarked summary may carry
/// optional `rawOutput` and must not carry `llmStreamCall`. Construction and
/// deserialization both enforce that union, while serialization preserves the
/// exact field names and omission semantics.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSummary {
    pub compaction_id: CompactionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_command_id: Option<CommandId>,
    pub summary: Vec<ContentBlock>,
    pub shadowed_range: ShadowedRange,
    pub shadowed_seqs: Vec<SessionSeq>,
    pub shadowed_token_count: u64,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Vec<ContentBlock>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_stream_call: Option<bool>,
}

impl CompactionSummary {
    /// Construct a summary known to identify exactly one `llm.stream` call.
    #[allow(clippy::too_many_arguments)]
    pub fn llm_stream(
        compaction_id: CompactionId,
        source_command_id: Option<CommandId>,
        summary: Vec<ContentBlock>,
        shadowed_range: ShadowedRange,
        shadowed_seqs: Vec<SessionSeq>,
        shadowed_token_count: u64,
        provider: impl Into<String>,
        model: impl Into<String>,
        max_tokens: Option<u64>,
        usage: Option<TokenUsage>,
        raw_output: Vec<ContentBlock>,
    ) -> Self {
        Self {
            compaction_id,
            source_command_id,
            summary,
            shadowed_range,
            shadowed_seqs,
            shadowed_token_count,
            provider: provider.into(),
            model: model.into(),
            max_tokens,
            usage,
            raw_output: Some(raw_output),
            llm_stream_call: Some(true),
        }
    }

    /// Construct an unmarked template, remote, or otherwise non-LLM-seam summary.
    #[allow(clippy::too_many_arguments)]
    pub fn unmarked(
        compaction_id: CompactionId,
        source_command_id: Option<CommandId>,
        summary: Vec<ContentBlock>,
        shadowed_range: ShadowedRange,
        shadowed_seqs: Vec<SessionSeq>,
        shadowed_token_count: u64,
        provider: impl Into<String>,
        model: impl Into<String>,
        max_tokens: Option<u64>,
        usage: Option<TokenUsage>,
        raw_output: Option<Vec<ContentBlock>>,
    ) -> Self {
        Self {
            compaction_id,
            source_command_id,
            summary,
            shadowed_range,
            shadowed_seqs,
            shadowed_token_count,
            provider: provider.into(),
            model: model.into(),
            max_tokens,
            usage,
            raw_output,
            llm_stream_call: None,
        }
    }

    fn validate_union(&self) -> Result<(), String> {
        match (self.llm_stream_call, self.raw_output.is_some()) {
            (Some(true), true) | (None, _) => Ok(()),
            (Some(true), false) => {
                Err("compaction/summary with llmStreamCall true requires rawOutput".to_owned())
            }
            (Some(false), _) => {
                Err("compaction/summary llmStreamCall must be true when present".to_owned())
            }
        }
    }
}

impl<'de> Deserialize<'de> for CompactionSummary {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Repr {
            compaction_id: CompactionId,
            #[serde(default)]
            source_command_id: Option<CommandId>,
            summary: Vec<ContentBlock>,
            shadowed_range: ShadowedRange,
            shadowed_seqs: Vec<SessionSeq>,
            shadowed_token_count: u64,
            provider: String,
            model: String,
            #[serde(default)]
            max_tokens: Option<u64>,
            #[serde(default)]
            usage: Option<TokenUsage>,
            #[serde(default)]
            raw_output: Option<Vec<ContentBlock>>,
            #[serde(default)]
            llm_stream_call: Option<bool>,
        }

        let repr = Repr::deserialize(deserializer)?;
        let value = Self {
            compaction_id: repr.compaction_id,
            source_command_id: repr.source_command_id,
            summary: repr.summary,
            shadowed_range: repr.shadowed_range,
            shadowed_seqs: repr.shadowed_seqs,
            shadowed_token_count: repr.shadowed_token_count,
            provider: repr.provider,
            model: repr.model,
            max_tokens: repr.max_tokens,
            usage: repr.usage,
            raw_output: repr.raw_output,
            llm_stream_call: repr.llm_stream_call,
        };
        value.validate_union().map_err(serde::de::Error::custom)?;
        Ok(value)
    }
}

/// Shadow price of one model-free prune replacement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionPrune {
    pub shadowed_range: ShadowedRange,
    pub shadowed_seqs: Vec<SessionSeq>,
    pub shadowed_token_count: u64,
}

/// Result of a successful compaction operation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionResult {
    pub compaction_id: CompactionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_command_id: Option<CommandId>,
    pub start_seq: SessionSeq,
    pub summary_seq: SessionSeq,
    pub end_seq: SessionSeq,
    pub summary: Vec<ContentBlock>,
    pub shadowed_range: ShadowedRange,
    pub shadowed_seqs: Vec<SessionSeq>,
    pub shadowed_token_count: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seq(value: u64) -> SessionSeq {
        SessionSeq::try_from(value).unwrap()
    }

    #[test]
    fn summary_union_wire_shape_is_enforced() {
        let summary = CompactionSummary::llm_stream(
            CompactionId::from("c"),
            None,
            vec![ContentBlock::Text {
                text: "summary".into(),
            }],
            ShadowedRange {
                start: seq(1),
                end: seq(2),
            },
            vec![seq(1), seq(2)],
            42,
            "deepseek",
            "deepseek-chat",
            None,
            None,
            vec![ContentBlock::Text { text: "raw".into() }],
        );
        let value = serde_json::to_value(&summary).unwrap();
        assert_eq!(value["llmStreamCall"], true);
        assert!(value.get("sourceCommandId").is_none());
        let roundtrip: CompactionSummary = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, summary);

        let mut invalid = serde_json::to_value(&summary).unwrap();
        invalid["llmStreamCall"] = serde_json::json!(false);
        assert!(serde_json::from_value::<CompactionSummary>(invalid).is_err());
    }

    #[test]
    fn start_turn_serializes_null_for_standalone_manual_compaction() {
        let start = CompactionStart {
            compaction_id: CompactionId::from("c"),
            source_command_id: Some(CommandId::from("cmd")),
            turn: None,
        };
        let value = serde_json::to_value(start).unwrap();
        assert!(value.get("turn").is_some_and(|turn| turn.is_null()));
        assert_eq!(value["sourceCommandId"], "cmd");
    }
}
