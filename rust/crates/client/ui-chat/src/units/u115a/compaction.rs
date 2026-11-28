//! Automatic compaction projection and preview ownership for Chat.
//!
//! The projection is toolkit-neutral and follows the checkpoint-correlated
//! conversation-node contract: automatic lifecycle events are keyed by
//! `compactionId`, committed markers sit at their replacement checkpoint, and
//! uncommitted rows expose running, interrupted, or ended progress.

use std::collections::BTreeMap;

use dsh_prelude::serde_json::Value;

pub use crate::units::u115a::compaction_preview::{
    CompactionCancellation, CompactionEventRecord, CompactionEventsFailure,
    CompactionInteractionState, CompactionPreviewAvailability, CompactionPreviewBackend,
    CompactionSessionAddress, SubagentSessionAddress, compaction_inline_summary,
    compaction_preview_key, compaction_summary_text, open_compaction_summary,
};
use crate::units::u115a::format::format_tokens;
use crate::units::u115a::locale::{t, t_with};
use dsh_ui_prelude::Locale;

/// Surface placement carried by a session event at the client boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionSurfaceOp {
    Append,
    Replace { start_seq: u64, end_seq: u64 },
}

/// Minimal durable event input needed by automatic-compaction projection.
/// Conversion from transport envelopes is explicit in the shell adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactionEventInput {
    pub event_type: String,
    pub seq: u64,
    pub time: u64,
    pub data: Value,
    pub surface_op: Option<CompactionSurfaceOp>,
}

impl CompactionEventInput {
    pub fn new(
        event_type: impl Into<String>,
        seq: u64,
        time: u64,
        data: Value,
        surface_op: Option<CompactionSurfaceOp>,
    ) -> Self {
        Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
            surface_op,
        }
    }
}

/// Progress without a committed checkpoint; terminal states never animate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutomaticCompactionProgress {
    Running,
    Interrupted,
    Ended { error: Option<String> },
}

/// One automatic compaction row projected from a possibly windowed event log.
#[derive(Clone, Debug, PartialEq)]
pub struct AutomaticCompactionRow {
    pub compaction_id: String,
    pub seq: u64,
    pub time: u64,
    pub summary_event_seq: Option<u64>,
    pub shadowed_item_count: Option<u64>,
    pub shadowed_token_count: Option<u64>,
    pub progress: Option<AutomaticCompactionProgress>,
}

impl AutomaticCompactionRow {
    pub fn landed(&self) -> bool {
        self.progress.is_none()
    }
}

#[derive(Default)]
struct CompactionTransaction {
    start: Option<CompactionEventInput>,
    summary: Option<CompactionEventInput>,
    checkpoint: Option<CompactionEventInput>,
    end: Option<CompactionEventInput>,
}

fn replacement(event: &CompactionEventInput) -> bool {
    matches!(event.surface_op, Some(CompactionSurfaceOp::Replace { .. }))
}

