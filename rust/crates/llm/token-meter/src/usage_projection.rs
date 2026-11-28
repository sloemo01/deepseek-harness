//! Owner fold for the `tokenUsage` session projection.
//!
//! Native port of `tokenUsageProjectionDefinition` from
//! `packages/llm/token-meter/src/usage-projection.ts` (state version 2). This
//! module is the fold OWNER. It is deliberately independent of the
//! session-projection crate so the integration layer can depend on this crate
//! without a package cycle; `SessionProjectionRuntime` adapts the plain-JSON
//! unit methods below onto the central registry contract.
//!
//! Behavioral contract (oracle-faithful):
//! - Each durable Assistant settlement (`assistant/message` or
//!   `assistant/attempt`) contributes the usage sample of its attempt: the
//!   whole-value `data.usage` of `assistant/message` when present, otherwise
//!   the LAST `usage` chunk embedded in the compact stream records (scanning
//!   backwards, only raw `chunk` records count — packed records are skipped).
//! - Samples are keyed by `(turn, step)`: a second sample for the same slot
//!   REPLACES the first in the running totals rather than adding to them.
//! - `llm/retry-started` closes the replacement slot for its `(turn, step)`,
//!   so the retried attempt's sample adds to the total instead of replacing.
//! - A replacement carrying byte-identical buckets is a no-op (the TypeScript
//!   `bucketsEqual` early return).
//!
//! Evidence-backed deviations from the TypeScript fold:
//! - Token counts are u64. The zod state schema already requires non-negative
//!   integers, and the fold invariant (a replacement subtracts exactly what
//!   the same slot previously added) keeps totals non-negative for every
//!   reachable sequence. Saturating subtraction is used so a malformed
//!   durable log can never panic the fold; unreachable-in-practice negative
//!   intermediate results clamp to zero instead of going negative as JS
//!   numbers would.
//! - A usage payload whose `inputTokens`/`outputTokens` are absent or not
//!   non-negative integers is treated as no sample. The TypeScript fold would
//!   poison its state with NaN and then fail zod validation; the durable
//!   event contract upstream already excludes such payloads, so ignoring them
//!   is observationally identical on valid logs.

use dsh_llm_llm::units::u085a::TokenUsage;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::units::u090b::event::TokenMeterEvent;

/// Projection key owned by this unit (`SessionProjectionMap['tokenUsage']`).
pub const TOKEN_USAGE_PROJECTION_KEY: &str = "tokenUsage";

/// Persisted-state invalidation version declared by the TypeScript unit.
pub const TOKEN_USAGE_STATE_VERSION: u32 = 2;

/// The four disjoint accumulated buckets of one usage sample or of the
/// running totals. Reasoning tokens are already included in `output_tokens`
/// and are never accumulated again.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageBuckets {
    pub uncached_input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl TokenUsageBuckets {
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

    /// `totals - previous + next` per bucket; saturating (see module notes).
    pub fn add_replacing(&self, previous: Option<&Self>, next: &Self) -> Self {
        Self::add_replacing_totals(*self, previous.copied(), *next)
    }

    fn to_json(self) -> Value {
        json!({
            "uncachedInputTokens": self.uncached_input_tokens,
            "outputTokens": self.output_tokens,
            "cacheReadTokens": self.cache_read_tokens,
            "cacheWriteTokens": self.cache_write_tokens,
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            uncached_input_tokens: nonneg_int(value.get("uncachedInputTokens")?)?,
            output_tokens: nonneg_int(value.get("outputTokens")?)?,
            cache_read_tokens: nonneg_int(value.get("cacheReadTokens")?)?,
            cache_write_tokens: nonneg_int(value.get("cacheWriteTokens")?)?,
        })
    }

    fn add_replacing_totals(totals: Self, previous: Option<Self>, next: Self) -> Self {
        let shift =
            |total: u64, prior: u64, added: u64| total.saturating_sub(prior).saturating_add(added);
        let previous = previous.unwrap_or_default();
        Self {
            uncached_input_tokens: shift(
                totals.uncached_input_tokens,
                previous.uncached_input_tokens,
                next.uncached_input_tokens,
            ),
            output_tokens: shift(
                totals.output_tokens,
                previous.output_tokens,
                next.output_tokens,
            ),
            cache_read_tokens: shift(
                totals.cache_read_tokens,
                previous.cache_read_tokens,
                next.cache_read_tokens,
            ),
            cache_write_tokens: shift(
                totals.cache_write_tokens,
                previous.cache_write_tokens,
                next.cache_write_tokens,
            ),
        }
    }
}

