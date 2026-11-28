//! Owner fold for the `contextPressure` session projection.
//!
//! Native port of `contextPressureProjectionDefinition` from
//! `packages/llm/token-meter/src/usage-projection.ts` (state version 6),
//! riding the shadow-price surface fold ported in `surface_projection.rs`.
//!
//! Behavioral contract (oracle-faithful):
//! - Independent last-wins slots: the newest usage sample supplies the
//!   provider numerator, the newest `request/context` record the denominator.
//!   The pair is explicitly not one atomic request observation.
//! - `pressureTokens` is prompt-side only (input plus cache traffic, no
//!   output), so it holds still while a turn streams.
//! - The fold carries a running surface total alongside the sample and
//!   publishes `projectedTokens` — the sample plus the surface's signed
//!   movement since the sample — so occupancy answers for the next request.
//!   A replacement without a claim folds at zero delta; a replacement with a
//!   mismatched claim is a producer contract violation and fails loud.
//! - A usage sample is stamped BEFORE the same event joins the surface, so an
//!   `assistant/message` anchors against the surface its own request saw.
//!
//! Rust port notes (evidence-backed deviations):
//! - Token counts serialize as JSON integers. `surfaceTokens` arithmetic is
//!   signed internally exactly like the JavaScript number; the zod-analogue
//!   state validation rejects a negative persisted value, so a corrupted
//!   checkpoint is discarded and refolded rather than clamped.
//! - The oracle throws on a shadow-price contract violation mid-fold. The
//!   pure `SessionProjection::apply` trait is infallible, so the violation
//!   panics with the oracle's message verbatim — the same fail-loud
//!   producer-violation semantics, since a panic in Rust is the analogue of
//!   an uncaught throw crossing the fold boundary.

use std::sync::Arc;

use dsh_session_session_projection::units::u038a::{ProjectionEvent, SessionProjection};
use serde_json::{Value, json};

use crate::surface_projection::{ShadowPriceClaim, fold_surface_projection};
use crate::usage_projection::usage_of;

/// Projection key owned by this unit (`SessionProjectionMap['contextPressure']`).
pub const CONTEXT_PRESSURE_PROJECTION_KEY: &str = "contextPressure";

/// Persisted-state invalidation version declared by the TypeScript unit.
pub const CONTEXT_PRESSURE_STATE_VERSION: u32 = 6;

fn nonneg_int(value: &Value) -> Option<u64> {
    value.as_u64()
}

