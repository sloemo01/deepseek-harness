//! Migration unit `u028c`: the `sessionStats` projection unit, ported from
//! `packages/session/session-stats` (`projection.ts`, `types.ts`, `client.ts`,
//! `index.ts`).
//!
//! A pure fold of step boundaries, embedded streams, tool pairs, and assembled
//! assistant messages into whole-log counts and wall times. `step/end` — not
//! `assistant/message` — is the counted step event because it is the step
//! lifecycle authority: the loop appends exactly one per entered step, in a
//! `finally`, so completed, failed, cancelled, and max-tokens steps all land
//! one. Counting assembled assistant messages instead would overcount
//! max-tokens usage-host messages (empty content, excluded from the surface)
//! and undercount cancelled steps (aborted before the message assembles).
//!
//! Cross-lane seam facade: in TypeScript the plugin registers this definition
//! on `ctx.sessionProjections` (`@deepseek-ai/dsh-session-projection`, unit
//! `u038a`, still a placeholder in this workspace). The seam contract this
//! unit satisfies is: a projection key (`sessionStats`), a monotonic
//! `state_version` (1), a plain-JSON fold state validated at the persisted
//! cache boundary, a total `apply` fold, and a wire view excluded from Session
//! summary payloads (`SUMMARY == false`, the type-only
//! `SessionProjectionSummaryExcluded` mark in TypeScript). Uninteresting
//! events fold to a value-equal state; the registry seam gates its change feed
//! on equality (the TypeScript `Object.is` reference gate) — see
//! [`SessionStatsProjectionDefinition::apply`].

use std::collections::BTreeMap;

use dsh_core::events::EventEnvelope;
use dsh_llm_llm::units::u085a::{AssistantStreamRecord, assistant_stream_first_token_time};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The projection key registered on the session-projection seam.
pub const SESSION_STATS_PROJECTION_KEY: &str = "sessionStats";

/// The fold state's persisted-cache version (`stateVersion` in TypeScript).
pub const SESSION_STATS_STATE_VERSION: u32 = 1;

/// Whole-log conversation figures, independent of how much history a client
/// has paged in. Counts and wall times all fold from the complete durable log;
/// every field is 0 until its first contributing event lands. Field names
/// mirror the client window fold so an assembly without this unit can fall
/// back to it wholesale.
///
/// This is the wire view shape (`sessionStatsSchema` in TypeScript, strict).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionStatsProjection {
    /// Distinct turns carrying at least one closed step (`step/end`); rejected or empty turns are uncounted.
    pub turns: u64,
    /// Closed steps (`step/end` events) — completed, failed, and cancelled steps alike.
    pub steps: u64,
    /// Summed model wall time (`step/start` → `assistant/message`) over steps that assembled a message.
    pub llm_ms: u64,
    /// Summed tool wall time over `tool/call` → `tool/result` pairs matched by callId.
    pub tool_ms: u64,
    /// Summed first-token latency (`step/start` → first non-empty delta chunk) over `ttft_steps`.
    pub ttft_ms: u64,
    /// Steps carrying a recorded first token.
    pub ttft_steps: u64,
    /// Summed decode wall time (first token → `assistant/message`) over steps that also report output tokens.
    pub decode_ms: u64,
    /// Summed provider output tokens over the same decode-timed steps.
    pub decode_tokens: u64,
}

/// The open step's boundary facts; absent outside a step or after its message assembled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenStepBoundary {
    pub turn: u64,
    pub step: u64,
    pub start_time: i64,
    pub first_token_time: Option<i64>,
}

/// Fold state: the totals plus the in-flight boundaries they accrue from.
/// Turn numbers are host-assigned and monotonic per session, so a single
/// `last_turn` slot decides "first closed step of a new turn"; the state is
/// plain JSON per the unit contract (persisted-cache precondition). The view
/// is a strict subset of the state, so the persisted shape extends the wire
/// shape with the boundary fields — both strict, matching the TypeScript zod
/// schemas. `pending_calls` serializes in sorted-key order; JSON object member
/// order is not semantically significant at any reader of this format.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionStatsState {
    pub turns: u64,
    pub steps: u64,
    pub llm_ms: u64,
    pub tool_ms: u64,
    pub ttft_ms: u64,
    pub ttft_steps: u64,
    pub decode_ms: u64,
    pub decode_tokens: u64,
    /// Turn of the last counted `step/end`; none before the first.
    pub last_turn: Option<u64>,
    /// The open step's boundary facts; none outside a step or after its message assembled.
    pub open_step: Option<OpenStepBoundary>,
    /// Dispatch times of tool calls whose result has not landed, by callId.
    pub pending_calls: BTreeMap<String, i64>,
}

