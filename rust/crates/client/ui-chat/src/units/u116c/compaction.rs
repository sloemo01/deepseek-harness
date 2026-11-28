//! Automatic compaction lifecycle and landed checkpoint Definition.

use serde_json::Value;

use crate::units::u115a::model::CompactionSummaryNode;

use super::chat_nodes::{
    ChatNode, ChatNodeData, CompactionChatData, CompactionProgress, CompactionProgressStatus,
};
use super::common::{ChatNodeOptions, chat_node, context_location};
use super::framework::{
    ConversationMatch, ConversationMatchResult, ConversationNodeContext, SessionEventLike,
    is_replacement_surface_event,
};

/// Correlation identity read from a compaction replacement checkpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactSource {
    pub compaction_id: String,
    pub source_command_id: Option<String>,
}

/// Read correlation identity from a compaction replacement checkpoint.
pub fn compact_source(event: &SessionEventLike) -> Option<CompactSource> {
    if event.event_type != "user/message" || !is_replacement_surface_event(event) {
        return None;
    }
    let source = event.data.get("source")?;
    if source.get("kind").and_then(Value::as_str) != Some("compact-checkpoint") {
        return None;
    }
    let compaction_id = source
        .get("compactionId")
        .and_then(Value::as_str)?
        .to_owned();
    let source_command_id = source
        .get("sourceCommandId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some(CompactSource {
        compaction_id,
        source_command_id,
    })
}

