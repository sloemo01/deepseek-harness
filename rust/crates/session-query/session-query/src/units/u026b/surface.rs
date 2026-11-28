//! Canonical positional surface fold used by query document and trace projections.

use std::collections::BTreeMap;

use serde_json::Value;

use super::config::{SessionQueryError, SessionQueryErrorCode, SessionQueryResult};
use super::types::{SessionEvent, SessionSeq, SurfaceOp};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceFoldReplacement {
    pub seq: SessionSeq,
    pub start: SessionSeq,
    pub end: SessionSeq,
    pub shadowed_seqs: Vec<SessionSeq>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SurfaceFoldResult {
    pub nodes: Vec<SessionSeq>,
    pub replacements: Vec<SurfaceFoldReplacement>,
}

fn surface_eligible(event_type: &str) -> bool {
    matches!(
        event_type,
        "system/message"
            | "developer/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    )
}

fn invalid(message: impl Into<String>) -> SessionQueryError {
    SessionQueryError::new(
        format!("invalid session surface: {}", message.into()),
        SessionQueryErrorCode::InvalidSurface,
    )
}

fn replacement_range(
    nodes: &[SessionSeq],
    start: SessionSeq,
    end: SessionSeq,
) -> Result<(usize, usize, Vec<SessionSeq>), SessionQueryError> {
    let start_idx = nodes.iter().position(|seq| *seq == start).ok_or_else(|| {
        invalid(format!(
            "surface replace: start seq {start} not found in surface"
        ))
    })?;
    let end_idx = nodes.iter().position(|seq| *seq == end).ok_or_else(|| {
        invalid(format!(
            "surface replace: end seq {end} not found in surface"
        ))
    })?;
    if start_idx > end_idx {
        return Err(invalid(format!(
            "surface replace: start seq {start} (index {start_idx}) is after end seq {end} (index {end_idx})"
        )));
    }
    Ok((start_idx, end_idx, nodes[start_idx..=end_idx].to_vec()))
}

fn content_null(mut data: Value) -> Value {
    if let Some(message) = data.get_mut("message").and_then(Value::as_object_mut) {
        message.insert("content".into(), Value::Null);
    }
    data
}

fn assert_tool_result_rewrite(
    event: &SessionEvent,
    shadowed: &[SessionSeq],
    events: &[SessionEvent],
) -> SessionQueryResult<()> {
    if event.event_type != "tool/result" {
        return Ok(());
    }
    if shadowed.len() != 1 {
        return Err(invalid(
            "tool/result surface replacement must rewrite exactly one current node",
        ));
    }
    let original = events
        .get(shadowed[0] as usize)
        .filter(|candidate| candidate.seq == shadowed[0])
        .ok_or_else(|| {
            invalid("tool/result surface replacement must target a current tool/result")
        })?;
    if original.event_type != "tool/result" {
        return Err(invalid(
            "tool/result surface replacement must target a current tool/result",
        ));
    }
    if content_null(original.data.clone()) != content_null(event.data.clone()) {
        return Err(invalid(
            "tool/result surface replacement may change only content",
        ));
    }
    Ok(())
}

fn assert_source_event_references(
    event: &SessionEvent,
    shadowed: &[SessionSeq],
) -> SessionQueryResult<()> {
    let self_reference = event.source_event_seqs.contains(&event.seq);
    if self_reference {
        return Err(invalid(format!(
            "surface replacement sourceEventSeqs must not contain the replacement seq {}",
            event.seq
        )));
    }
    for shadowed_seq in shadowed {
        if event.source_event_seqs.contains(shadowed_seq) {
            continue;
        }
    }
    Ok(())
}

/// Replay a complete session log through the canonical positional surface fold.
/// Message-projection plugins are integration-owned; base surface events and
/// replacements are validated here exactly.
pub fn fold_surface(events: &[SessionEvent]) -> SessionQueryResult<SurfaceFoldResult> {
    let mut nodes = Vec::new();
    let mut replacements = Vec::new();
    for (index, event) in events.iter().enumerate() {
        if event.seq != index as SessionSeq {
            return Err(invalid(format!(
                "session event seq {} is not contiguous; expected {index}",
                event.seq
            )));
        }
        if !surface_eligible(&event.event_type) {
            continue;
        }
        let Some(surface_op) = &event.surface_op else {
            return Err(invalid(format!(
                "surface event at seq {} is missing surfaceOp",
                event.seq
            )));
        };
        match surface_op {
            SurfaceOp::Append(op) if op == "append" => nodes.push(event.seq),
            SurfaceOp::Append(op) => {
                return Err(invalid(format!(
                    "surface event at seq {} has unknown surfaceOp \"{op}\"",
                    event.seq
                )));
            }
            SurfaceOp::Replace {
                op,
                start_seq,
                end_seq,
            } => {
                if op != "replace" {
                    return Err(invalid(format!(
                        "surface event at seq {} has unknown surfaceOp \"{op}\"",
                        event.seq
                    )));
                }
                let (start_idx, end_idx, shadowed) =
                    replacement_range(&nodes, *start_seq, *end_seq)?;
                assert_source_event_references(event, &shadowed)?;
                assert_tool_result_rewrite(event, &shadowed, events)?;
                if start_idx == 0 {
                    if let Some(head) = nodes.first().and_then(|seq| events.get(*seq as usize)) {
                        if head.event_type == "system/message"
                            && (event.event_type != "system/message" || shadowed.len() != 1)
                        {
                            return Err(invalid(
                                "surface replace: node 0 holds the system prompt and may be rewritten only by a system/message over exactly that node",
                            ));
                        }
                    }
                }
                nodes.splice(start_idx..=end_idx, std::iter::once(event.seq));
                replacements.push(SurfaceFoldReplacement {
                    seq: event.seq,
                    start: *start_seq,
                    end: *end_seq,
                    shadowed_seqs: shadowed,
                });
            }
        }
    }
    Ok(SurfaceFoldResult {
        nodes,
        replacements,
    })
}

pub type SurfaceClassifications = BTreeMap<SessionSeq, super::types::SessionEventSurface>;