/// Latest `(turn, step)` replacement slot and the buckets it contributed.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenUsageLast {
    pub turn: u64,
    pub step: u64,
    pub buckets: TokenUsageBuckets,
}

/// Internal persisted token-usage fold state.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenUsageState {
    pub totals: TokenUsageBuckets,
    pub last: Option<TokenUsageLast>,
}

impl Default for TokenUsageState {
    fn default() -> Self {
        Self {
            totals: TokenUsageBuckets::zero(),
            last: None,
        }
    }
}

fn nonneg_int(value: &Value) -> Option<u64> {
    value.as_u64()
}

fn exact_keys(value: &Value, keys: &[&str]) -> bool {
    match value.as_object() {
        Some(object) => {
            object.len() == keys.len() && keys.iter().all(|key| object.contains_key(*key))
        }
        None => false,
    }
}

fn is_buckets_shape(value: &Value) -> bool {
    exact_keys(
        value,
        &[
            "uncachedInputTokens",
            "outputTokens",
            "cacheReadTokens",
            "cacheWriteTokens",
        ],
    ) && TokenUsageBuckets::from_json(value).is_some()
}

/// Read the buckets of one raw usage payload (`TokenUsage` in TypeScript).
///
/// `cacheReadTokens`/`cacheWriteTokens` are optional upstream and default to
/// zero; the required `inputTokens`/`outputTokens` must be non-negative
/// integers or the payload is not a usage sample at all.
fn buckets_from_usage(usage: &Value) -> Option<TokenUsageBuckets> {
    let input = nonneg_int(usage.get("inputTokens")?)?;
    let output = nonneg_int(usage.get("outputTokens")?)?;
    let cache_read = match usage.get("cacheReadTokens") {
        Some(value) => nonneg_int(value)?,
        None => 0,
    };
    let cache_write = match usage.get("cacheWriteTokens") {
        Some(value) => nonneg_int(value)?,
        None => 0,
    };
    Some(TokenUsageBuckets {
        uncached_input_tokens: input,
        output_tokens: output,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
    })
}

/// The last `usage` chunk of one compact stream, or none.
///
/// Port of `lastAssistantStreamChunk(stream, 'usage')`: scans backwards over
/// the raw records; only records of type `chunk` carry chunks, so packed
/// records never match.
fn last_usage_chunk(stream: &Value) -> Option<&Value> {
    let records = stream.as_array()?;
    for record in records.iter().rev() {
        if record.get("type").and_then(Value::as_str) != Some("chunk") {
            continue;
        }
        let chunk = record.get("chunk")?;
        if chunk.get("type").and_then(Value::as_str) == Some("usage") {
            return chunk.get("usage");
        }
    }
    None
}

/// The usage one durable Assistant settlement reports for its attempt, if any
/// (`usageOf` in the oracle). Shared with the context-pressure unit, whose
/// sample stamping reads the exact same payload.
pub fn usage_of(event: &TokenMeterEvent) -> Option<TokenUsageBuckets> {
    if event.kind == "assistant/message" {
        if let Some(usage) = event.data.get("usage") {
            return buckets_from_usage(usage);
        }
    }
    if event.kind != "assistant/message" && event.kind != "assistant/attempt" {
        return None;
    }
    last_usage_chunk(event.data.get("stream")?).and_then(buckets_from_usage)
}