/// Provider-reported completion tokens, guarded the way the window fold guards
/// node usage: the value must be a finite non-negative number.
///
/// Parity note: TypeScript sums any finite non-negative `number`, including
/// fractional values; this port truncates toward zero when converting to the
/// integer `decode_tokens` total. Provider token usage is integer-valued in
/// practice, so the divergence is unreachable over real logs.
fn usage_output_tokens(usage: Option<&Value>) -> Option<u64> {
    let value = usage?.get("outputTokens")?.as_f64()?;
    (value.is_finite() && value >= 0.0).then_some(value as u64)
}

fn nonnegative_field(data: &Value, key: &str) -> Option<u64> {
    data.get(key)?.as_u64()
}

fn elapsed_ms(later: i64, earlier: i64) -> u64 {
    (later - earlier).max(0) as u64
}

/// First-token time of one event's embedded compact stream, or none when the
/// stream carries no token. A stream that fails to decode at the durable
/// boundary reads as tokenless; the typed host boundary in TypeScript makes
/// that case unrepresentable there.
fn stream_first_token_time(data: &Value) -> Option<i64> {
    let stream: Vec<AssistantStreamRecord> =
        serde_json::from_value(data.get("stream")?.clone()).ok()?;
    assistant_stream_first_token_time(&stream)
}

/// The `sessionStats` projection unit definition. In TypeScript this is the
/// object registered on `ctx.sessionProjections` by the function plugin's
/// `apply`; the registration is an effect on the plugin fiber, so unloading
/// removes the key. The registry seam (unit `u038a` in crate
/// `dsh-session-session-projection`) is not yet implemented in Rust — when it
/// lands, this type's constants and methods map one-to-one onto its
/// registration contract, and the cordis plugin `apply` is the registration
/// call itself.
pub struct SessionStatsProjectionDefinition;

impl SessionStatsProjectionDefinition {
    /// The projection key.
    pub const KEY: &'static str = SESSION_STATS_PROJECTION_KEY;
    /// The persisted fold-state version.
    pub const STATE_VERSION: u32 = SESSION_STATS_STATE_VERSION;
    /// Whether the value ships in Session summary payloads; `sessionStats` is
    /// excluded — no list row renders these figures.
    pub const SUMMARY: bool = false;

    /// The initial fold state: zero totals, no open boundary, no pending calls.
    pub fn init() -> SessionStatsState {
        SessionStatsState::default()
    }

