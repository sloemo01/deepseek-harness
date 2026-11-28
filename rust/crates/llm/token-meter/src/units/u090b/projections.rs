//! Consumer-facing token projection vocabulary backed by the canonical oracle folds.
//!
//! The fold implementations live in the crate-root `usage_projection`,
//! `pressure_projection`, `surface_projection`, and `breakdown_projection`
//! modules. This module intentionally contains only serde adapters and the
//! typed structs consumed by the token meter and client UI.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use super::event::TokenMeterEvent;

pub use crate::surface_projection::{ShadowPriceClaim, SurfaceTokensFold};
pub use crate::usage_projection::{TokenUsageLast, TokenUsageState};

/// Durable cumulative provider usage for a complete session log.
pub type TokenUsageProjection = crate::usage_projection::TokenUsageBuckets;

/// Fold one committed event onto a running surface-token total.
pub fn fold_surface_projection(
    claim: Option<ShadowPriceClaim>,
    event: &TokenMeterEvent,
) -> Result<SurfaceTokensFold, String> {
    crate::surface_projection::fold_surface_projection(claim.as_ref(), event)
}

fn encode<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn decode_or<T: DeserializeOwned>(value: Value, fallback: T) -> T {
    serde_json::from_value(value).unwrap_or(fallback)
}

fn decode_result<T: DeserializeOwned>(value: Value, what: &str) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("invalid {what}: {error}"))
}

/// Token-usage projection fold: replace samples inside one attempt and close
/// the replacement slot when `llm/retry-started` opens another billed attempt.
pub fn apply_token_usage_projection(
    state: &TokenUsageState,
    event: &TokenMeterEvent,
) -> TokenUsageState {
    let unit = crate::usage_projection::token_usage_projection_definition();
    let next = unit.apply(&encode(state), event);
    decode_or(next, state.clone())
}

/// Validate the strict persisted tokenUsage checkpoint shape.
pub fn validate_token_usage_state(value: &Value) -> bool {
    crate::usage_projection::token_usage_projection_definition().validate_state(value)
}

/// Validate the strict public tokenUsage wire view.
pub fn validate_token_usage_view(value: &Value) -> bool {
    crate::usage_projection::token_usage_projection_definition().validate_view(value)
}

pub struct TokenUsageProjectionDefinition;

impl TokenUsageProjectionDefinition {
    pub const KEY: &'static str = crate::usage_projection::TOKEN_USAGE_PROJECTION_KEY;
    pub const STATE_VERSION: u32 = crate::usage_projection::TOKEN_USAGE_STATE_VERSION;

    pub fn init() -> TokenUsageState {
        TokenUsageState::default()
    }

    pub fn apply(state: &TokenUsageState, event: &TokenMeterEvent) -> TokenUsageState {
        apply_token_usage_projection(state, event)
    }

    pub fn view(state: &TokenUsageState) -> TokenUsageProjection {
        state.totals
    }

    pub fn validate_state(value: &Value) -> bool {
        validate_token_usage_state(value)
    }

    pub fn validate_view(value: &Value) -> bool {
        validate_token_usage_view(value)
    }
}

/// Host fold state for provider pressure and surface adjustments.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextPressureState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_tokens: Option<u64>,
    pub surface_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampled_surface_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<ShadowPriceClaim>,
}

impl ContextPressureState {
    pub fn init() -> Self {
        Self {
            surface_tokens: 0,
            ..Self::default()
        }
    }
}

/// Context-pressure fold. Usage samples are stamped before the same assistant
/// event joins the surface, so they anchor against the prompt surface the request saw.
pub fn apply_context_pressure_projection(
    state: &ContextPressureState,
    event: &TokenMeterEvent,
) -> Result<ContextPressureState, String> {
    let unit = crate::pressure_projection::context_pressure_projection_definition();
    let next = unit.try_apply(&encode(state), event)?;
    decode_result(next, "contextPressure state")
}

/// Client-safe context occupancy projection.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextPressureProjection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pressure_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub projected_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

pub fn context_pressure_view(state: &ContextPressureState) -> ContextPressureProjection {
    let unit = crate::pressure_projection::context_pressure_projection_definition();
    unit.wire_view(&encode(state))
        .and_then(|view| serde_json::from_value(view).ok())
        .unwrap_or_default()
}

/// Validate the strict persisted contextPressure checkpoint shape.
pub fn validate_context_pressure_state(value: &Value) -> bool {
    crate::pressure_projection::context_pressure_projection_definition().validate_state(value)
}

/// Validate the strict public contextPressure wire view.
pub fn validate_context_pressure_view(value: &Value) -> bool {
    crate::pressure_projection::context_pressure_projection_definition().validate_view(value)
}

pub struct ContextPressureProjectionDefinition;

impl ContextPressureProjectionDefinition {
    pub const KEY: &'static str = crate::pressure_projection::CONTEXT_PRESSURE_PROJECTION_KEY;
    pub const STATE_VERSION: u32 = crate::pressure_projection::CONTEXT_PRESSURE_STATE_VERSION;

    pub fn init() -> ContextPressureState {
        ContextPressureState::init()
    }

    pub fn apply(
        state: &ContextPressureState,
        event: &TokenMeterEvent,
    ) -> Result<ContextPressureState, String> {
        apply_context_pressure_projection(state, event)
    }

    pub fn view(state: &ContextPressureState) -> ContextPressureProjection {
        context_pressure_view(state)
    }

    pub fn validate_state(value: &Value) -> bool {
        validate_context_pressure_state(value)
    }