fn is_object_with_keys_within(value: &Value, allowed: &[&str]) -> bool {
    match value.as_object() {
        Some(object) => object.keys().all(|key| allowed.contains(&key.as_str())),
        None => false,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PressureState {
    context_window: Option<u64>,
    pressure_tokens: Option<u64>,
    surface_tokens: i64,
    sampled_surface_tokens: Option<i64>,
    claim: Option<ShadowPriceClaim>,
}

impl PressureState {
    fn from_json(state: &Value) -> Self {
        let claim = state.get("claim").and_then(ShadowPriceClaim::from_json);
        Self {
            context_window: state.get("contextWindow").and_then(Value::as_u64),
            pressure_tokens: state.get("pressureTokens").and_then(Value::as_u64),
            surface_tokens: state
                .get("surfaceTokens")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            sampled_surface_tokens: state.get("sampledSurfaceTokens").and_then(Value::as_i64),
            claim,
        }
    }

    fn to_json(self) -> Value {
        let mut object = serde_json::Map::new();
        if let Some(context_window) = self.context_window {
            object.insert("contextWindow".to_owned(), json!(context_window));
        }
        if let Some(pressure_tokens) = self.pressure_tokens {
            object.insert("pressureTokens".to_owned(), json!(pressure_tokens));
        }
        object.insert("surfaceTokens".to_owned(), json!(self.surface_tokens));
        if let Some(sampled) = self.sampled_surface_tokens {
            object.insert("sampledSurfaceTokens".to_owned(), json!(sampled));
        }
        if let Some(claim) = self.claim {
            object.insert("claim".to_owned(), claim.to_json());
        }
        Value::Object(object)
    }
}

fn is_valid_claim(value: &Value) -> bool {
    is_object_with_keys_within(value, &["start", "end", "tokens"])
        && value.get("start").and_then(Value::as_u64).is_some()
        && value.get("end").and_then(Value::as_u64).is_some()
        && value.get("tokens").and_then(Value::as_u64).is_some()
}

/// The `contextPressure` projection unit: provider-reported pressure paired
/// with surface movement and the newest route capacity.
///
/// The oracle declares `summary: false`, so the unit does not ride the
/// Session summary.
#[derive(Debug, Clone, Copy, Default)]
pub struct ContextPressureProjectionUnit;

impl ContextPressureProjectionUnit {
    pub fn new() -> Self {
        Self
    }
}

/// Constructor mirroring the oracle's exported
/// `contextPressureProjectionDefinition`; the returned unit is ready for
/// `ProjectionRegistry::register`.
pub fn context_pressure_projection_definition() -> Arc<dyn SessionProjection> {
    Arc::new(ContextPressureProjectionUnit::new())
}

impl SessionProjection for ContextPressureProjectionUnit {
    fn id(&self) -> &str {
        CONTEXT_PRESSURE_PROJECTION_KEY
    }

    fn version(&self) -> u32 {
        CONTEXT_PRESSURE_STATE_VERSION
    }

    fn initial_state(&self) -> Value {
        PressureState::default().to_json()
    }

    fn apply(&self, state: &Value, event: &ProjectionEvent) -> Value {
        let before = PressureState::from_json(state);
        let fold = fold_surface_projection(before.claim.as_ref(), event)
            .unwrap_or_else(|message| panic!("{message}"));
        let mut next = before;
        if event.kind == "request/context" {
            let context_window = event.data.get("contextWindow").and_then(Value::as_u64);
            if context_window != next.context_window {
                next.context_window = context_window;
            }
        }
        if let Some(usage) = usage_of(event) {
            let pressure_tokens =
                usage.uncached_input_tokens + usage.cache_read_tokens + usage.cache_write_tokens;
            let sampled_matches = next.sampled_surface_tokens == Some(next.surface_tokens);
            if next.pressure_tokens != Some(pressure_tokens) || !sampled_matches {
                next.pressure_tokens = Some(pressure_tokens);
                next.sampled_surface_tokens = Some(next.surface_tokens);
            }
        }
        if fold.delta_tokens != 0 {
            next.surface_tokens += fold.delta_tokens;
        }
        // A defined fold.claim is always freshly built, so presence decides
        // claim bookkeeping: no claim before or after this event leaves the
        // state as is.
        if before.claim.is_none() && fold.claim.is_none() {
            return next.to_json();
        }
        next.claim = fold.claim;
        next.to_json()
    }

    fn validate_state(&self, state: &Value) -> bool {
        if !is_object_with_keys_within(
            state,
            &[
                "contextWindow",
                "pressureTokens",
                "surfaceTokens",
                "sampledSurfaceTokens",
                "claim",
            ],
        ) {
            return false;
        }
        if nonneg_int(state.get("surfaceTokens").unwrap_or(&Value::Null)).is_none() {
            return false;
        }
        if let Some(context_window) = state.get("contextWindow") {
            if context_window.as_u64().is_none_or(|value| value == 0) {
                return false;
            }
        }
        if let Some(pressure) = state.get("pressureTokens") {
            if nonneg_int(pressure).is_none() {
                return false;
            }
        }
        if let Some(sampled) = state.get("sampledSurfaceTokens") {
            if nonneg_int(sampled).is_none() {
                return false;
            }
        }
        if let Some(claim) = state.get("claim") {
            if !is_valid_claim(claim) {
                return false;
            }
        }
        true
    }

    fn has_wire_view(&self) -> bool {
        true
    }

    fn wire_view(&self, state: &Value) -> Option<Value> {
        let parsed = PressureState::from_json(state);
        let mut view = serde_json::Map::new();
        if let Some(context_window) = parsed.context_window {
            view.insert("contextWindow".to_owned(), json!(context_window));
        }
        if let Some(pressure_tokens) = parsed.pressure_tokens {
            view.insert("pressureTokens".to_owned(), json!(pressure_tokens));
            if let Some(sampled) = parsed.sampled_surface_tokens {
                let projected = pressure_tokens as i64 + parsed.surface_tokens - sampled;
                view.insert("projectedTokens".to_owned(), json!(projected.max(0)));
            }
        }
        Some(Value::Object(view))
    }

    fn validate_view(&self, view: &Value) -> bool {
        if !is_object_with_keys_within(
            view,
            &["pressureTokens", "projectedTokens", "contextWindow"],
        ) {
            return false;
        }
        if let Some(context_window) = view.get("contextWindow") {
            if context_window.as_u64().is_none_or(|value| value == 0) {
                return false;
            }
        }
        for key in ["pressureTokens", "projectedTokens"] {
            if let Some(value) = view.get(key) {
                if nonneg_int(value).is_none() {
                    return false;
                }
            }
        }
        true
    }

    fn wire_summary(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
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

    fn append_user(seq: u64, text: &str) -> ProjectionEvent {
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

    fn append_assistant(
        seq: u64,
        text: &str,
        input: u64,
        output: u64,
        turn: u64,
        step: u64,
    ) -> ProjectionEvent {
        event(
            seq,
            "assistant/message",
            json!({
                "stream": [],
                "turn": turn,
                "step": step,
                "message": {
                    "role": "assistant",
                    "content": [{ "type": "text", "text": text }],
                    "source": { "kind": "model", "provider": "mock", "model": "mock" },
                },
                "usage": { "inputTokens": input, "outputTokens": output },
            }),
            Some(json!("append")),
        )
    }

    fn record_context(seq: u64, context_window: Option<u64>) -> ProjectionEvent {
        let data = match context_window {
            Some(window) => {
                json!({ "provider": "mock", "model": "small", "contextWindow": window })
            }
            None => json!({ "provider": "mock", "model": "unknown" }),
        };
        event(seq, "request/context", data, None)
    }

    fn summary_meter(
        seq: u64,
        start: u64,
        end: u64,
        shadowed: &[u64],
        tokens: u64,
    ) -> ProjectionEvent {
        event(
            seq,
            "compaction/summary",
            json!({
                "shadowedRange": { "start": start, "end": end },
                "shadowedSeqs": shadowed,
                "shadowedTokenCount": tokens,
            }),
            None,
        )
    }

    fn replace_user(seq: u64, start: u64, end: u64, text: &str) -> ProjectionEvent {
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

    fn apply_all(unit: &ContextPressureProjectionUnit, events: &[ProjectionEvent]) -> Value {
        let mut state = unit.initial_state();
        for ev in events {
            state = unit.apply(&state, ev);
        }
        state
    }

    #[test]
    fn empty_log_serves_no_pressure_or_capacity() {
        let unit = ContextPressureProjectionUnit::new();
        assert_eq!(unit.initial_state(), json!({ "surfaceTokens": 0 }));
        assert!(unit.validate_state(&unit.initial_state()));
        assert_eq!(unit.wire_view(&unit.initial_state()), Some(json!({})));
    }

    #[test]
    fn no_zero_pressure_before_a_usage_sample() {
        let unit = ContextPressureProjectionUnit::new();
        let state = apply_all(&unit, &[record_context(0, Some(64_000))]);
        assert_eq!(
            unit.wire_view(&state),
            Some(json!({ "contextWindow": 64_000 }))
        );
    }

    #[test]
    fn pressure_is_prompt_side_and_excludes_output() {
        let unit = ContextPressureProjectionUnit::new();
        let sample = event(
            0,
            "assistant/attempt",
            json!({
                "turn": 1,
                "step": 1,
                "stream": [{
                    "type": "chunk",
                    "chunk": { "type": "usage", "usage": {
                        "inputTokens": 100, "outputTokens": 4000,
                        "cacheReadTokens": 20, "cacheWriteTokens": 5,
                    } },
                }],
            }),
            None,
        );
        let state = apply_all(&unit, &[sample]);
        assert_eq!(
            unit.wire_view(&state),
            Some(json!({ "pressureTokens": 125, "projectedTokens": 125 }))
        );
    }

    #[test]
    fn newest_sample_replaces_pressure() {
        let unit = ContextPressureProjectionUnit::new();
        let events = [
            event(
                0,
                "assistant/attempt",
                json!({
                    "turn": 1, "step": 1,
                    "stream": [{ "type": "chunk", "chunk": { "type": "usage", "usage": { "inputTokens": 100, "outputTokens": 10 } } }],
                }),
                None,
            ),
            event(
                1,
                "assistant/attempt",
                json!({
                    "turn": 2, "step": 1,
                    "stream": [{ "type": "chunk", "chunk": { "type": "usage", "usage": { "inputTokens": 250, "outputTokens": 10 } } }],
                }),
                None,
            ),
        ];
        let state = apply_all(&unit, &events);
        assert_eq!(
            unit.wire_view(&state).unwrap().get("pressureTokens"),
            Some(&json!(250))
        );
    }

    #[test]
    fn capacity_replaces_and_drops_last_wins() {
        let unit = ContextPressureProjectionUnit::new();
        let events = [
            record_context(0, Some(64_000)),
            record_context(1, Some(256_000)),
        ];
        let state = apply_all(&unit, &events);
        assert_eq!(
            unit.wire_view(&state),
            Some(json!({ "contextWindow": 256_000 }))
        );
        // A route advertising no capacity removes the older record.
        let mut state2 = state;
        state2 = unit.apply(&state2, &record_context(2, None));
        assert_eq!(unit.wire_view(&state2), Some(json!({})));
    }

    #[test]
    fn restated_capacity_is_a_noop() {
        let unit = ContextPressureProjectionUnit::new();
        let state = apply_all(&unit, &[record_context(0, Some(64_000))]);
        assert_eq!(unit.apply(&state, &record_context(1, Some(64_000))), state);
        assert_eq!(
            unit.apply(&state, &event(2, "session/end-seed", json!({}), None)),
            state
        );
    }

    #[test]
    fn sample_anchors_before_its_own_event_joins_the_surface() {
        let unit = ContextPressureProjectionUnit::new();
        // question at seq 0 (append), then the assistant answer carries usage.
        let events = [
            append_user(0, "a first question worth a few tokens"),
            append_assistant(1, "an answer of some length", 900, 20, 1, 1),
        ];
        let state = apply_all(&unit, &events);
        let view = unit.wire_view(&state).unwrap();
        assert_eq!(view.get("pressureTokens"), Some(&json!(900)));
        // The assistant message landed after the sample, so the projected
        // figure already shows its price above the 900 anchor.
        let projected = view.get("projectedTokens").unwrap().as_u64().unwrap();
        assert!(
            projected > 900,
            "projected {projected} should exceed the sample"
        );
    }

    #[test]
    fn projected_tokens_track_surface_growth_and_compaction() {
        let unit = ContextPressureProjectionUnit::new();
        let events = [
            append_user(0, "a first question worth a few tokens"),
            append_assistant(1, "an answer of some length", 900, 20, 1, 1),
            append_user(2, "a follow-up question that grows the surface further"),
        ];
        let state = apply_all(&unit, &events);
        let grown = unit
            .wire_view(&state)
            .unwrap()
            .get("projectedTokens")
            .unwrap()
            .as_u64()
            .unwrap();

        // Price the replaced span (seqs 0..=2) exactly like the metering
        // service would: the surface total before compaction.
        let surface = state.get("surfaceTokens").unwrap().as_i64().unwrap();
        let meter = summary_meter(3, 0, 2, &[0, 1, 2], surface as u64);
        let replacement = replace_user(4, 0, 2, "summary");
        let state = unit.apply(&state, &meter);
        // The armed claim alone does not move the published figure.
        assert_eq!(
            unit.wire_view(&state)
                .unwrap()
                .get("projectedTokens")
                .unwrap()
                .as_u64()
                .unwrap(),
            grown
        );
        let state = unit.apply(&state, &replacement);
        let view = unit.wire_view(&state).unwrap();
        // Compaction reports no usage: pressure holds while projection shrinks.
        assert_eq!(view.get("pressureTokens"), Some(&json!(900)));
        let compacted = view.get("projectedTokens").unwrap().as_u64().unwrap();
        assert!(
            compacted < grown,
            "compacted {compacted} should be below {grown}"
        );
    }

    #[test]
    fn unclaimed_replacement_folds_at_zero() {
        let unit = ContextPressureProjectionUnit::new();
        let events = [
            append_user(0, "a question from an unmetered log"),
            event(
                1,
                "assistant/attempt",
                json!({
                    "turn": 1, "step": 1,
                    "stream": [{ "type": "chunk", "chunk": { "type": "usage", "usage": { "inputTokens": 100, "outputTokens": 1 } } }],
                }),
                None,
            ),
        ];
        let state = apply_all(&unit, &events);
        let before = unit.wire_view(&state);
        let state = unit.apply(
            &state,
            &replace_user(2, 0, 0, "summary without a preceding claim"),
        );
        assert_eq!(unit.wire_view(&state), before);
    }

    #[test]
    #[should_panic(expected = "has no adjacent shadow price")]
    fn mismatched_claim_fails_loud() {
        let unit = ContextPressureProjectionUnit::new();
        let events = [
            append_user(0, "first"),
            append_user(1, "last"),
            summary_meter(2, 0, 1, &[0, 1], 20),
        ];
        let state = apply_all(&unit, &events);
        // The replacement names a different range than the armed claim.
        let _ = unit.apply(&state, &replace_user(3, 1, 1, "summary"));
    }

    #[test]
    fn projection_clamps_at_zero() {
        let unit = ContextPressureProjectionUnit::new();
        let long = "a question long enough to outprice the sample".repeat(4);
        let question_price = {
            // seq 0: the long question joins the surface.
            let events = [append_user(0, &long)];
            let state = apply_all(&unit, &events);
            state.get("surfaceTokens").unwrap().as_i64().unwrap()
        };
        let events = [append_user(0, &long), append_assistant(1, "ok", 3, 1, 1, 1)];
        let state = apply_all(&unit, &events);
        // Shadow the whole question span: subtracting its price drives the
        // projection below the tiny sample, so the wire clamps to zero.
        let meter = summary_meter(2, 0, 0, &[0], question_price as u64);
        let replacement = replace_user(3, 0, 0, ".");
        let state = unit.apply(&state, &meter);
        let state = unit.apply(&state, &replacement);
        assert_eq!(
            unit.wire_view(&state).unwrap().get("projectedTokens"),
            Some(&json!(0))
        );
    }

    #[test]
    fn validation_rejects_malformed_states() {
        let unit = ContextPressureProjectionUnit::new();
        assert!(!unit.validate_state(&json!({})));
        assert!(!unit.validate_state(&json!({ "surfaceTokens": -1 })));
        assert!(!unit.validate_state(&json!({ "surfaceTokens": 0, "extra": 1 })));
        assert!(!unit.validate_state(&json!({ "surfaceTokens": 0, "contextWindow": 0 })));
        assert!(unit.validate_state(&json!({
            "surfaceTokens": 0,
            "claim": { "start": 0, "end": 1, "tokens": 5 },
        })));
        assert!(!unit.validate_state(&json!({
            "surfaceTokens": 0,
            "claim": { "start": 0, "end": 1, "tokens": 5, "extra": 1 },
        })));
        assert!(unit.validate_view(&json!({})));
        assert!(unit.validate_view(
            &json!({ "pressureTokens": 1, "projectedTokens": 2, "contextWindow": 3 })
        ));
        assert!(!unit.validate_view(&json!({ "pressureTokens": -1 })));
    }
}