    /// Fold one session event into the state, returning the next state.
    ///
    /// Events that change nothing return a value-equal state; the projection
    /// registry must gate its change feed on equality, exactly as the
    /// TypeScript seam gates on the `Object.is` reference the fold preserves.
    ///
    /// Event `data` is a durable/queued boundary in Rust where TypeScript
    /// trusts the static type: a payload missing the fields one event type
    /// requires reads as non-matching instead of failing the fold.
    pub fn apply(
        state: &SessionStatsState,
        kind: &str,
        time: i64,
        data: &Value,
    ) -> SessionStatsState {
        let mut next = state.clone();
        match kind {
            "step/start" => {
                let (Some(turn), Some(step)) = (
                    nonnegative_field(data, "turn"),
                    nonnegative_field(data, "step"),
                ) else {
                    return next;
                };
                next.open_step = Some(OpenStepBoundary {
                    turn,
                    step,
                    start_time: time,
                    first_token_time: None,
                });
            }
            "assistant/attempt" => {
                let (Some(turn), Some(step)) = (
                    nonnegative_field(data, "turn"),
                    nonnegative_field(data, "step"),
                ) else {
                    return next;
                };
                let Some(open) = next.open_step else {
                    return next;
                };
                if open.turn != turn || open.step != step {
                    return next;
                }
                if open.first_token_time.is_some() {
                    return next;
                }
                let Some(first) = stream_first_token_time(data) else {
                    return next;
                };
                next.open_step = Some(OpenStepBoundary {
                    first_token_time: Some(first),
                    ..open
                });
            }
            "assistant/message" => {
                let (Some(turn), Some(step)) = (
                    nonnegative_field(data, "turn"),
                    nonnegative_field(data, "step"),
                ) else {
                    return next;
                };
                let Some(open) = next.open_step else {
                    return next;
                };
                if open.turn != turn || open.step != step {
                    return next;
                }
                let first_token = open
                    .first_token_time
                    .or_else(|| stream_first_token_time(data));
                // One assembled message per step: closing the boundary means a
                // defensive duplicate cannot accrue twice.
                next.llm_ms += elapsed_ms(time, open.start_time);
                next.open_step = None;
                if let Some(first_token) = first_token {
                    next.ttft_ms += elapsed_ms(first_token, open.start_time);
                    next.ttft_steps += 1;
                    if let Some(output_tokens) = usage_output_tokens(data.get("usage")) {
                        next.decode_ms += elapsed_ms(time, first_token);
                        next.decode_tokens += output_tokens;
                    }
                }
            }
            "tool/call" => {
                let Some(call_id) = data.get("callId").and_then(Value::as_str) else {
                    return next;
                };
                next.pending_calls.insert(call_id.to_owned(), time);
            }
            "tool/result" => {
                // Own-key check: callId is provider-minted (model/tool JSON
                // boundary); an unmatched result — crash recovery emits results
                // with no preceding tool/call — must read as unmatched. A
                // string-keyed map lookup is inherently own-key, so the
                // TypeScript `Object.hasOwn` prototype-collision hazard cannot
                // occur here.
                let Some(call_id) = data
                    .get("message")
                    .and_then(|message| message.get("source"))
                    .and_then(|source| source.get("callId"))
                    .and_then(Value::as_str)
                else {
                    return next;
                };
                let Some(dispatched) = next.pending_calls.remove(call_id) else {
                    return next;
                };
                next.tool_ms += elapsed_ms(time, dispatched);
            }
            "step/end" => {
                let Some(turn) = nonnegative_field(data, "turn") else {
                    return next;
                };
                if next.last_turn != Some(turn) {
                    next.turns += 1;
                }
                next.steps += 1;
                next.last_turn = Some(turn);
                next.open_step = None;
            }
            "turn/end" => {
                // A call whose result never landed belongs to a cancelled or
                // failed turn; results always land within their turn, so drop
                // the leftovers instead of growing persisted state forever.
                next.pending_calls.clear();
            }
            _ => {}
        }
        next
    }

    /// Fold one durable session-log envelope; see [`Self::apply`].
    pub fn apply_event(state: &SessionStatsState, event: &EventEnvelope) -> SessionStatsState {
        Self::apply(state, &event.kind, event.time, &event.data)
    }