    pub fn validate_view(value: &Value) -> bool {
        validate_context_pressure_view(value)
    }
}

/// Heuristic system/tools/message composition of the next request.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextBreakdownProjection {
    pub system_tokens: u64,
    pub tools_tokens: u64,
    pub message_tokens: u64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SystemTokenNode {
    pub seq: u64,
    pub tokens: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BreakdownClaim {
    pub start: u64,
    pub end: u64,
    pub tokens: u64,
    pub system_seqs: Vec<u64>,
}

/// Plain-JSON context-breakdown checkpoint.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextBreakdownState {
    pub systems: Vec<SystemTokenNode>,
    pub surface_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<BreakdownClaim>,
    pub breakdown: ContextBreakdownProjection,
}

impl Default for ContextBreakdownState {
    fn default() -> Self {
        Self {
            systems: Vec::new(),
            surface_tokens: 0,
            claim: None,
            breakdown: ContextBreakdownProjection::default(),
        }
    }
}

/// Context-composition projection fold. Claims price only their immediately
/// following event; every other event first expires an armed claim.
pub fn apply_context_breakdown_projection(
    state: &ContextBreakdownState,
    event: &TokenMeterEvent,
) -> Result<ContextBreakdownState, String> {
    let unit = crate::breakdown_projection::context_breakdown_projection_definition();
    let next = unit.try_apply(&encode(state), event)?;
    decode_result(next, "contextBreakdown state")
}

/// Validate the strict persisted contextBreakdown checkpoint shape.
pub fn validate_context_breakdown_state(value: &Value) -> bool {
    crate::breakdown_projection::context_breakdown_projection_definition().validate_state(value)
}

/// Validate the strict public contextBreakdown wire view.
pub fn validate_context_breakdown_view(value: &Value) -> bool {
    crate::breakdown_projection::context_breakdown_projection_definition().validate_view(value)
}

pub struct ContextBreakdownProjectionDefinition;

impl ContextBreakdownProjectionDefinition {
    pub const KEY: &'static str = crate::breakdown_projection::CONTEXT_BREAKDOWN_PROJECTION_KEY;
    pub const STATE_VERSION: u32 = crate::breakdown_projection::CONTEXT_BREAKDOWN_STATE_VERSION;

    pub fn init() -> ContextBreakdownState {
        ContextBreakdownState::default()
    }

    pub fn apply(
        state: &ContextBreakdownState,
        event: &TokenMeterEvent,
    ) -> Result<ContextBreakdownState, String> {
        apply_context_breakdown_projection(state, event)
    }

    pub fn view(state: &ContextBreakdownState) -> ContextBreakdownProjection {
        state.breakdown
    }

    pub fn validate_state(value: &Value) -> bool {
        validate_context_breakdown_state(value)
    }

    pub fn validate_view(value: &Value) -> bool {
        validate_context_breakdown_view(value)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::units::u090b::event::SurfaceOp;

    fn usage_event(seq: u64, input: u64, output: u64) -> TokenMeterEvent {
        TokenMeterEvent::new(
            "assistant/message",
            seq,
            json!({
                "turn": 1,
                "step": 1,
                "usage": { "inputTokens": input, "outputTokens": output },
            }),
        )
    }

    #[test]
    fn typed_usage_adapter_replaces_same_attempt() {
        let mut state = TokenUsageProjectionDefinition::init();
        state = TokenUsageProjectionDefinition::apply(&state, &usage_event(0, 100, 5));
        state = TokenUsageProjectionDefinition::apply(&state, &usage_event(1, 120, 6));
        assert_eq!(state.totals.uncached_input_tokens, 120);
        assert_eq!(state.totals.output_tokens, 6);
    }

    #[test]
    fn typed_pressure_adapter_preserves_sampling_order() {
        let mut state = ContextPressureProjectionDefinition::init();
        let user = TokenMeterEvent::new(
            "user/message",
            0,
            json!({
                "role": "user",
                "content": [{ "type": "text", "text": "abcd" }],
                "source": { "kind": "user" },
            }),
        )
        .surface(SurfaceOp::Append);
        state = ContextPressureProjectionDefinition::apply(&state, &user).unwrap();
        let assistant = TokenMeterEvent::new(
            "assistant/message",
            1,
            json!({
                "turn": 1,
                "step": 1,
                "stream": [],
                "message": {
                    "role": "assistant",
                    "content": [{ "type": "text", "text": "abcd" }],
                    "source": { "kind": "model", "provider": "mock", "model": "mock" },
                },
                "usage": { "inputTokens": 100, "outputTokens": 10 },
            }),
        )
        .surface(SurfaceOp::Append);
        state = ContextPressureProjectionDefinition::apply(&state, &assistant).unwrap();
        let view = ContextPressureProjectionDefinition::view(&state);
        assert_eq!(view.pressure_tokens, Some(100));
        assert_eq!(view.projected_tokens, Some(109));
    }

    #[test]
    fn checkpoint_validation_round_trips_initial_states() {
        let usage = serde_json::to_value(TokenUsageProjectionDefinition::init()).unwrap();
        assert!(TokenUsageProjectionDefinition::validate_state(&usage));
        let pressure = serde_json::to_value(ContextPressureProjectionDefinition::init()).unwrap();
        assert!(ContextPressureProjectionDefinition::validate_state(
            &pressure
        ));
        let breakdown = serde_json::to_value(ContextBreakdownProjectionDefinition::init()).unwrap();
        assert!(ContextBreakdownProjectionDefinition::validate_state(
            &breakdown
        ));
    }
}
