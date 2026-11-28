//! Constant-size continuation eligibility over the complete durable Session.

use crate::units::u003::wire::SessionWireEvent;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Explicit manual requests use a fixed product policy, independent of automatic retry configuration.
pub const CONTINUABLE_FAILURES: [&str; 6] = [
    "RATE_LIMIT",
    "SERVER",
    "TIMEOUT",
    "TRANSPORT",
    "EMPTY_RESPONSE",
    "STREAM_CLOSED",
];

/// Recoverable manual-continuation facts over admitted user input and empty retry messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContinuationState {
    pub admitted: bool,
    pub failed_attempt: bool,
    /// Ending turn seq eligible for manual continuation; wire-null when absent.
    pub ending: Option<i64>,
}

impl ContinuationState {
    pub const EMPTY: Self = Self {
        admitted: false,
        failed_attempt: false,
        ending: None,
    };
}

/// Validate the durable checkpoint shape (`stateSchema` in the oracle).
pub fn parse_continuation_state(value: Value) -> Result<ContinuationState, String> {
    let state: ContinuationState = serde_json::from_value(value)
        .map_err(|error| format!("invalid continuation state: {error}"))?;
    if let Some(ending) = state.ending {
        validate_seq(ending)
            .map_err(|error| format!("invalid continuation state ending: {error}"))?;
    }
    Ok(state)
}

/// Validate the wire view shape. The schema is a nullable non-negative safe integer.
pub fn parse_continuation_view(value: Value) -> Result<Option<i64>, String> {
    match value {
        Value::Null => Ok(None),
        Value::Number(number) => {
            let ending = number.as_i64().ok_or_else(|| {
                "continuation ending must be a non-negative safe integer".to_owned()
            })?;
            validate_seq(ending)?;
            Ok(Some(ending))
        }
        _ => Err("continuation ending must be a non-negative safe integer or null".to_owned()),
    }
}

fn validate_seq(value: i64) -> Result<(), String> {
    const MAX_SAFE: i64 = 9_007_199_254_740_991;
    if !(0..=MAX_SAFE).contains(&value) {
        return Err("expected a non-negative safe integer".to_owned());
    }
    Ok(())
}

fn object_get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object().and_then(|object| object.get(key))
}

fn is_append_surface_op(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::String(kind)) if kind == "append")
}

/// Pure continuation projection definition. Its key and durable state version
/// are part of the projection registry contract.
#[derive(Clone, Copy, Debug)]
pub struct ContinuationProjection;

impl ContinuationProjection {
    pub const KEY: &'static str = "conversationContinuation";
    pub const STATE_VERSION: u32 = 4;

    pub fn init(&self) -> ContinuationState {
        ContinuationState::EMPTY
    }

    /// Fold one committed event. Unknown/merge-extensible events leave state unchanged.
    pub fn apply(&self, state: ContinuationState, event: &SessionWireEvent) -> ContinuationState {
        match event.event_type.as_str() {
            "turn/start" => ContinuationState::EMPTY,
            "step/start" | "assistant/message" => {
                if state.failed_attempt {
                    ContinuationState {
                        failed_attempt: false,
                        ..state
                    }
                } else {
                    state
                }
            }
            "user/message" => {
                if state.admitted || !is_append_surface_op(event.surface_op.as_ref()) {
                    return state;
                }
                let source_kind =
                    object_get(&event.data, "source").and_then(|source| object_get(source, "kind"));
                let content_len = object_get(&event.data, "content")
                    .and_then(Value::as_array)
                    .map(Vec::len);
                let admitted = match (source_kind.and_then(Value::as_str), content_len) {
                    (Some("user"), Some(len)) => len > 0,
                    (Some("retry"), Some(0)) => true,
                    _ => false,
                };
                if admitted {
                    ContinuationState {
                        admitted: true,
                        ..state
                    }
                } else {
                    state
                }
            }
            "assistant/attempt" => {
                if state.failed_attempt {
                    state
                } else {
                    ContinuationState {
                        failed_attempt: true,
                        ..state
                    }
                }
            }
            "turn/end" => {
                let error_code = object_get(&event.data, "reason")
                    .filter(|reason| {
                        object_get(reason, "kind").and_then(Value::as_str) == Some("error")
                    })
                    .and_then(|reason| object_get(reason, "error"))
                    .and_then(|error| object_get(error, "code"))
                    .and_then(Value::as_str);
                let continuable =
                    error_code.is_some_and(|code| CONTINUABLE_FAILURES.contains(&code));
                if continuable && state.admitted && state.failed_attempt {
                    ContinuationState {
                        ending: Some(event.seq),
                        ..ContinuationState::EMPTY
                    }
                } else {
                    ContinuationState::EMPTY
                }
            }
            _ => state,
        }
    }

    /// Project the wire view (`ending` or null).
    pub fn view(&self, state: ContinuationState) -> Option<i64> {
        state.ending
    }

    /// Fold a complete event suffix from an initial or checkpoint state.
    pub fn fold<'a>(
        &self,
        events: impl IntoIterator<Item = &'a SessionWireEvent>,
    ) -> ContinuationState {
        events
            .into_iter()
            .fold(self.init(), |state, event| self.apply(state, event))
    }
}

/// Access the stateless projection definition.
pub const fn continuation_projection() -> ContinuationProjection {
    ContinuationProjection
}

#[cfg(test)]
mod tests {
    use super::{ContinuationState, continuation_projection, parse_continuation_view};
    use crate::units::u003::wire::SessionWireEvent;
    use serde_json::{Value, json};

    fn event(seq: i64, kind: &str, data: Value) -> SessionWireEvent {
        SessionWireEvent {
            event_type: kind.into(),
            seq,
            time: 0,
            data,
            ignorable: None,
            source_event_seqs: None,
            surface_op: (kind == "user/message").then(|| json!("append")),
        }
    }

    #[test]
    fn offers_manual_continuation_only_after_admitted_input_attempt_and_continuable_error() {
        let projection = continuation_projection();
        let events = vec![
            event(0, "turn/start", json!({"turn":1})),
            event(1, "step/start", json!({"turn":1,"step":1})),
            event(
                2,
                "user/message",
                json!({"content":[{"type":"text","text":"task"}],"source":{"kind":"user"}}),
            ),
            event(3, "assistant/attempt", json!({"turn":1,"step":1})),
            event(
                4,
                "turn/end",
                json!({"turn":1,"reason":{"kind":"error","error":{"code":"TIMEOUT","message":"timeout"}}}),
            ),
        ];
        let state = projection.fold(events.iter());
        assert_eq!(projection.view(state), Some(4));
    }

    #[test]
    fn retry_admission_requires_empty_content() {
        let projection = continuation_projection();
        let user = event(
            1,
            "user/message",
            json!({"content":[],"source":{"kind":"retry"}}),
        );
        assert!(projection.apply(ContinuationState::EMPTY, &user).admitted);
    }

    #[test]
    fn view_schema_is_nullable_nonnegative_integer() {
        assert_eq!(parse_continuation_view(json!(null)), Ok(None));
        assert_eq!(parse_continuation_view(json!(5)), Ok(Some(5)));
        assert!(parse_continuation_view(json!(-1)).is_err());
        assert!(parse_continuation_view(json!("5")).is_err());
    }
}