    /// The wire view: exactly the totals, without the in-flight boundaries.
    pub fn view(state: &SessionStatsState) -> SessionStatsProjection {
        SessionStatsProjection {
            turns: state.turns,
            steps: state.steps,
            llm_ms: state.llm_ms,
            tool_ms: state.tool_ms,
            ttft_ms: state.ttft_ms,
            ttft_steps: state.ttft_steps,
            decode_ms: state.decode_ms,
            decode_tokens: state.decode_tokens,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(time: i64, kind: &str, data: Value) -> (String, i64, Value) {
        (kind.to_owned(), time, data)
    }

    fn attempt_at(time: i64, chunks: Vec<Value>, turn: u64, step: u64) -> (String, i64, Value) {
        let stream: Vec<Value> = chunks
            .into_iter()
            .map(|chunk| {
                let chunk_time = chunk.get("time").unwrap().clone();
                let inner = chunk.get("chunk").unwrap().clone();
                json!({ "type": "chunk", "time": chunk_time, "chunk": inner })
            })
            .collect();
        at(
            time,
            "assistant/attempt",
            json!({ "turn": turn, "step": step, "stream": stream }),
        )
    }

    fn message_at(time: i64, chunks: Vec<Value>, usage: Option<Value>) -> (String, i64, Value) {
        let stream: Vec<Value> = chunks
            .into_iter()
            .map(|chunk| {
                let chunk_time = chunk.get("time").unwrap().clone();
                let inner = chunk.get("chunk").unwrap().clone();
                json!({ "type": "chunk", "time": chunk_time, "chunk": inner })
            })
            .collect();
        let mut data = json!({
            "turn": 1,
            "step": 1,
            "message": {
                "role": "assistant",
                "content": [{ "type": "text", "text": "answer" }],
                "source": { "kind": "model", "provider": "mock", "model": "mock" },
            },
            "stream": stream,
        });
        if let Some(usage) = usage {
            data.as_object_mut().unwrap().insert("usage".into(), usage);
        }
        at(time, "assistant/message", data)
    }

    fn fold(events: Vec<(String, i64, Value)>) -> SessionStatsProjection {
        let mut state = SessionStatsProjectionDefinition::init();
        for (kind, time, data) in events {
            state = SessionStatsProjectionDefinition::apply(&state, &kind, time, &data);
        }
        SessionStatsProjectionDefinition::view(&state)
    }

    fn totals(overrides: Value) -> SessionStatsProjection {
        let base = json!({
            "turns": 0, "steps": 0, "llmMs": 0, "toolMs": 0,
            "ttftMs": 0, "ttftSteps": 0, "decodeMs": 0, "decodeTokens": 0,
        });
        let mut merged = base.as_object().unwrap().clone();
        for (key, value) in overrides.as_object().unwrap() {
            merged.insert(key.clone(), value.clone());
        }
        serde_json::from_value(Value::Object(merged)).unwrap()
    }

    fn text_delta(time: i64, text: &str) -> Value {
        json!({ "time": time, "chunk": { "type": "text-delta", "index": 0, "text": text } })
    }

    #[test]
    fn accrues_model_first_token_and_decode_time_from_one_fully_recorded_step() {
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                message_at(
                    4_800,
                    vec![text_delta(1_800, "a")],
                    Some(json!({ "inputTokens": 10, "outputTokens": 60 })),
                ),
                at(4_900, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(json!({
                "turns": 1, "steps": 1, "llmMs": 3_800, "ttftMs": 800,
                "ttftSteps": 1, "decodeMs": 3_000, "decodeTokens": 60,
            })),
        );
    }

    #[test]
    fn keeps_the_first_attempt_token_boundary_across_an_in_step_retry() {
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                attempt_at(1_100, vec![text_delta(1_100, "")], 1, 1),
                attempt_at(
                    2_000,
                    vec![
                        json!({ "time": 1_200, "chunk": { "type": "reasoning-delta", "index": 0, "text": "x" } })
                    ],
                    1,
                    1,
                ),
                attempt_at(2_500, vec![text_delta(1_500, "later")], 1, 1),
                at(2_000, "llm/retry", json!({ "turn": 1, "step": 1 })),
                message_at(5_000, vec![text_delta(3_000, "y")], None),
                at(5_100, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(
                json!({ "turns": 1, "steps": 1, "llmMs": 4_000, "ttftMs": 200, "ttftSteps": 1 })
            ),
        );
    }

    #[test]
    fn ignores_empty_deltas_non_token_chunks_and_chunks_outside_the_open_step() {
        assert_eq!(
            fold(vec![
                // Attempt before any step/start: no open boundary.
                attempt_at(500, vec![text_delta(500, "stray")], 1, 1),
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                attempt_at(1_300, vec![text_delta(1_300, "other")], 2, 9),
                message_at(
                    2_000,
                    vec![
                        json!({ "time": 1_100, "chunk": { "type": "block-start", "index": 0, "blockType": "text" } }),
                        text_delta(1_200, ""),
                        text_delta(1_400, "first"),
                    ],
                    None,
                ),
                at(2_100, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(
                json!({ "turns": 1, "steps": 1, "llmMs": 1_000, "ttftMs": 400, "ttftSteps": 1 })
            ),
        );
    }

    #[test]
    fn uses_non_empty_tool_call_names_or_arguments_as_the_first_token() {
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                message_at(
                    2_000,
                    vec![
                        json!({ "time": 1_100, "chunk": { "type": "tool-call-delta", "index": 0, "id": "call-1", "argumentsDelta": "" } }),
                        json!({ "time": 1_200, "chunk": { "type": "tool-call-delta", "index": 0, "id": "call-1", "name": "read", "argumentsDelta": "" } }),
                    ],
                    None,
                ),
                at(2_100, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(
                json!({ "turns": 1, "steps": 1, "llmMs": 1_000, "ttftMs": 200, "ttftSteps": 1 })
            ),
        );
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                message_at(
                    2_000,
                    vec![
                        json!({ "time": 1_300, "chunk": { "type": "tool-call-delta", "index": 0, "id": "call-1", "argumentsDelta": "{" } })
                    ],
                    None,
                ),
                at(2_100, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(
                json!({ "turns": 1, "steps": 1, "llmMs": 1_000, "ttftMs": 300, "ttftSteps": 1 })
            ),
        );
    }

    #[test]
    fn leaves_a_cancelled_step_untimed() {
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                attempt_at(1_500, vec![text_delta(1_500, "partial")], 1, 1),
                at(2_000, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(json!({ "turns": 1, "steps": 1 })),
        );
    }

    #[test]
    fn pairs_tool_wall_time_by_call_id_ignores_orphan_results_and_prunes_at_turn_end() {
        let result = |call_id: &str| json!({ "turn": 1, "step": 1, "message": { "source": { "kind": "tool", "callId": call_id } } });
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                at(
                    1_100,
                    "tool/call",
                    json!({ "turn": 1, "step": 1, "callId": "a", "name": "read", "arguments": "{}" })
                ),
                at(
                    1_200,
                    "tool/call",
                    json!({ "turn": 1, "step": 1, "callId": "b", "name": "read", "arguments": "{}" })
                ),
                // Out-of-order settlement pairs by id, not adjacency.
                at(4_200, "tool/result", result("b")),
                at(1_600, "tool/result", result("a")),
                at(5_000, "tool/result", result("ghost")),
                at(5_100, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(json!({ "turns": 1, "steps": 1, "toolMs": 3_500 })),
        );
        // An unresolved call is dropped at turn/end; a later result cannot pair.
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                at(
                    1_100,
                    "tool/call",
                    json!({ "turn": 1, "step": 1, "callId": "orphan", "name": "read", "arguments": "{}" })
                ),
                at(2_000, "step/end", json!({ "turn": 1, "step": 1 })),
                at(
                    2_100,
                    "turn/end",
                    json!({ "turn": 1, "reason": { "kind": "aborted", "reason": { "kind": "legacy" } } })
                ),
                at(9_000, "tool/result", result("orphan")),
            ]),
            totals(json!({ "turns": 1, "steps": 1 })),
        );
    }

    #[test]
    fn prototype_name_call_ids_pair_only_when_recorded() {
        let result = |call_id: &str| json!({ "turn": 1, "step": 1, "message": { "source": { "kind": "tool", "callId": call_id } } });
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                at(1_500, "tool/result", result("toString")),
                at(2_000, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(json!({ "turns": 1, "steps": 1 })),
        );
        assert_eq!(
            fold(vec![
                at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
                at(
                    1_100,
                    "tool/call",
                    json!({ "turn": 1, "step": 1, "callId": "constructor", "name": "read", "arguments": "{}" })
                ),
                at(1_600, "tool/result", result("constructor")),
                at(2_000, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(json!({ "turns": 1, "steps": 1, "toolMs": 500 })),
        );
    }

    #[test]
    fn skips_decode_for_invalid_usage_and_ignores_a_duplicate_assembled_message() {
        let events = vec![
            at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
            message_at(
                2_000,
                vec![text_delta(1_400, "a")],
                Some(json!({ "inputTokens": 1, "outputTokens": -5 })),
            ),
        ];
        let mut with_end = events.clone();
        with_end.push(at(2_100, "step/end", json!({ "turn": 1, "step": 1 })));
        assert_eq!(
            fold(with_end),
            totals(
                json!({ "turns": 1, "steps": 1, "llmMs": 1_000, "ttftMs": 400, "ttftSteps": 1 })
            ),
        );
        // The first message closed the step boundary; a defensive duplicate
        // folds to a value-equal state (the TypeScript same-reference gate).
        let mut state = SessionStatsProjectionDefinition::init();
        for (kind, time, data) in events {
            state = SessionStatsProjectionDefinition::apply(&state, &kind, time, &data);
        }
        let (kind, time, data) = message_at(2_050, vec![], None);
        let next = SessionStatsProjectionDefinition::apply(&state, &kind, time, &data);
        assert_eq!(next, state);
    }

    #[test]
    fn accrues_nothing_for_unrelated_events_and_clamps_negative_clock_skew_to_zero() {
        let state = SessionStatsProjectionDefinition::init();
        let untouched = SessionStatsProjectionDefinition::apply(
            &state,
            "user/message",
            1,
            &json!({ "content": [] }),
        );
        assert_eq!(untouched, state);
        assert_eq!(
            fold(vec![
                at(2_000, "step/start", json!({ "turn": 1, "step": 1 })),
                message_at(1_000, vec![], None),
                at(2_100, "step/end", json!({ "turn": 1, "step": 1 })),
            ]),
            totals(json!({ "turns": 1, "steps": 1 })),
        );
    }

    #[test]
    fn counts_distinct_turns_and_closed_steps() {
        let mut state = SessionStatsProjectionDefinition::init();
        let mut apply = |kind: &str, time: i64, data: Value| {
            state = SessionStatsProjectionDefinition::apply(&state, kind, time, &data);
        };
        apply("turn/start", 1, json!({ "turn": 1 }));
        apply("step/start", 2, json!({ "turn": 1, "step": 1 }));
        apply("step/end", 3, json!({ "turn": 1, "step": 1 }));
        apply("step/start", 4, json!({ "turn": 1, "step": 2 }));
        apply("step/end", 5, json!({ "turn": 1, "step": 2 }));
        apply(
            "turn/end",
            6,
            json!({ "turn": 1, "reason": { "kind": "completed" } }),
        );
        apply("turn/start", 7, json!({ "turn": 2 }));
        apply("step/start", 8, json!({ "turn": 2, "step": 1 }));
        apply("step/end", 9, json!({ "turn": 2, "step": 1 }));
        apply(
            "turn/end",
            10,
            json!({ "turn": 2, "reason": { "kind": "completed" } }),
        );
        assert_eq!(
            SessionStatsProjectionDefinition::view(&state),
            totals(json!({ "turns": 2, "steps": 3 })),
        );
    }

    #[test]
    fn counts_a_cancelled_step_that_closed_without_an_assistant_message() {
        assert_eq!(
            fold(vec![
                at(1, "turn/start", json!({ "turn": 1 })),
                at(2, "step/start", json!({ "turn": 1, "step": 1 })),
                at(3, "step/end", json!({ "turn": 1, "step": 1 })),
                at(
                    4,
                    "turn/end",
                    json!({ "turn": 1, "reason": { "kind": "aborted", "reason": { "kind": "legacy" } } })
                ),
            ]),
            totals(json!({ "turns": 1, "steps": 1 })),
        );
    }

    #[test]
    fn adds_no_extra_step_for_a_max_tokens_usage_host_assistant_message() {
        assert_eq!(
            fold(vec![
                at(1, "turn/start", json!({ "turn": 1 })),
                at(2, "step/start", json!({ "turn": 1, "step": 1 })),
                message_at(3, vec![], None),
                at(4, "step/end", json!({ "turn": 1, "step": 1 })),
                at(
                    5,
                    "turn/end",
                    json!({ "turn": 1, "reason": { "kind": "max-tokens" } })
                ),
            ]),
            totals(
                json!({ "turns": 1, "steps": 1, "llmMs": 1, "ttftSteps": 0, "decodeTokens": 0 })
            ),
        );
    }

    #[test]
    fn does_not_count_a_rejected_or_empty_turn() {
        assert_eq!(
            fold(vec![
                at(1, "turn/start", json!({ "turn": 1 })),
                at(
                    2,
                    "turn/end",
                    json!({ "turn": 1, "reason": { "kind": "blocked" } })
                ),
            ]),
            totals(json!({})),
        );
    }

    #[test]
    fn state_round_trips_through_plain_json() {
        let mut state = SessionStatsProjectionDefinition::init();
        for event in [
            at(1_000, "step/start", json!({ "turn": 1, "step": 1 })),
            at(
                1_100,
                "tool/call",
                json!({ "turn": 1, "step": 1, "callId": "a", "name": "read", "arguments": "{}" }),
            ),
            at(
                1_600,
                "tool/result",
                json!({ "turn": 1, "step": 1, "message": { "source": { "kind": "tool", "callId": "a" } } }),
            ),
        ] {
            state = SessionStatsProjectionDefinition::apply(&state, &event.0, event.1, &event.2);
        }
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(
            json,
            json!({
                "turns": 0, "steps": 0, "llmMs": 0, "toolMs": 500,
                "ttftMs": 0, "ttftSteps": 0, "decodeMs": 0, "decodeTokens": 0,
                "lastTurn": null, "openStep": { "turn": 1, "step": 1, "startTime": 1000, "firstTokenTime": null },
                "pendingCalls": {},
            }),
        );
        let restored: SessionStatsState = serde_json::from_value(json).unwrap();
        assert_eq!(restored, state);
    }

    #[test]
    fn view_uses_exact_wire_field_names() {
        let view =
            SessionStatsProjectionDefinition::view(&SessionStatsProjectionDefinition::init());
        assert_eq!(
            serde_json::to_value(view).unwrap(),
            json!({
                "turns": 0, "steps": 0, "llmMs": 0, "toolMs": 0,
                "ttftMs": 0, "ttftSteps": 0, "decodeMs": 0, "decodeTokens": 0,
            }),
        );
    }
}
