//! Lifecycle outcome classification and consumed-work accounting.

use std::collections::HashSet;

use dsh_core::events::EventEnvelope;
use dsh_prelude::serde_json::Value;

use crate::units::u021a::types::SubagentStopReason;

/// How one agent log accounts for the work it consumed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ConsumedWork<'a> {
    pub end: Option<&'a EventEnvelope>,
    pub dropped_unrun: bool,
}

fn reason_kind(event: &EventEnvelope) -> Option<&str> {
    event
        .data
        .get("reason")
        .and_then(|reason| reason.get("kind"))
        .and_then(Value::as_str)
}

fn accounts_for_claim(reason_kind: Option<&str>) -> bool {
    // Only a completed end does not account for input the turn claimed. Unknown
    // merge-extended reasons conservatively account for the input as non-success.
    reason_kind != Some("completed")
}

/// Fold one agent log, or an owned suffix of one, into its account of consumed work.
pub fn fold_consumed_work(events: &[EventEnvelope]) -> ConsumedWork<'_> {
    let mut stepped = HashSet::<u64>::new();
    let mut claimed = HashSet::<u64>::new();
    let mut open: Option<u64> = None;
    let mut end: Option<&EventEnvelope> = None;
    let mut dropped_unrun = false;
    for event in events {
        match event.kind.as_str() {
            "turn/start" => {
                open = event.data.get("turn").and_then(Value::as_u64);
            }
            "step/start" => {
                if let Some(turn) = event.data.get("turn").and_then(Value::as_u64) {
                    stepped.insert(turn);
                }
            }
            "agent/inbox/spliced" => {
                let data = &event.data;
                if data.get("removedCount").is_some() {
                    let inserted_empty = data
                        .get("inserted")
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty);
                    if data.get("outcome").and_then(Value::as_str) == Some("canceled") {
                        dropped_unrun = dropped_unrun || inserted_empty;
                    } else if let Some(turn) = open {
                        claimed.insert(turn);
                    }
                }
            }
            "turn/end" => {
                let turn = event.data.get("turn").and_then(Value::as_u64);
                open = None;
                if let Some(turn) = turn {
                    let had_step = stepped.remove(&turn);
                    let had_claim = claimed.remove(&turn);
                    if had_step || (had_claim && accounts_for_claim(reason_kind(event))) {
                        end = Some(event);
                        dropped_unrun = false;
                    }
                }
            }
            _ => {}
        }
    }
    ConsumedWork { end, dropped_unrun }
}

/// Why this child's epoch ended, for the terminal lifecycle edge and parent delivery.
pub fn epoch_stop_reason(events: &[EventEnvelope]) -> SubagentStopReason {
    let consumed = fold_consumed_work(events);
    match consumed.end.and_then(reason_kind) {
        Some("max-tokens") => SubagentStopReason::MaxTokens,
        Some("aborted") | Some("interrupted") => SubagentStopReason::Aborted,
        Some("error") => SubagentStopReason::Error,
        Some("blocked") => SubagentStopReason::Refusal,
        None | Some("completed") => {
            if consumed.dropped_unrun {
                SubagentStopReason::Aborted
            } else {
                SubagentStopReason::Completed
            }
        }
        Some(_) => SubagentStopReason::Error,
    }
}

/// Render any listener-thrown value without letting coercion escape containment.
pub fn render_thrown(value: &dyn std::fmt::Display) -> String {
    value.to_string()
}
