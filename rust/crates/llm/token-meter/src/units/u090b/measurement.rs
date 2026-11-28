//! Fixed-size measurement recovery facts and their invalidating replay fold.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::estimate::{ROLE_OVERHEAD, estimate_content, estimate_message};
use super::event::{
    SessionSeq, TokenMeterEvent, assemble_stream_blocks, canonical_header_value,
    derive_event_message, format_js_number, json_safe_u64, numeric_field,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct StepCoordinates {
    pub turn: f64,
    pub step: f64,
}

/// Latest successful call's usage facts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeasurementAnchor {
    pub header_seq: Option<SessionSeq>,
    pub assistant_tokens: u64,
    /// Provider usage exactly as recorded, including provider-specific fields.
    /// `None` serializes as the TypeScript `null` usage slot.
    pub usage: Option<Value>,
}

/// One header reference, one open step, and the latest successful call's facts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeasurementState {
    pub header_seq: Option<SessionSeq>,
    pub step_start: Option<StepCoordinates>,
    pub anchor: Option<MeasurementAnchor>,
    pub invalid_seq: Option<SessionSeq>,
}

impl Default for MeasurementState {
    fn default() -> Self {
        Self {
            header_seq: None,
            step_start: None,
            anchor: None,
            invalid_seq: None,
        }
    }
}

fn required_number(data: &Value, key: &str, event: &TokenMeterEvent) -> Result<f64, String> {
    numeric_field(data, key).ok_or_else(|| {
        format!(
            "token meter: {} at seq {} requires numeric {key}",
            event.kind, event.seq
        )
    })
}

fn same_step(left: StepCoordinates, turn: f64, step: f64) -> bool {
    left.turn == turn && left.step == step
}

fn explicit_usage(data: &Value) -> Option<Value> {
    data.as_object()
        .and_then(|object| object.get("usage"))
        .cloned()
}

fn stream_values(data: &Value, event: &TokenMeterEvent) -> Result<Vec<Value>, String> {
    data.get("stream")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| {
            format!(
                "token meter: assistant/message at seq {} requires a compact stream array",
                event.seq
            )
        })
}

/// Advance one measurement prefix without mutating its previous state.
pub fn advance_measurement(
    state: &MeasurementState,
    event: &TokenMeterEvent,
) -> Result<MeasurementState, String> {
    let mut next = state.clone();
    match event.kind.as_str() {
        "request/header" => {
            let header = event.data.get("header").ok_or_else(|| {
                format!(
                    "token meter: request/header at seq {} requires header",
                    event.seq
                )
            })?;
            canonical_header_value(header)?;
            next.header_seq = Some(event.seq);
        }
        "step/start" => {
            let turn = required_number(&event.data, "turn", event)?;
            let step = required_number(&event.data, "step", event)?;
            if let Some(open) = state.step_start {
                return Err(format!(
                    "token meter: step/start at seq {} arrived before turn {}/step {} ended",
                    event.seq,
                    format_js_number(open.turn),
                    format_js_number(open.step)
                ));
            }
            next.step_start = Some(StepCoordinates { turn, step });
        }
        "step/end" => {
            let turn = required_number(&event.data, "turn", event)?;
            let step = required_number(&event.data, "step", event)?;
            if state
                .step_start
                .is_none_or(|open| !same_step(open, turn, step))
            {
                return Err(format!(
                    "token meter: step/end at seq {} has no matching step/start event",
                    event.seq
                ));
            }
            next.step_start = None;
        }
        "assistant/message" => {
            let turn = required_number(&event.data, "turn", event)?;
            let step = required_number(&event.data, "step", event)?;
            if state
                .step_start
                .is_none_or(|open| !same_step(open, turn, step))
            {
                return Err(format!(
                    "token meter: assistant/message at seq {} has no matching step/start event",
                    event.seq
                ));
            }
            let usage = explicit_usage(&event.data);
            let mut assistant_usage = None;
            let assistant_tokens = if usage.is_some() && state.header_seq.is_some() {
                let stream = stream_values(&event.data, event)?;
                let content = assemble_stream_blocks(&stream)?;
                assistant_usage = usage;
                if content.is_empty() {
                    0
                } else {
                    estimate_content(&content) + ROLE_OVERHEAD
                }
            } else {
                match derive_event_message(event)? {
                    None => 0,
                    Some(message) => estimate_message(&message),
                }
            };
            next.anchor = Some(MeasurementAnchor {
                header_seq: state.header_seq,
                assistant_tokens,
                usage: assistant_usage,
            });
        }
        _ => {}
    }
    Ok(next)
}

