//! Pure scalar session-projection folds for token usage, pressure, and context composition.

use std::collections::HashSet;

use dsh_llm_llm::units::u085a::TokenUsage;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::estimate::{estimate_message, estimate_tools_tokens};
use super::event::{
    SessionSeq, TokenMeterEvent, canonical_header_value, derive_event_message, is_surface_event,
    json_safe_u64, parse_token_usage_value, u64_field, usage_of_event,
};

/// One armed shadow price for the immediately following replacement.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShadowPriceClaim {
    pub start: SessionSeq,
    pub end: SessionSeq,
    pub tokens: u64,
}

/// One event's effect on a running surface-token total.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceTokensFold {
    pub delta_tokens: i64,
    pub claim: Option<ShadowPriceClaim>,
}

fn shadow_price_from_data(
    data: &Value,
    include_system_seqs: bool,
) -> Result<(ShadowPriceClaim, Vec<SessionSeq>), String> {
    let range = data
        .get("shadowedRange")
        .ok_or("compaction event requires shadowedRange")?;
    let start =
        u64_field(range, "start").ok_or("compaction shadowedRange requires a safe start")?;
    let end = u64_field(range, "end").ok_or("compaction shadowedRange requires a safe end")?;
    let tokens = u64_field(data, "shadowedTokenCount")
        .ok_or("compaction event requires a safe shadowedTokenCount")?;
    let system_seqs = if include_system_seqs {
        data.get("shadowedSeqs")
            .and_then(Value::as_array)
            .map(|seqs| seqs.iter().filter_map(json_safe_u64).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok((ShadowPriceClaim { start, end, tokens }, system_seqs))
}

/// Fold one committed event onto a running surface-token total.
pub fn fold_surface_projection(
    claim: Option<ShadowPriceClaim>,
    event: &TokenMeterEvent,
) -> Result<SurfaceTokensFold, String> {
    if event.kind == "compaction/summary" || event.kind == "compaction/prune" {
        let (claim, _) = shadow_price_from_data(&event.data, false)?;
        return Ok(SurfaceTokensFold {
            delta_tokens: 0,
            claim: Some(claim),
        });
    }
    if !is_surface_event(event) {
        return Ok(SurfaceTokensFold {
            delta_tokens: 0,
            claim: None,
        });
    }
    let tokens = derive_event_message(event)?.map_or(0, |message| estimate_message(&message));
    let op = event.parsed_surface_op()?.ok_or_else(|| {
        format!(
            "token surface: event at seq {} is missing surfaceOp",
            event.seq
        )
    })?;
    match op {
        super::event::SurfaceOp::Append => Ok(SurfaceTokensFold {
            delta_tokens: tokens as i64,
            claim: None,
        }),
        super::event::SurfaceOp::Replace { start_seq, end_seq } => {
            let Some(claim) = claim else {
                return Ok(SurfaceTokensFold {
                    delta_tokens: 0,
                    claim: None,
                });
            };
            if claim.start != start_seq || claim.end != end_seq {
                return Err(format!(
                    "token surface: replace at seq {} over range {start_seq}-{end_seq} has no adjacent shadow price (armed claim covers {}-{})",
                    event.seq, claim.start, claim.end
                ));
            }
            Ok(SurfaceTokensFold {
                delta_tokens: tokens as i64 - claim.tokens as i64,
                claim: None,
            })
        }
    }
}

/// Durable cumulative provider usage for a complete session log.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageProjection {
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl TokenUsageProjection {
    pub fn zero() -> Self {
        Self::default()
    }

    pub fn from_usage(usage: &TokenUsage) -> Self {
        Self {
            uncached_input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_tokens: usage.cache_read_tokens.unwrap_or(0),
            cache_write_tokens: usage.cache_write_tokens.unwrap_or(0),
        }
    }

    /// Prompt-side provider traffic: input plus cache reads/writes, excluding output.
    pub fn prompt_side_tokens(&self) -> u64 {
        self.uncached_input_tokens
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }

    /// Disjoint bucket sum, with reasoning already included in output.
    pub fn total_tokens(&self) -> u64 {
        self.prompt_side_tokens().saturating_add(self.output_tokens)
    }

    pub fn add_replacing(&self, previous: Option<&Self>, next: &Self) -> Self {
        let replace = |total: u64, previous: u64, next: u64| total - previous + next;
        Self {
            uncached_input_tokens: replace(
                self.uncached_input_tokens,
                previous.map_or(0, |p| p.uncached_input_tokens),
                next.uncached_input_tokens,
            ),
            output_tokens: replace(
                self.output_tokens,
                previous.map_or(0, |p| p.output_tokens),
                next.output_tokens,
            ),
            cache_read_tokens: replace(
                self.cache_read_tokens,
                previous.map_or(0, |p| p.cache_read_tokens),
                next.cache_read_tokens,
            ),
            cache_write_tokens: replace(
                self.cache_write_tokens,
                previous.map_or(0, |p| p.cache_write_tokens),
                next.cache_write_tokens,
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenUsageLast {
    pub turn: u64,
    pub step: u64,
    pub buckets: TokenUsageProjection,
}

/// Internal persisted token-usage fold state.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenUsageState {
    pub totals: TokenUsageProjection,
    pub last: Option<TokenUsageLast>,
}

impl Default for TokenUsageState {
    fn default() -> Self {
        Self {
            totals: TokenUsageProjection::zero(),
            last: None,
        }
    }
}

fn parse_usage(value: &Value) -> Option<TokenUsage> {
    parse_token_usage_value(value)
}

fn turn_step(data: &Value) -> Option<(u64, u64)> {
    Some((u64_field(data, "turn")?, u64_field(data, "step")?))
}

/// Token-usage projection fold: replace samples inside one attempt and close
/// the replacement slot when `llm/retry-started` opens another billed attempt.
pub fn apply_token_usage_projection(
    state: &TokenUsageState,
    event: &TokenMeterEvent,
) -> TokenUsageState {
    if event.kind == "llm/retry-started" {
        let Some((turn, step)) = turn_step(&event.data) else {
            return state.clone();
        };
        return if state
            .last
            .is_some_and(|last| last.turn == turn && last.step == step)
        {
            TokenUsageState {
                totals: state.totals,
                last: None,
            }
        } else {
            state.clone()
        };
    }
    if event.kind != "assistant/message" && event.kind != "assistant/attempt" {
        return state.clone();
    }
    let Some(sample) = usage_of_event(event).and_then(|usage| parse_usage(&usage)) else {
        return state.clone();
    };
    let Some((turn, step)) = turn_step(&event.data) else {
        return state.clone();
    };
    let buckets = TokenUsageProjection::from_usage(&sample);
    let previous = state
        .last
        .and_then(|last| (last.turn == turn && last.step == step).then_some(last.buckets));
    if previous == Some(buckets) {
        return state.clone();
    }
    TokenUsageState {
        totals: state.totals.add_replacing(previous.as_ref(), &buckets),
        last: Some(TokenUsageLast {
            turn,
            step,
            buckets,
        }),
    }
}

fn object_keys_exact(value: &Value, keys: &[&str]) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
}

fn object_keys_allowed(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    required.iter().all(|key| object.contains_key(*key))
        && object
            .keys()
            .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
}

fn json_nonnegative_u64(value: &Value) -> Option<u64> {
    if let Some(number) = value.as_u64() {
        return Some(number);
    }
    let number = value.as_f64()?;
    (number.is_finite() && number.fract() == 0.0 && number >= 0.0 && number <= u64::MAX as f64)
        .then_some(number as u64)
}

fn nonnegative_integer(value: &Value) -> bool {
    json_nonnegative_u64(value).is_some()
}

fn positive_integer(value: &Value) -> bool {
    json_nonnegative_u64(value).is_some_and(|number| number > 0)
}

fn session_seq_integer(value: &Value) -> bool {
    json_safe_u64(value).is_some()
}

fn valid_usage_projection_value(value: &Value) -> bool {
    object_keys_exact(
        value,
        &[
            "uncachedInputTokens",
            "outputTokens",
            "cacheReadTokens",
            "cacheWriteTokens",
        ],
    ) && [
        "uncachedInputTokens",
        "outputTokens",
        "cacheReadTokens",
        "cacheWriteTokens",
    ]
    .iter()
    .all(|key| nonnegative_integer(&value[key]))
}

/// Validate the strict persisted tokenUsage checkpoint shape.
pub fn validate_token_usage_state(value: &Value) -> bool {
    if !object_keys_exact(value, &["totals", "last"])
        || !valid_usage_projection_value(&value["totals"])
    {
        return false;
    }
    match &value["last"] {
        Value::Null => true,
        last @ Value::Object(_) => {
            object_keys_exact(last, &["turn", "step", "buckets"])
                && nonnegative_integer(&last["turn"])
                && nonnegative_integer(&last["step"])
                && valid_usage_projection_value(&last["buckets"])
        }
        _ => false,
    }
}

fn valid_shadow_claim(value: &Value) -> bool {
    object_keys_exact(value, &["start", "end", "tokens"])
        && session_seq_integer(&value["start"])
        && session_seq_integer(&value["end"])
        && nonnegative_integer(&value["tokens"])
}

/// Validate the strict persisted contextPressure checkpoint shape.
pub fn validate_context_pressure_state(value: &Value) -> bool {
    if !object_keys_allowed(
        value,
        &["surfaceTokens"],
        &[
            "contextWindow",
            "pressureTokens",
            "sampledSurfaceTokens",
            "claim",
        ],
    ) || !nonnegative_integer(&value["surfaceTokens"])
    {
        return false;
    }
    if let Some(window) = value.get("contextWindow") {
        if !positive_integer(window) {
            return false;
        }
    }
    for key in ["pressureTokens", "sampledSurfaceTokens"] {
        if let Some(number) = value.get(key) {
            if !nonnegative_integer(number) {
                return false;
            }
        }
    }
    if let Some(claim) = value.get("claim") {
        if !valid_shadow_claim(claim) {
            return false;
        }
    }
    true
}

fn valid_breakdown_value(value: &Value) -> bool {
    object_keys_exact(value, &["systemTokens", "toolsTokens", "messageTokens"])
        && ["systemTokens", "toolsTokens", "messageTokens"]
            .iter()
            .all(|key| nonnegative_integer(&value[key]))
}

fn valid_system_node(value: &Value) -> bool {
    object_keys_exact(value, &["seq", "tokens"])
        && session_seq_integer(&value["seq"])
        && nonnegative_integer(&value["tokens"])
}

fn valid_breakdown_claim(value: &Value) -> bool {
    object_keys_exact(value, &["start", "end", "tokens", "systemSeqs"])
        && session_seq_integer(&value["start"])
        && session_seq_integer(&value["end"])
        && nonnegative_integer(&value["tokens"])
        && value["systemSeqs"]
            .as_array()
            .is_some_and(|seqs| seqs.iter().all(session_seq_integer))
}

/// Validate the strict persisted contextBreakdown checkpoint shape.
pub fn validate_context_breakdown_state(value: &Value) -> bool {
    object_keys_allowed(
        value,
        &["systems", "surfaceTokens", "breakdown"],
        &["claim"],
    ) && value["systems"]
        .as_array()
        .is_some_and(|systems| systems.iter().all(valid_system_node))
        && nonnegative_integer(&value["surfaceTokens"])
        && valid_breakdown_value(&value["breakdown"])
        && value.get("claim").is_none_or(valid_breakdown_claim)
}

/// Validate the strict public tokenUsage wire view.
pub fn validate_token_usage_view(value: &Value) -> bool {
    valid_usage_projection_value(value)
}

/// Validate the strict public contextPressure wire view.
pub fn validate_context_pressure_view(value: &Value) -> bool {
    if !object_keys_allowed(
        value,
        &[],
        &["pressureTokens", "projectedTokens", "contextWindow"],
    ) {
        return false;
    }
    if let Some(window) = value.get("contextWindow") {
        if !positive_integer(window) {
            return false;
        }
    }
    for key in ["pressureTokens", "projectedTokens"] {
        if let Some(number) = value.get(key) {
            if !nonnegative_integer(number) {
                return false;
            }
        }
    }
    true
}

/// Validate the strict public contextBreakdown wire view.
pub fn validate_context_breakdown_view(value: &Value) -> bool {
    valid_breakdown_value(value)
}

pub struct TokenUsageProjectionDefinition;

impl TokenUsageProjectionDefinition {
    pub const KEY: &'static str = "tokenUsage";
    pub const STATE_VERSION: u32 = 2;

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

fn prompt_pressure(usage: &TokenUsage) -> u64 {
    usage
        .input_tokens
        .saturating_add(usage.cache_read_tokens.unwrap_or(0))
        .saturating_add(usage.cache_write_tokens.unwrap_or(0))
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

fn add_signed(total: u64, delta: i64) -> u64 {
    if delta >= 0 {
        total.saturating_add(delta as u64)
    } else {
        total.saturating_sub(delta.unsigned_abs())
    }
}

/// Context-pressure fold. Usage samples are stamped before the same assistant
/// event joins the surface, so they anchor against the prompt surface the request saw.
pub fn apply_context_pressure_projection(
    state: &ContextPressureState,
    event: &TokenMeterEvent,
) -> Result<ContextPressureState, String> {
    let fold = fold_surface_projection(state.claim, event)?;
    let mut next = state.clone();
    if event.kind == "request/context" {
        let context_window = u64_field(&event.data, "contextWindow").filter(|value| *value > 0);
        if context_window != next.context_window {
            next.context_window = context_window;
        }
    }
    if let Some(usage) = usage_of_event(event).and_then(|usage| parse_usage(&usage)) {
        let pressure_tokens = prompt_pressure(&usage);
        if Some(pressure_tokens) != next.pressure_tokens
            || next.sampled_surface_tokens != Some(next.surface_tokens)
        {
            next.pressure_tokens = Some(pressure_tokens);
            next.sampled_surface_tokens = Some(next.surface_tokens);
        }
    }
    if fold.delta_tokens != 0 {
        next.surface_tokens = add_signed(next.surface_tokens, fold.delta_tokens);
    }
    if state.claim.is_none() && fold.claim.is_none() {
        return Ok(next);
    }
    next.claim = fold.claim;
    Ok(next)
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
    let projected_tokens = match (state.pressure_tokens, state.sampled_surface_tokens) {
        (Some(pressure), Some(sampled)) => {
            let projected = pressure as i128 + state.surface_tokens as i128 - sampled as i128;
            Some(u64::try_from(projected.max(0)).unwrap_or(0))
        }
        _ => None,
    };
    ContextPressureProjection {
        pressure_tokens: state.pressure_tokens,
        projected_tokens,
        context_window: state.context_window,
    }
}

pub struct ContextPressureProjectionDefinition;

impl ContextPressureProjectionDefinition {
    pub const KEY: &'static str = "contextPressure";
    pub const STATE_VERSION: u32 = 6;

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
    pub seq: SessionSeq,
    pub tokens: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BreakdownClaim {
    pub start: SessionSeq,
    pub end: SessionSeq,
    pub tokens: u64,
    pub system_seqs: Vec<SessionSeq>,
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

struct SurfaceTotals {
    systems: Vec<SystemTokenNode>,
    surface_tokens: i128,
}

fn place_surface_event(
    state: &ContextBreakdownState,
    claim: Option<&BreakdownClaim>,
    event: &TokenMeterEvent,
    tokens: u64,
) -> Result<SurfaceTotals, String> {
    let op = event.parsed_surface_op()?.ok_or_else(|| {
        format!(
            "context breakdown: event at seq {} is missing surfaceOp",
            event.seq
        )
    })?;
    let node = SystemTokenNode {
        seq: event.seq,
        tokens,
    };
    let is_system = event.kind == "system/message";
    match op {
        super::event::SurfaceOp::Append => {
            let systems = if is_system {
                let mut systems = state.systems.clone();
                systems.push(node);
                systems
            } else {
                state.systems.clone()
            };
            Ok(SurfaceTotals {
                systems,
                surface_tokens: state.surface_tokens as i128 + tokens as i128,
            })
        }
        super::event::SurfaceOp::Replace { start_seq, end_seq } => {
            if let Some(claim) = claim {
                if claim.start != start_seq || claim.end != end_seq {
                    return Err(format!(
                        "context breakdown: replace at seq {} over range {start_seq}-{end_seq} has no adjacent shadow price (armed claim covers {}-{})",
                        event.seq, claim.start, claim.end
                    ));
                }
                if is_system {
                    return Err(format!(
                        "context breakdown: replace at seq {} puts a system message in place of a metered range; its order among the surviving system prompts is unknown",
                        event.seq
                    ));
                }
                let shadowed: HashSet<_> = claim.system_seqs.iter().copied().collect();
                return Ok(SurfaceTotals {
                    systems: state
                        .systems
                        .iter()
                        .copied()
                        .filter(|system| !shadowed.contains(&system.seq))
                        .collect(),
                    surface_tokens: state.surface_tokens as i128 + tokens as i128
                        - claim.tokens as i128,
                });
            }
            let index = if start_seq == end_seq {
                state
                    .systems
                    .iter()
                    .position(|system| system.seq == start_seq)
            } else {
                None
            };
            let Some(index) = index else {
                return Ok(SurfaceTotals {
                    systems: state.systems.clone(),
                    surface_tokens: state.surface_tokens as i128,
                });
            };
            let replaced = state.systems[index];
            let systems = if is_system {
                let mut systems = state.systems.clone();
                systems[index] = node;
                systems
            } else {
                let mut systems = state.systems.clone();
                systems.remove(index);
                systems
            };
            Ok(SurfaceTotals {
                systems,
                surface_tokens: state.surface_tokens as i128 + tokens as i128
                    - replaced.tokens as i128,
            })
        }
    }
}

fn with_totals(mut state: ContextBreakdownState, totals: SurfaceTotals) -> ContextBreakdownState {
    let surface_tokens = u64::try_from(totals.surface_tokens.max(0)).unwrap_or(0);
    let system_tokens: u64 = totals.systems.iter().map(|system| system.tokens).sum();
    let message_tokens = surface_tokens.saturating_sub(system_tokens);
    if system_tokens != state.breakdown.system_tokens
        || message_tokens != state.breakdown.message_tokens
    {
        state.breakdown = ContextBreakdownProjection {
            system_tokens,
            tools_tokens: state.breakdown.tools_tokens,
            message_tokens,
        };
    }
    state.systems = totals.systems;
    state.surface_tokens = surface_tokens;
    state
}

fn compaction_breakdown_claim(
    state: &ContextBreakdownState,
    data: &Value,
) -> Result<BreakdownClaim, String> {
    let (scalar, shadowed_seqs) = shadow_price_from_data(data, true)?;
    let shadowed: HashSet<_> = shadowed_seqs.into_iter().collect();
    Ok(BreakdownClaim {
        start: scalar.start,
        end: scalar.end,
        tokens: scalar.tokens,
        system_seqs: state
            .systems
            .iter()
            .filter(|system| shadowed.contains(&system.seq))
            .map(|system| system.seq)
            .collect(),
    })
}

/// Context-composition projection fold. Claims price only their immediately
/// following event; every other event first expires an armed claim.
pub fn apply_context_breakdown_projection(
    state: &ContextBreakdownState,
    event: &TokenMeterEvent,
) -> Result<ContextBreakdownState, String> {
    if event.kind == "compaction/summary" || event.kind == "compaction/prune" {
        let mut next = state.clone();
        next.claim = Some(compaction_breakdown_claim(state, &event.data)?);
        return Ok(next);
    }
    let original_claim = state.claim.clone();
    let mut unclaimed = state.clone();
    unclaimed.claim = None;
    if event.kind == "request/header" {
        let header = event.data.get("header").ok_or_else(|| {
            format!(
                "context breakdown: request/header at seq {} requires header",
                event.seq
            )
        })?;
        let header = canonical_header_value(header)?;
        let tools_tokens = estimate_tools_tokens(Some(&header));
        if tools_tokens != unclaimed.breakdown.tools_tokens {
            unclaimed.breakdown.tools_tokens = tools_tokens;
        }
        return Ok(unclaimed);
    }
    if !is_surface_event(event) {
        return Ok(unclaimed);
    }
    let tokens = derive_event_message(event)?.map_or(0, |message| estimate_message(&message));
    let totals = place_surface_event(&unclaimed, original_claim.as_ref(), event, tokens)?;
    Ok(with_totals(unclaimed, totals))
}

pub struct ContextBreakdownProjectionDefinition;

impl ContextBreakdownProjectionDefinition {
    pub const KEY: &'static str = "contextBreakdown";
    pub const STATE_VERSION: u32 = 7;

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
    use super::*;
    use serde_json::json;

    fn user(seq: u64, text: &str) -> TokenMeterEvent {
        TokenMeterEvent::new(
            "user/message",
            seq,
            json!({
                "id": format!("u{seq}"),
                "role": "user",
                "content": [{"type":"text","text":text}],
                "source": {"kind":"user"}
            }),
        )
        .surface(super::super::event::SurfaceOp::Append)
    }

    fn system(seq: u64, text: &str, op: super::super::event::SurfaceOp) -> TokenMeterEvent {
        TokenMeterEvent::new(
            "system/message",
            seq,
            json!({
                "turn": 1,
                "step": 1,
                "message": {
                    "id": format!("s{seq}"),
                    "role": "system",
                    "content": [{"type":"text","text":text}],
                    "source": {"kind":"system-prompt"}
                }
            }),
        )
        .surface(op)
    }

    fn usage_event(seq: u64, usage: Value) -> TokenMeterEvent {
        TokenMeterEvent::new(
            "assistant/attempt",
            seq,
            json!({
                "turn":1,
                "step":1,
                "stream":[{"type":"chunk","time":0,"chunk":{"type":"usage","usage":usage}}]
            }),
        )
    }

    #[test]
    fn token_usage_replaces_same_step_and_dedupes_identical_final_usage() {
        let usage =
            json!({"inputTokens":10,"outputTokens":4,"cacheReadTokens":7,"cacheWriteTokens":2});
        let mut state = TokenUsageProjectionDefinition::init();
        state = apply_token_usage_projection(&state, &usage_event(0, usage.clone()));
        let once = state;
        state = apply_token_usage_projection(&once, &usage_event(1, usage));
        assert_eq!(state, once);
        assert_eq!(
            TokenUsageProjectionDefinition::view(&state).uncached_input_tokens,
            10
        );
    }

    #[test]
    fn pressure_stamps_usage_before_the_assistant_joins_surface() {
        let mut state = ContextPressureProjectionDefinition::init();
        state = apply_context_pressure_projection(&state, &user(0, "abcd")).unwrap();
        let mut data = json!({
            "turn":1,
            "step":1,
            "stream":[],
            "usage":{"inputTokens":100,"outputTokens":10},
            "message":{
                "id":"a1","role":"assistant",
                "content":[{"type":"text","text":"abcd"}],
                "source":{"kind":"model","provider":"mock","model":"mock"}
            }
        });
        let event = TokenMeterEvent::new("assistant/message", 1, data.clone())
            .surface(super::super::event::SurfaceOp::Append);
        state = apply_context_pressure_projection(&state, &event).unwrap();
        let view = context_pressure_view(&state);
        assert_eq!(view.pressure_tokens, Some(100));
        // user 9 + assistant 9 over the pre-assistant sample.
        assert_eq!(view.projected_tokens, Some(109));
        data.as_object_mut().unwrap().remove("usage");
    }

    #[test]
    fn breakdown_tracks_system_rewrites_and_metered_compaction() {
        let mut state = ContextBreakdownProjectionDefinition::init();
        state = apply_context_breakdown_projection(
            &state,
            &system(0, "You are terse.", super::super::event::SurfaceOp::Append),
        )
        .unwrap();
        assert_eq!(state.breakdown.system_tokens, 8);
        state = apply_context_breakdown_projection(&state, &user(1, "abcdefgh")).unwrap();
        assert_eq!(state.breakdown.message_tokens, 10);
        let rewritten = system(
            2,
            "You are verbose.",
            super::super::event::SurfaceOp::Replace {
                start_seq: 0,
                end_seq: 0,
            },
        );
        state = apply_context_breakdown_projection(&state, &rewritten).unwrap();
        assert_eq!(state.breakdown.system_tokens, 8);
        assert_eq!(state.breakdown.message_tokens, 10);

        let meter = TokenMeterEvent::new(
            "compaction/summary",
            3,
            json!({
                "shadowedRange":{"start":1,"end":1},
                "shadowedSeqs":[1],
                "shadowedTokenCount":10
            }),
        );
        state = apply_context_breakdown_projection(&state, &meter).unwrap();
        assert!(state.claim.is_some());
        let replacement = TokenMeterEvent::new(
            "user/message",
            4,
            json!({
                "id":"u4","role":"user",
                "content":[{"type":"text","text":"abcd"}],
                "source":{"kind":"user"}
            }),
        )
        .surface(super::super::event::SurfaceOp::Replace {
            start_seq: 1,
            end_seq: 1,
        });
        state = apply_context_breakdown_projection(&state, &replacement).unwrap();
        assert_eq!(state.breakdown.message_tokens, 9);
        assert!(state.claim.is_none());
    }

    #[test]
    fn checkpoint_validators_reject_extra_and_missing_fields() {
        let usage = serde_json::to_value(TokenUsageProjectionDefinition::init()).unwrap();
        assert!(validate_token_usage_state(&usage));
        let mut bad = usage.clone();
        bad.as_object_mut()
            .unwrap()
            .insert("surface".into(), json!([]));
        assert!(!validate_token_usage_state(&bad));

        let pressure = serde_json::to_value(ContextPressureProjectionDefinition::init()).unwrap();
        assert!(validate_context_pressure_state(&pressure));
        let breakdown = serde_json::to_value(ContextBreakdownProjectionDefinition::init()).unwrap();
        assert!(validate_context_breakdown_state(&breakdown));
    }
}