fn valid_count(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

/// Build the visible summary marker from optional lifecycle evidence.
pub fn compact_summary(
    summary: Option<&ConversationMatch>,
    checkpoint: &ConversationMatch,
) -> CompactionSummaryNode {
    let mut shadowed_item_count = None;
    let mut shadowed_token_count = None;
    if let Some(summary) = summary
        && summary.event.event_type == "compaction/summary"
    {
        let data = &summary.event.data;
        shadowed_item_count = data
            .get("shadowedSeqs")
            .and_then(Value::as_array)
            .filter(|seqs| seqs.iter().all(|seq| seq.as_u64().is_some()))
            .map(|seqs| seqs.len() as u64);
        shadowed_token_count = valid_count(data.get("shadowedTokenCount"));
    }
    CompactionSummaryNode {
        seq: checkpoint.event.seq,
        time: checkpoint.event.time,
        summary_event_seq: summary.map(|summary| summary.event.seq),
        shadowed_item_count,
        shadowed_token_count,
    }
}

/// State carried by the automatic compaction Definition.
#[derive(Clone, Debug, Default)]
pub struct CompactionState {
    pub ended: Option<ConversationMatch>,
    pub summary: Option<ConversationMatch>,
    pub checkpoint: Option<ConversationMatch>,
}

/// Reconstruct state when a loaded window begins after the start event.
pub fn fallback_state<State>(context: &ConversationNodeContext<State>) -> CompactionState {
    let ended = context
        .matches
        .iter()
        .find(|m| m.event.event_type == "compaction/end")
        .cloned();
    let summary = context
        .matches
        .iter()
        .find(|m| m.event.event_type == "compaction/summary")
        .cloned();
    let checkpoint = context
        .matches
        .iter()
        .find(|m| compact_source(&m.event).is_some())
        .cloned();
    CompactionState {
        ended,
        summary,
        checkpoint,
    }
}

/// Fold shared compaction evidence into the automatic-compaction state.
pub fn update_compaction_state(
    state: &CompactionState,
    match_: &ConversationMatch,
) -> CompactionState {
    if match_.event.event_type == "compaction/summary" {
        return CompactionState {
            summary: Some(match_.clone()),
            ..state.clone()
        };
    }
    if compact_source(&match_.event).is_some() {
        return CompactionState {
            checkpoint: Some(match_.clone()),
            ..state.clone()
        };
    }
    state.clone()
}

/// Automatic compaction lifecycle Definition behavior.
#[derive(Clone, Copy, Debug, Default)]
pub struct CompactionDefinition;

impl CompactionDefinition {
    pub const KIND: &'static str = "compaction";

    pub fn match_event(event: &SessionEventLike) -> Option<ConversationMatchResult> {
        if let Some(checkpoint) = compact_source(event)
            && checkpoint.source_command_id.is_none()
        {
            return Some(ConversationMatchResult::update(checkpoint.compaction_id));
        }
        if matches!(
            event.event_type.as_str(),
            "compaction/start" | "compaction/summary" | "compaction/end"
        ) {
            if event.data.get("sourceCommandId").is_some() {
                return None;
            }
            let compaction_id = event.data_str("compactionId")?;
            if compaction_id.is_empty() {
                return None;
            }
            return Some(if event.event_type == "compaction/start" {
                ConversationMatchResult::start(compaction_id)
            } else {
                ConversationMatchResult::update(compaction_id)
            });
        }
        None
    }

    pub fn start() -> CompactionState {
        CompactionState::default()
    }

    pub fn update(
        context: &ConversationNodeContext<CompactionState>,
        match_: &ConversationMatch,
    ) -> CompactionState {
        let state = context.state.clone().unwrap_or_default();
        if match_.event.event_type == "compaction/end" {
            CompactionState {
                ended: Some(match_.clone()),
                ..state
            }
        } else {
            update_compaction_state(&state, match_)
        }
    }

    pub fn build_view_node(context: &ConversationNodeContext<CompactionState>) -> Option<ChatNode> {
        let state = context
            .state
            .clone()
            .unwrap_or_else(|| fallback_state(context));
        let Some(checkpoint) = state.checkpoint.as_ref() else {
            let anchor = context.start.as_ref().or(state.ended.as_ref())?;
            let location = context_location(context);
            let closed = location
                .turn()
                .is_some_and(|turn| turn.status == super::framework::LocationStatus::Closed);
            let progress = if let Some(ended) = state.ended.as_ref().map(|m| &m.event)
                && ended.event_type == "compaction/end"
            {
                CompactionProgress {
                    status: CompactionProgressStatus::Ended,
                    error: ended
                        .data
                        .get("error")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }
            } else {
                CompactionProgress {
                    status: if closed {
                        CompactionProgressStatus::Interrupted
                    } else {
                        CompactionProgressStatus::Running
                    },
                    error: None,
                }
            };
            return Some(chat_node(
                context,
                anchor.event.seq as f64,
                ChatNodeData::Compaction(CompactionChatData::Progress(progress)),
                ChatNodeOptions::new(),
            ));
        };
        let marker = compact_summary(state.summary.as_ref(), checkpoint);
        let seq = marker.seq as f64;
        Some(chat_node(
            context,
            seq,
            ChatNodeData::Compaction(CompactionChatData::Summary(marker)),
            ChatNodeOptions::new(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u116c::framework::{ConversationRole, SurfaceOp};
    use serde_json::json;

    #[test]
    fn compaction_checkpoint_requires_replacement_surface_and_source() {
        let event = SessionEventLike::surface(
            "user/message",
            9,
            10,
            json!({"source":{"kind":"compact-checkpoint","compactionId":"c1"}}),
            SurfaceOp::Replace {
                start_seq: 1,
                end_seq: 2,
            },
        );
        assert_eq!(
            compact_source(&event),
            Some(CompactSource {
                compaction_id: "c1".into(),
                source_command_id: None,
            })
        );
    }

    #[test]
    fn manual_compaction_checkpoint_is_not_automatic_match() {
        let event = SessionEventLike::surface(
            "user/message",
            9,
            10,
            json!({"source":{"kind":"compact-checkpoint","compactionId":"c1","sourceCommandId":"cmd"}}),
            SurfaceOp::Replace {
                start_seq: 1,
                end_seq: 2,
            },
        );
        assert_eq!(CompactionDefinition::match_event(&event), None);
    }

    #[test]
    fn malformed_shadowed_sequences_make_count_absent() {
        let summary = ConversationMatch {
            event: SessionEventLike::new(
                "compaction/summary",
                4,
                5,
                json!({"shadowedSeqs":[1,"bad"],"shadowedTokenCount":12}),
            ),
            role: ConversationRole::Update,
            location: super::super::framework::ConversationLocation::Unresolved,
        };
        let checkpoint = ConversationMatch {
            event: SessionEventLike::new("user/message", 8, 9, json!({})),
            role: ConversationRole::Update,
            location: super::super::framework::ConversationLocation::Unresolved,
        };
        let marker = compact_summary(Some(&summary), &checkpoint);
        assert_eq!(marker.shadowed_item_count, None);
        assert_eq!(marker.shadowed_token_count, Some(12));
    }
}