fn read_last(state: &Value) -> Option<(u64, u64, TokenUsageBuckets)> {
    let last = state.get("last")?;
    if last.is_null() {
        return None;
    }
    let turn = nonneg_int(last.get("turn")?)?;
    let step = nonneg_int(last.get("step")?)?;
    let buckets = TokenUsageBuckets::from_json(last.get("buckets")?)?;
    Some((turn, step, buckets))
}

fn read_totals(state: &Value) -> TokenUsageBuckets {
    state
        .get("totals")
        .and_then(TokenUsageBuckets::from_json)
        .unwrap_or_default()
}

fn write_state(totals: TokenUsageBuckets, last: Option<(u64, u64, TokenUsageBuckets)>) -> Value {
    let last_json = match last {
        Some((turn, step, buckets)) => json!({
            "turn": turn,
            "step": step,
            "buckets": buckets.to_json(),
        }),
        None => Value::Null,
    };
    json!({
        "totals": totals.to_json(),
        "last": last_json,
    })
}

/// The `tokenUsage` projection unit: a pure synchronous fold over committed
/// session events, plus the client wire view (the bare totals object).
///
/// The oracle declares no `summary` override, so the unit carries the Session
/// summary default (`true`).
#[derive(Debug, Clone, Copy, Default)]
pub struct TokenUsageProjectionUnit;

impl TokenUsageProjectionUnit {
    pub fn new() -> Self {
        Self
    }
}

/// Constructor mirroring the oracle's exported `tokenUsageProjectionDefinition`.
pub fn token_usage_projection_definition() -> TokenUsageProjectionUnit {
    TokenUsageProjectionUnit::new()
}

impl TokenUsageProjectionUnit {
    pub fn id(&self) -> &str {
        TOKEN_USAGE_PROJECTION_KEY
    }

    pub fn version(&self) -> u32 {
        TOKEN_USAGE_STATE_VERSION
    }

    pub fn initial_state(&self) -> Value {
        write_state(TokenUsageBuckets::default(), None)
    }

    pub fn apply(&self, state: &Value, event: &TokenMeterEvent) -> Value {
        if event.kind == "llm/retry-started" {
            let turn = event.data.get("turn").and_then(Value::as_u64);
            let step = event.data.get("step").and_then(Value::as_u64);
            let cleared = match (read_last(state), turn, step) {
                (Some((last_turn, last_step, _)), Some(turn), Some(step)) => {
                    last_turn == turn && last_step == step
                }
                _ => false,
            };
            if !cleared {
                return state.clone();
            }
            return write_state(read_totals(state), None);
        }
        if event.kind != "assistant/message" && event.kind != "assistant/attempt" {
            return state.clone();
        }
        let Some(buckets) = usage_of(event) else {
            return state.clone();
        };
        let Some(turn) = event.data.get("turn").and_then(Value::as_u64) else {
            return state.clone();
        };
        let Some(step) = event.data.get("step").and_then(Value::as_u64) else {
            return state.clone();
        };

        let totals = read_totals(state);
        let previous = match read_last(state) {
            Some((last_turn, last_step, last_buckets))
                if last_turn == turn && last_step == step =>
            {
                Some(last_buckets)
            }
            _ => None,
        };
        if previous == Some(buckets) {
            return state.clone();
        }
        write_state(
            TokenUsageBuckets::add_replacing_totals(totals, previous, buckets),
            Some((turn, step, buckets)),
        )
    }

    pub fn validate_state(&self, state: &Value) -> bool {
        if !exact_keys(state, &["totals", "last"]) {
            return false;
        }
        if !state.get("totals").is_some_and(is_buckets_shape) {
            return false;
        }
        match state.get("last") {
            Some(last) if last.is_null() => true,
            Some(last) => {
                exact_keys(last, &["turn", "step", "buckets"])
                    && nonneg_int(&last["turn"]).is_some()
                    && nonneg_int(&last["step"]).is_some()
                    && last.get("buckets").is_some_and(is_buckets_shape)
            }
            None => false,
        }
    }