/// Read the automatic checkpoint identity from a replacement user message.
pub fn compact_checkpoint_source(event: &CompactionEventInput) -> Option<(String, Option<String>)> {
    if event.event_type != "user/message" || !replacement(event) {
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
    Some((compaction_id, source_command_id))
}

fn valid_shadowed_item_count(data: &Value) -> Option<u64> {
    data.get("shadowedSeqs")
        .and_then(Value::as_array)
        .filter(|seqs| seqs.iter().all(|seq| seq.as_u64().is_some()))
        .map(|seqs| seqs.len() as u64)
}

fn automatic_lifecycle_event(event: &CompactionEventInput) -> Option<String> {
    if !matches!(
        event.event_type.as_str(),
        "compaction/start" | "compaction/summary" | "compaction/end"
    ) || event.data.get("sourceCommandId").is_some()
    {
        return None;
    }
    event
        .data
        .get("compactionId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn turn_closed(events: &[CompactionEventInput], turn: Option<u64>, after_seq: u64) -> bool {
    let Some(turn) = turn else {
        return false;
    };
    events.iter().any(|event| {
        event.event_type == "turn/end"
            && event.seq >= after_seq
            && event.data.get("turn").and_then(Value::as_u64) == Some(turn)
    })
}

/// Project automatic compaction rows from the loaded contiguous event window.
/// Manual transactions (`sourceCommandId`) are deliberately absent here; the
/// command row owns their presentation. Legacy uncorrelated events are ignored.
pub fn project_automatic_compactions(
    events: &[CompactionEventInput],
) -> Vec<AutomaticCompactionRow> {
    let mut transactions = BTreeMap::<String, CompactionTransaction>::new();
    for event in events {
        if let Some(id) = automatic_lifecycle_event(event) {
            let transaction = transactions.entry(id).or_default();
            match event.event_type.as_str() {
                "compaction/start" => transaction.start = Some(event.clone()),
                "compaction/summary" => transaction.summary = Some(event.clone()),
                "compaction/end" => transaction.end = Some(event.clone()),
                _ => {}
            }
        }
        if let Some((id, None)) = compact_checkpoint_source(event) {
            transactions.entry(id).or_default().checkpoint = Some(event.clone());
        }
    }

    let mut rows = Vec::new();
    for (compaction_id, transaction) in transactions {
        if let Some(checkpoint) = transaction.checkpoint {
            let summary_data = transaction.summary.as_ref().map(|event| &event.data);
            rows.push(AutomaticCompactionRow {
                compaction_id,
                seq: checkpoint.seq,
                time: checkpoint.time,
                summary_event_seq: transaction.summary.as_ref().map(|event| event.seq),
                shadowed_item_count: summary_data.and_then(valid_shadowed_item_count),
                shadowed_token_count: summary_data
                    .and_then(|data| data.get("shadowedTokenCount"))
                    .and_then(Value::as_u64),
                progress: None,
            });
            continue;
        }
        let anchor = transaction.start.as_ref().or(transaction.end.as_ref());
        let Some(anchor) = anchor else {
            continue;
        };
        let progress = if let Some(end) = transaction.end.as_ref() {
            AutomaticCompactionProgress::Ended {
                error: end
                    .data
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            }
        } else {
            let owner_turn = anchor.data.get("turn").and_then(Value::as_u64);
            if turn_closed(events, owner_turn, anchor.seq) {
                AutomaticCompactionProgress::Interrupted
            } else {
                AutomaticCompactionProgress::Running
            }
        };
        rows.push(AutomaticCompactionRow {
            compaction_id,
            seq: anchor.seq,
            time: anchor.time,
            summary_event_seq: None,
            shadowed_item_count: None,
            shadowed_token_count: None,
            progress: Some(progress),
        });
    }
    rows.sort_by_key(|row| row.seq);
    rows
}

/// Inline text for one projected automatic compaction row.
pub fn automatic_compaction_text(row: &AutomaticCompactionRow, locale: Locale) -> String {
    match &row.progress {
        None => match (row.shadowed_item_count, row.shadowed_token_count) {
            (Some(items), Some(tokens)) => t_with(
                locale,
                "message.compaction.completed",
                &[
                    ("items", items.to_string()),
                    ("tokens", format_tokens(tokens, locale)),
                ],
            ),
            _ => t(locale, "message.compaction.landed"),
        },
        Some(AutomaticCompactionProgress::Running) => t(locale, "message.compaction.running"),
        Some(AutomaticCompactionProgress::Interrupted) => t(locale, "message.taskStopped"),
        Some(AutomaticCompactionProgress::Ended { error }) => {
            error.clone().unwrap_or_else(|| t(locale, "command.done"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn event(
        seq: u64,
        kind: &str,
        data: Value,
        surface_op: Option<CompactionSurfaceOp>,
    ) -> CompactionEventInput {
        CompactionEventInput::new(kind, seq, seq, data, surface_op)
    }

    #[test]
    fn committed_marker_uses_checkpoint_position_and_shadowed_seq_count() {
        let rows = project_automatic_compactions(&[
            event(
                20,
                "compaction/start",
                json!({"compactionId":"c","turn":null}),
                None,
            ),
            event(
                21,
                "compaction/summary",
                json!({
                    "compactionId":"c",
                    "shadowedSeqs":[3,4],
                    "shadowedTokenCount":200
                }),
                None,
            ),
            event(
                22,
                "user/message",
                json!({
                    "source":{"kind":"compact-checkpoint","compactionId":"c"}
                }),
                Some(CompactionSurfaceOp::Replace {
                    start_seq: 3,
                    end_seq: 4,
                }),
            ),
            event(
                23,
                "compaction/end",
                json!({"compactionId":"c","turn":null}),
                None,
            ),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].seq, 22);
        assert_eq!(rows[0].summary_event_seq, Some(21));
        assert_eq!(rows[0].shadowed_item_count, Some(2));
        assert_eq!(rows[0].shadowed_token_count, Some(200));
        assert!(rows[0].landed());
    }

    #[test]
    fn malformed_shadowed_seqs_make_count_absent() {
        let rows = project_automatic_compactions(&[
            event(
                10,
                "compaction/summary",
                json!({
                    "compactionId":"c",
                    "shadowedSeqs":[1,"bad"],
                    "shadowedTokenCount":12
                }),
                None,
            ),
            event(
                11,
                "user/message",
                json!({
                    "source":{"kind":"compact-checkpoint","compactionId":"c"}
                }),
                Some(CompactionSurfaceOp::Replace {
                    start_seq: 1,
                    end_seq: 3,
                }),
            ),
        ]);
        assert_eq!(rows[0].shadowed_item_count, None);
        assert_eq!(rows[0].shadowed_token_count, Some(12));
    }

    #[test]
    fn progress_lifecycle_distinguishes_running_interrupted_and_ended() {
        let running = project_automatic_compactions(&[
            event(1, "turn/start", json!({"turn":1}), None),
            event(
                2,
                "compaction/start",
                json!({"compactionId":"run","turn":1}),
                None,
            ),
        ]);
        assert_eq!(
            running[0].progress,
            Some(AutomaticCompactionProgress::Running)
        );

        let interrupted = project_automatic_compactions(&[
            event(1, "turn/start", json!({"turn":1}), None),
            event(
                2,
                "compaction/start",
                json!({"compactionId":"stop","turn":1}),
                None,
            ),
            event(3, "turn/end", json!({"turn":1}), None),
        ]);
        assert_eq!(
            interrupted[0].progress,
            Some(AutomaticCompactionProgress::Interrupted)
        );

        let ended = project_automatic_compactions(&[
            event(
                2,
                "compaction/start",
                json!({"compactionId":"end","turn":1}),
                None,
            ),
            event(
                3,
                "compaction/end",
                json!({"compactionId":"end","turn":1,"error":"failed"}),
                None,
            ),
        ]);
        assert_eq!(
            ended[0].progress,
            Some(AutomaticCompactionProgress::Ended {
                error: Some("failed".into())
            })
        );
    }

    #[test]
    fn end_without_loaded_start_is_still_terminal_progress() {
        let rows = project_automatic_compactions(&[event(
            3,
            "compaction/end",
            json!({"compactionId":"windowed","turn":1,"error":"failed"}),
            None,
        )]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].seq, 3);
        assert_eq!(
            rows[0].progress,
            Some(AutomaticCompactionProgress::Ended {
                error: Some("failed".into())
            })
        );
    }

    #[test]
    fn checkpoint_identity_accepts_empty_string_like_the_oracle_source_reader() {
        let rows = project_automatic_compactions(&[event(
            4,
            "user/message",
            json!({"source":{"kind":"compact-checkpoint","compactionId":""}}),
            Some(CompactionSurfaceOp::Replace {
                start_seq: 1,
                end_seq: 2,
            }),
        )]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].compaction_id, "");
        assert!(rows[0].landed());
    }

    #[test]
    fn manual_and_legacy_transactions_are_not_automatic_rows() {
        let rows = project_automatic_compactions(&[
            event(
                1,
                "compaction/start",
                json!({"compactionId":"manual","sourceCommandId":"cmd","turn":null}),
                None,
            ),
            event(2, "compaction/start", json!({"turn":null}), None),
            event(
                3,
                "user/message",
                json!({
                    "source":{"kind":"compact-checkpoint","compactionId":"manual","sourceCommandId":"cmd"}
                }),
                Some(CompactionSurfaceOp::Replace {
                    start_seq: 1,
                    end_seq: 1,
                }),
            ),
        ]);
        assert!(rows.is_empty());
    }
}