/// Projection-fold wrapper: retain the first invalid position and freeze there,
/// while unrelated projection units continue to advance.
pub fn apply_measurement_projection(
    state: &MeasurementState,
    event: &TokenMeterEvent,
) -> MeasurementState {
    if state.invalid_seq.is_some() {
        return state.clone();
    }
    match advance_measurement(state, event) {
        Ok(next) => next,
        Err(_) => MeasurementState {
            invalid_seq: Some(event.seq),
            ..state.clone()
        },
    }
}

fn exact_object_keys(value: &Value, keys: &[&str]) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
}

fn valid_seq(value: &Value) -> bool {
    json_safe_u64(value).is_some()
}

fn valid_nullable_seq(value: &Value) -> bool {
    value.is_null() || valid_seq(value)
}

fn valid_count(value: &Value) -> bool {
    value.is_number()
}

fn valid_usage(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if !object.get("inputTokens").is_some_and(valid_count)
        || !object.get("outputTokens").is_some_and(valid_count)
    {
        return false;
    }
    for key in [
        "totalTokens",
        "cacheReadTokens",
        "cacheWriteTokens",
        "reasoningTokens",
    ] {
        if let Some(entry) = object.get(key)
            && !valid_count(entry)
        {
            return false;
        }
    }
    true
}

/// Validate the strict persisted measurement-state shape (the zod state schema analogue).
pub fn validate_measurement_state(value: &Value) -> bool {
    if !exact_object_keys(value, &["headerSeq", "stepStart", "anchor", "invalidSeq"]) {
        return false;
    }
    if !valid_nullable_seq(&value["headerSeq"]) || !valid_nullable_seq(&value["invalidSeq"]) {
        return false;
    }
    match &value["stepStart"] {
        Value::Null => {}
        step @ Value::Object(_) => {
            if !exact_object_keys(step, &["turn", "step"])
                || !valid_count(&step["turn"])
                || !valid_count(&step["step"])
            {
                return false;
            }
        }
        _ => return false,
    }
    match &value["anchor"] {
        Value::Null => true,
        anchor @ Value::Object(_) => {
            exact_object_keys(anchor, &["headerSeq", "assistantTokens", "usage"])
                && valid_nullable_seq(&anchor["headerSeq"])
                && valid_count(&anchor["assistantTokens"])
                && (anchor["usage"].is_null() || valid_usage(&anchor["usage"]))
        }
        _ => false,
    }
}

/// Host-only measurement projection metadata and behavior.
pub struct MeasurementProjectionDefinition;

impl MeasurementProjectionDefinition {
    pub const KEY: &'static str = "tokenMeasurement";
    pub const STATE_VERSION: u32 = 2;

    pub fn init() -> MeasurementState {
        MeasurementState::default()
    }

    pub fn apply(state: &MeasurementState, event: &TokenMeterEvent) -> MeasurementState {
        apply_measurement_projection(state, event)
    }

    pub fn validate_state(value: &Value) -> bool {
        validate_measurement_state(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(kind: &str, seq: u64, data: Value) -> TokenMeterEvent {
        TokenMeterEvent::new(kind, seq, data)
    }

    #[test]
    fn rejects_overlapping_steps_with_exact_diagnostic() {
        let mut state = MeasurementState::default();
        state = advance_measurement(&state, &event("step/start", 0, json!({"turn":1,"step":1})))
            .unwrap();
        let error =
            advance_measurement(&state, &event("step/start", 1, json!({"turn":1,"step":2})))
                .unwrap_err();
        assert_eq!(
            error,
            "token meter: step/start at seq 1 arrived before turn 1/step 1 ended"
        );
    }

    #[test]
    fn invalid_projection_freezes_at_first_bad_position() {
        let state = MeasurementState::default();
        let bad = event("step/end", 3, json!({"turn":1,"step":1}));
        let invalid = apply_measurement_projection(&state, &bad);
        assert_eq!(invalid.invalid_seq, Some(3));
        let later = event("step/start", 4, json!({"turn":2,"step":1}));
        assert_eq!(apply_measurement_projection(&invalid, &later), invalid);
    }
    #[test]
    fn state_schema_round_trips_loose_provider_usage_and_rejects_cache_keys() {
        let state = json!({
            "headerSeq": null,
            "stepStart": null,
            "anchor": {
                "headerSeq": null,
                "assistantTokens": 0,
                "usage": {"inputTokens":1000,"outputTokens":-1,"providerDetail":{"total":7}}
            },
            "invalidSeq": null
        });
        assert!(validate_measurement_state(&state));
        let mut cached = json!({
            "headerSeq": null,
            "stepStart": null,
            "anchor": null,
            "invalidSeq": null,
            "surface": []
        });
        assert!(!validate_measurement_state(&cached));
        cached.as_object_mut().unwrap().remove("surface");
        cached["headerSeq"] = json!(-1);
        assert!(!validate_measurement_state(&cached));
    }
}
