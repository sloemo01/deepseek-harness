//! The context-pressure projection's O(1) surface-token fold.
//!
//! Native port of `packages/llm/token-meter/src/surface-projection.ts`.
//! Replacements ride the compact seam's shadow-price protocol: the metering
//! event immediately before a surface `replace` (`compaction/summary` or
//! `compaction/prune`) states the heuristic price of the exact replaced
//! range, so the fold keeps a running total plus at most one pending claim
//! and never retains per-node prices. A replacement without an armed claim
//! folds with zero delta because bounded state cannot reconstruct the
//! replaced range; this preserves replay at the cost of possible drift.
//!
//! Rust port notes (evidence-backed deviations):
//! - The TypeScript fold throws when a replacement arrives with an armed
//!   claim for a different range. This port returns `Err` carrying the
//!   oracle's message verbatim; the projection units panic with it, since the
//!   pure `SessionProjection::apply` trait is infallible and the oracle's
//!   contract is fail-loud producer violation, never silent drift.

use dsh_session_session_projection::units::u038a::ProjectionEvent;
use serde_json::Value;

use crate::estimate::estimate_message;

/// Event types that can join the model-visible surface (`SURFACE_EVENT_TYPES`).
pub const SURFACE_EVENT_TYPES: [&str; 5] = [
    "system/message",
    "developer/message",
    "user/message",
    "assistant/message",
    "tool/result",
];

/// Whether an event both has a surface-eligible type and carries the marker.
pub fn is_surface_event(event: &ProjectionEvent) -> bool {
    SURFACE_EVENT_TYPES.contains(&event.kind.as_str()) && event.surface_op.is_some()
}

/// Project one event into the LLM message it derives to, or `None` when it
/// produces none — a non-surface event or an empty-content system, developer,
/// or assistant message. Port of the no-`projectedMessages` arm of the
/// oracle's `deriveEventMessage`.
pub fn derive_event_message(event: &ProjectionEvent) -> Option<Value> {
    match event.kind.as_str() {
        // Ordinary prompts and injected context retain producer-owned framing.
        "user/message" => {
            if event.data.is_null() {
                None
            } else {
                Some(event.data.clone())
            }
        }
        // Empty system and developer nodes retain their surface positions
        // without adding wire messages. An empty assistant event hosts a
        // max-tokens step's usage and must not inject a content-less turn.
        "system/message" | "developer/message" | "assistant/message" => {
            let message = event.data.get("message")?;
            if message.is_null()
                || message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
            {
                None
            } else {
                Some(message.clone())
            }
        }
        "tool/result" => event
            .data
            .get("message")
            .filter(|message| !message.is_null())
            .cloned(),
        // A non-surface event (boundary, attempt, log-only record) projects to
        // no message. Merge-extensible union: no assertNever here.
        _ => None,
    }
}

/// One armed shadow price: the heuristic tokens of the surface range the
/// IMMEDIATELY following event replaces. Plain JSON — it is part of the
/// persisted unit state while armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowPriceClaim {
    /// Declared inclusive first surface-node seq of the priced range.
    pub start: u64,
    /// Declared inclusive last surface-node seq of the priced range.
    pub end: u64,
    /// Heuristic tokens of the priced range under the fixed estimator.
    pub tokens: u64,
}

impl ShadowPriceClaim {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            start: value.get("start")?.as_u64()?,
            end: value.get("end")?.as_u64()?,
            tokens: value.get("tokens")?.as_u64()?,
        })
    }

    pub fn to_json(self) -> Value {
        serde_json::json!({
            "start": self.start,
            "end": self.end,
            "tokens": self.tokens,
        })
    }
}

/// One event's effect on a running surface-token total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceTokensFold {
    /// Signed change in the surface total; 0 for events off the surface.
    pub delta_tokens: i64,
    /// Claim to carry into the next event; `None` when none survives.
    pub claim: Option<ShadowPriceClaim>,
}

/// The inclusive `(startSeq, endSeq)` of one replace marker, if this event's
/// surface op is a replacement.
fn replace_range(event: &ProjectionEvent) -> Option<(u64, u64)> {
    let op = event.surface_op.as_ref()?;
    if op.as_str() == Some("append") {
        return None;
    }
    if op.get("op").and_then(Value::as_str) != Some("replace") {
        return None;
    }
    let start = op.get("startSeq")?.as_u64()?;
    let end = op.get("endSeq")?.as_u64()?;
    Some((start, end))
}

/// Whether the surface op is the append marker.
fn is_append_op(event: &ProjectionEvent) -> bool {
    event.surface_op.as_ref().and_then(Value::as_str) == Some("append")
}