    pub fn has_wire_view(&self) -> bool {
        true
    }

    pub fn wire_view(&self, state: &Value) -> Option<Value> {
        state.get("totals").cloned()
    }

    pub fn validate_view(&self, view: &Value) -> bool {
        is_buckets_shape(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(seq: u64, kind: &str, data: Value) -> TokenMeterEvent {
        TokenMeterEvent::new(kind, seq, data)
    }

    fn usage(input: u64, output: u64) -> Value {
        json!({ "inputTokens": input, "outputTokens": output })
    }

    fn stream_usage(input: u64, output: u64) -> Value {
        json!([
            { "type": "chunk", "chunk": { "type": "usage", "usage": usage(input, output) } },
        ])
    }

    fn usage_full(input: u64, output: u64, read: u64, write: u64) -> Value {
        json!({
            "inputTokens": input,
            "outputTokens": output,
            "cacheReadTokens": read,
            "cacheWriteTokens": write,
        })
    }

    fn totals_of(state: &Value) -> TokenUsageBuckets {
        TokenUsageBuckets::from_json(state.get("totals").unwrap()).unwrap()
    }

    #[test]
    fn init_is_zeroed_with_open_slot() {
        let unit = TokenUsageProjectionUnit::new();
        assert_eq!(
            unit.initial_state(),
            json!({
                "totals": {
                    "uncachedInputTokens": 0,
                    "outputTokens": 0,
                    "cacheReadTokens": 0,
                    "cacheWriteTokens": 0,
                },
                "last": null,
            })
        );
        assert!(unit.validate_state(&unit.initial_state()));
        assert!(unit.validate_view(&json!({
            "uncachedInputTokens": 0,
            "outputTokens": 0,
            "cacheReadTokens": 0,
            "cacheWriteTokens": 0,
        })));
    }

    #[test]
    fn whole_value_usage_on_assistant_message_accumulates() {
        let unit = TokenUsageProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(
            &state,
            &event(
                0,
                "assistant/message",
                json!({ "turn": 1, "step": 0, "usage": usage_full(100, 30, 40, 10) }),
            ),
        );
        assert_eq!(
            totals_of(&state),
            TokenUsageBuckets {
                uncached_input_tokens: 100,
                output_tokens: 30,
                cache_read_tokens: 40,
                cache_write_tokens: 10,
            }
        );
        state = unit.apply(
            &state,
            &event(
                1,
                "assistant/message",
                json!({ "turn": 1, "step": 1, "usage": usage(50, 20) }),
            ),
        );
        assert_eq!(
            totals_of(&state),
            TokenUsageBuckets {
                uncached_input_tokens: 150,
                output_tokens: 50,
                cache_read_tokens: 40,
                cache_write_tokens: 10,
            }
        );
        assert_eq!(
            unit.wire_view(&state),
            Some(json!({
                "uncachedInputTokens": 150,
                "outputTokens": 50,
                "cacheReadTokens": 40,
                "cacheWriteTokens": 10,
            }))
        );
    }

    #[test]
    fn stream_chunk_usage_is_used_when_no_whole_value() {
        let unit = TokenUsageProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(
            &state,
            &event(
                0,
                "assistant/attempt",
                json!({
                    "turn": 2,
                    "step": 0,
                    "stream": [
                        { "type": "chunk", "chunk": { "type": "text-delta", "text": "hi" } },
                        { "type": "chunk", "chunk": { "type": "usage", "usage": usage(10, 5) } },
                        { "type": "packed", "chunk": { "type": "usage", "usage": usage(999, 999) } },
                        { "type": "chunk", "chunk": { "type": "usage", "usage": usage(12, 6) } },
                    ]
                }),
            ),
        );
        // The LAST raw chunk wins; packed records never match.
        assert_eq!(
            totals_of(&state),
            TokenUsageBuckets {
                uncached_input_tokens: 12,
                output_tokens: 6,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            }
        );
    }

    #[test]
    fn same_slot_sample_replaces_instead_of_adding() {
        let unit = TokenUsageProjectionUnit::new();
        let mut state = unit.initial_state();
        for (seq, input) in [(0u64, 100u64), (1, 120)] {
            state = unit.apply(
                &state,
                &event(
                    seq,
                    "assistant/message",
                    json!({ "turn": 3, "step": 0, "usage": usage(input, 7) }),
                ),
            );
        }
        // Totals count 120, not 100 + 120.
        assert_eq!(totals_of(&state).uncached_input_tokens, 120);
        assert_eq!(totals_of(&state).output_tokens, 7);
    }

    #[test]
    fn identical_replacement_is_a_noop() {
        let unit = TokenUsageProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(
            &state,
            &event(
                0,
                "assistant/message",
                json!({ "turn": 1, "step": 0, "usage": usage(100, 30) }),
            ),
        );
        let before = state.clone();
        state = unit.apply(
            &state,
            &event(
                1,
                "assistant/attempt",
                json!({ "turn": 1, "step": 0, "stream": stream_usage(100, 30) }),
            ),
        );
        assert_eq!(state, before);
    }

    #[test]
    fn retry_started_reopens_the_slot_so_the_retry_adds() {
        let unit = TokenUsageProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(
            &state,
            &event(
                0,
                "assistant/message",
                json!({ "turn": 1, "step": 0, "usage": usage(100, 30) }),
            ),
        );
        state = unit.apply(
            &state,
            &event(1, "llm/retry-started", json!({ "turn": 1, "step": 0 })),
        );
        assert!(state.get("last").unwrap().is_null());
        state = unit.apply(
            &state,
            &event(
                2,
                "assistant/attempt",
                json!({ "turn": 1, "step": 0, "stream": stream_usage(110, 35) }),
            ),
        );
        // Without the retry the 110 would have replaced the 100; now it adds.
        assert_eq!(totals_of(&state).uncached_input_tokens, 210);
        assert_eq!(totals_of(&state).output_tokens, 65);
    }

    #[test]
    fn retry_started_for_other_slots_is_a_noop() {
        let unit = TokenUsageProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(
            &state,
            &event(
                0,
                "assistant/message",
                json!({ "turn": 1, "step": 0, "usage": usage(100, 30) }),
            ),
        );
        let before = state.clone();
        for data in [
            json!({ "turn": 1, "step": 1 }),
            json!({ "turn": 2, "step": 0 }),
            json!({ "turn": 1 }),
        ] {
            state = unit.apply(&state, &event(1, "llm/retry-started", data));
            assert_eq!(state, before);
        }
    }

    #[test]
    fn events_without_usage_leave_state_unchanged() {
        let unit = TokenUsageProjectionUnit::new();
        let state = unit.initial_state();
        for (kind, data) in [
            ("turn/start", json!({ "turn": 1 })),
            ("user/message", json!({ "source": { "kind": "user" } })),
            ("assistant/message", json!({ "turn": 1, "step": 0 })),
            (
                "assistant/attempt",
                json!({ "turn": 1, "step": 0, "stream": [] }),
            ),
        ] {
            assert_eq!(unit.apply(&state, &event(0, kind, data)), state);
        }
    }

    #[test]
    fn validation_rejects_malformed_states() {
        let unit = TokenUsageProjectionUnit::new();
        assert!(!unit.validate_state(&json!({ "totals": {}, "last": null })));
        assert!(!unit.validate_state(&json!({
            "totals": {
                "uncachedInputTokens": 0,
                "outputTokens": 0,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
                "extra": 1,
            },
            "last": null,
        })));
        assert!(!unit.validate_state(&json!({
            "totals": {
                "uncachedInputTokens": -1,
                "outputTokens": 0,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
            },
            "last": null,
        })));
        assert!(!unit.validate_view(&json!({ "uncachedInputTokens": 0 })));
    }
}