/// Fold one committed event onto a running surface-token total.
///
/// A shadow-price event arms a claim; any other event expires it, and a
/// surface `replace` consumes the claim naming its exact range — the
/// producers append the metering event and the replacement synchronously
/// adjacent, so a surviving claim always prices the very next event. A
/// replace with no claim folds with zero delta because the bounded state
/// cannot reconstruct the replaced range.
///
/// # Errors
/// Returns the oracle's message verbatim when a replacement arrives with an
/// armed claim for a different range — the metering event was adjacent, so
/// this is a live producer's shadow-price contract violation, not historical
/// data, and must fail loud rather than let the total drift.
pub fn fold_surface_projection(
    claim: Option<&ShadowPriceClaim>,
    event: &ProjectionEvent,
) -> Result<SurfaceTokensFold, String> {
    if event.kind == "compaction/summary" || event.kind == "compaction/prune" {
        let range = event.data.get("shadowedRange");
        let start = range
            .and_then(|range| range.get("start"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let end = range
            .and_then(|range| range.get("end"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let tokens = event
            .data
            .get("shadowedTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        return Ok(SurfaceTokensFold {
            delta_tokens: 0,
            claim: Some(ShadowPriceClaim { start, end, tokens }),
        });
    }
    if !is_surface_event(event) {
        return Ok(SurfaceTokensFold {
            delta_tokens: 0,
            claim: None,
        });
    }
    let tokens = derive_event_message(event)
        .map(|message| estimate_message(&message))
        .unwrap_or(0);
    if is_append_op(event) {
        return Ok(SurfaceTokensFold {
            delta_tokens: tokens as i64,
            claim: None,
        });
    }
    let Some((start_seq, end_seq)) = replace_range(event) else {
        // A surface event whose marker is neither append nor a well-formed
        // replace is rejected at append time upstream; fold it neutrally.
        return Ok(SurfaceTokensFold {
            delta_tokens: 0,
            claim: None,
        });
    };
    // Sessions recorded before the shadow-price protocol log replacements
    // with no adjacent metering event; the bounded state cannot reconstruct
    // the replaced range's price, so fold those neutrally — historical
    // replay degrades to drift instead of failing.
    let Some(claim) = claim else {
        return Ok(SurfaceTokensFold {
            delta_tokens: 0,
            claim: None,
        });
    };
    if claim.start != start_seq || claim.end != end_seq {
        return Err(format!(
            "token surface: replace at seq {} over range {start_seq}-{end_seq} has no adjacent shadow price (armed claim covers {}-{})",
            event.seq, claim.start, claim.end,
        ));
    }
    Ok(SurfaceTokensFold {
        delta_tokens: tokens as i64 - claim.tokens as i64,
        claim: None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn event(seq: u64, kind: &str, data: Value, surface_op: Option<Value>) -> ProjectionEvent {
        ProjectionEvent {
            kind: kind.to_owned(),
            seq,
            time: seq as i64,
            data,
            surface_op,
        }
    }

    fn user_message(seq: u64, text: &str) -> ProjectionEvent {
        event(
            seq,
            "user/message",
            json!({
                "role": "user",
                "content": [{ "type": "text", "text": text }],
                "source": { "kind": "user" },
            }),
            Some(json!("append")),
        )
    }

    fn summary_meter(seq: u64, start: u64, end: u64, tokens: u64) -> ProjectionEvent {
        event(
            seq,
            "compaction/summary",
            json!({
                "shadowedRange": { "start": start, "end": end },
                "shadowedSeqs": [start, end],
                "shadowedTokenCount": tokens,
            }),
            None,
        )
    }

    fn replacement(seq: u64, start: u64, end: u64, text: &str) -> ProjectionEvent {
        event(
            seq,
            "user/message",
            json!({
                "role": "user",
                "content": [{ "type": "text", "text": text }],
                "source": { "kind": "user" },
            }),
            Some(json!({ "op": "replace", "startSeq": start, "endSeq": end })),
        )
    }

    #[test]
    fn appends_add_their_heuristic_price() {
        let fold = fold_surface_projection(None, &user_message(0, "abcd")).unwrap();
        // 'abcd' = 1 text + 4 block + 4 role.
        assert_eq!(fold.delta_tokens, 9);
        assert_eq!(fold.claim, None);
    }

    #[test]
    fn non_surface_events_expire_the_claim() {
        let armed = ShadowPriceClaim {
            start: 0,
            end: 1,
            tokens: 20,
        };
        let fold = fold_surface_projection(
            Some(&armed),
            &event(3, "step/start", json!({ "turn": 1, "step": 1 }), None),
        )
        .unwrap();
        assert_eq!(fold.delta_tokens, 0);
        assert_eq!(fold.claim, None);
    }

    #[test]
    fn metering_events_arm_a_claim_without_moving_the_total() {
        let fold = fold_surface_projection(None, &summary_meter(2, 0, 1, 18)).unwrap();
        assert_eq!(fold.delta_tokens, 0);
        assert_eq!(
            fold.claim,
            Some(ShadowPriceClaim {
                start: 0,
                end: 1,
                tokens: 18
            })
        );
    }

    #[test]
    fn a_claimed_replacement_folds_the_signed_delta() {
        let armed = ShadowPriceClaim {
            start: 0,
            end: 1,
            tokens: 40,
        };
        let fold = fold_surface_projection(Some(&armed), &replacement(3, 0, 1, "summary")).unwrap();
        // 'summary' = 2 text + 4 block + 4 role = 10; delta = 10 - 40 = -30.
        assert_eq!(fold.delta_tokens, -30);
        assert_eq!(fold.claim, None);
    }

    #[test]
    fn an_unclaimed_replacement_folds_at_zero() {
        let fold = fold_surface_projection(None, &replacement(3, 0, 1, "summary")).unwrap();
        assert_eq!(fold.delta_tokens, 0);
        assert_eq!(fold.claim, None);
    }

    #[test]
    fn a_mismatched_claim_fails_loud_with_the_oracle_message() {
        let armed = ShadowPriceClaim {
            start: 0,
            end: 1,
            tokens: 40,
        };
        let error =
            fold_surface_projection(Some(&armed), &replacement(3, 0, 0, "summary")).unwrap_err();
        assert_eq!(
            error,
            "token surface: replace at seq 3 over range 0-0 has no adjacent shadow price (armed claim covers 0-1)"
        );
    }

    #[test]
    fn empty_assistant_messages_derive_no_price() {
        let empty_assistant = event(
            1,
            "assistant/message",
            json!({
                "turn": 1,
                "step": 1,
                "message": {
                    "role": "assistant",
                    "content": [],
                    "source": { "kind": "model", "provider": "mock", "model": "mock" },
                },
            }),
            Some(json!("append")),
        );
        let fold = fold_surface_projection(None, &empty_assistant).unwrap();
        assert_eq!(fold.delta_tokens, 0);
    }
}
