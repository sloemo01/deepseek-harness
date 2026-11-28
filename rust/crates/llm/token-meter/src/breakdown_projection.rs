//! Owner fold for the `contextBreakdown` session projection.
//!
//! Native port of `contextBreakdownProjectionDefinition` from
//! `packages/llm/token-meter/src/breakdown-projection.ts` (state version 7):
//! heuristic composition of the current retained surface, independent of
//! route image pricing and provider usage. The state keeps the surviving
//! system prompts and one running surface total; every other node is priced
//! only as a delta, so state size follows the system prompts, not the message
//! count.
//!
//! Rust port notes (evidence-backed deviations):
//! - The oracle throws on a metered replacement naming another range than its
//!   claim and on a system message replacing a metered range. The typed
//!   adapter returns those errors, while the infallible registry adapter
//!   panics with the oracle's messages verbatim.
//! - The breakdown object identity optimization of the TypeScript fold is
//!   moot: Rust change detection uses deep equality, so rebuilding an equal
//!   breakdown object publishes the same value and suppresses notifications
//!   identically.

use serde_json::{Value, json};
use std::collections::BTreeSet;

use crate::units::u090b::event::TokenMeterEvent;

use crate::estimate::{estimate_message, estimate_tools_tokens};
use crate::surface_projection::{derive_event_message, is_surface_event};

/// Projection key owned by this unit (`SessionProjectionMap['contextBreakdown']`).
pub const CONTEXT_BREAKDOWN_PROJECTION_KEY: &str = "contextBreakdown";

/// Persisted-state invalidation version declared by the TypeScript unit.
pub const CONTEXT_BREAKDOWN_STATE_VERSION: u32 = 7;

fn nonneg(value: &Value) -> Option<u64> {
    value.as_u64()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SystemNode {
    seq: u64,
    tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BreakdownClaim {
    start: u64,
    end: u64,
    tokens: u64,
    system_seqs: Vec<u64>,
}

impl BreakdownClaim {
    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            start: value.get("start")?.as_u64()?,
            end: value.get("end")?.as_u64()?,
            tokens: value.get("tokens")?.as_u64()?,
            system_seqs: value
                .get("systemSeqs")?
                .as_array()?
                .iter()
                .map(|seq| seq.as_u64())
                .collect::<Option<Vec<_>>>()?,
        })
    }

    fn to_json(&self) -> Value {
        json!({
            "start": self.start,
            "end": self.end,
            "tokens": self.tokens,
            "systemSeqs": self.system_seqs,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BreakdownState {
    systems: Vec<SystemNode>,
    surface_tokens: u64,
    claim: Option<BreakdownClaim>,
    system_tokens: u64,
    tools_tokens: u64,
    message_tokens: u64,
}

impl BreakdownState {
    fn from_json(state: &Value) -> Self {
        let systems = state
            .get("systems")
            .and_then(Value::as_array)
            .map(|nodes| {
                nodes
                    .iter()
                    .filter_map(|node| {
                        Some(SystemNode {
                            seq: node.get("seq")?.as_u64()?,
                            tokens: node.get("tokens")?.as_u64()?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let breakdown = state.get("breakdown").cloned().unwrap_or(Value::Null);
        Self {
            systems,
            surface_tokens: state
                .get("surfaceTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            claim: state.get("claim").and_then(BreakdownClaim::from_json),
            system_tokens: breakdown
                .get("systemTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            tools_tokens: breakdown
                .get("toolsTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            message_tokens: breakdown
                .get("messageTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        }
    }

    fn to_json(&self) -> Value {
        let mut object = serde_json::Map::new();
        object.insert(
            "systems".to_owned(),
            json!(
                self.systems
                    .iter()
                    .map(|node| json!({ "seq": node.seq, "tokens": node.tokens }))
                    .collect::<Vec<_>>()
            ),
        );
        object.insert("surfaceTokens".to_owned(), json!(self.surface_tokens));
        if let Some(claim) = &self.claim {
            object.insert("claim".to_owned(), claim.to_json());
        }
        object.insert(
            "breakdown".to_owned(),
            json!({
                "systemTokens": self.system_tokens,
                "toolsTokens": self.tools_tokens,
                "messageTokens": self.message_tokens,
            }),
        );
        Value::Object(object)
    }

    /// Publish totals, mirroring the oracle's `withTotals`: clamp the surface
    /// at zero, sum the surviving system prompts, and clamp the message
    /// remainder at zero.
    fn with_totals(mut self, systems: Vec<SystemNode>, surface_tokens: i64) -> Self {
        let surface = surface_tokens.max(0) as u64;
        let system_tokens: u64 = systems.iter().map(|node| node.tokens).sum();
        let message_tokens = (surface as i64 - system_tokens as i64).max(0) as u64;
        self.systems = systems;
        self.surface_tokens = surface;
        self.system_tokens = system_tokens;
        self.message_tokens = message_tokens;
        self
    }
}

/// The inclusive replace range of one surface event, or `None` for an append.
fn replace_range(event: &TokenMeterEvent) -> Option<(u64, u64)> {
    let op = event.surface_op.as_ref()?;
    if op.get("op").and_then(Value::as_str) != Some("replace") {
        return None;
    }
    Some((op.get("startSeq")?.as_u64()?, op.get("endSeq")?.as_u64()?))
}

/// Place one surface event's priced node: the oracle's `placeSurfaceEvent`.
///
/// Returns the surviving system prompts and the new running surface total
/// (signed arithmetic exactly like the JavaScript number; `withTotals`
/// clamps).
///
/// Returns the oracle's message verbatim when a metered replacement names
/// another range than its claim, or puts a system message in place of a
/// metered range.
fn place_surface_event(
    state: &BreakdownState,
    claim: Option<&BreakdownClaim>,
    event: &TokenMeterEvent,
    tokens: u64,
) -> Result<(Vec<SystemNode>, i64), String> {
    let node = SystemNode {
        seq: event.seq,
        tokens,
    };
    let is_system = event.kind == "system/message";
    let Some((start_seq, end_seq)) = replace_range(event) else {
        let systems = if is_system {
            let mut systems = state.systems.clone();
            systems.push(node);
            systems
        } else {
            state.systems.clone()
        };
        return Ok((systems, state.surface_tokens as i64 + tokens as i64));
    };
    if let Some(claim) = claim {
        if claim.start != start_seq || claim.end != end_seq {
            return Err(format!(
                "context breakdown: replace at seq {} over range {start_seq}-{end_seq} has no adjacent shadow price (armed claim covers {}-{})",
                event.seq, claim.start, claim.end,
            ));
        }
        if is_system {
            return Err(format!(
                "context breakdown: replace at seq {} puts a system message in place of a metered range; its order among the surviving system prompts is unknown",
                event.seq,
            ));
        }
        let shadowed: BTreeSet<u64> = claim.system_seqs.iter().copied().collect();
        let systems = state
            .systems
            .iter()
            .copied()
            .filter(|system| !shadowed.contains(&system.seq))
            .collect();
        return Ok((
            systems,
            state.surface_tokens as i64 + tokens as i64 - claim.tokens as i64,
        ));
    }
    let index = if start_seq == end_seq {
        state
            .systems
            .iter()
            .position(|system| system.seq == start_seq)
            .map(|index| index as i64)
            .unwrap_or(-1)
    } else {
        -1
    };
    if index < 0 {
        // Bounded state cannot price an unmetered non-system range, so it
        // folds at zero delta; current producers meter every such
        // replacement.
        return Ok((state.systems.clone(), state.surface_tokens as i64));
    }
    let index = index as usize;
    let replaced = state.systems[index];
    let mut systems = state.systems.clone();
    if is_system {
        systems[index] = node;
    } else {
        systems.remove(index);
    }
    Ok((
        systems,
        state.surface_tokens as i64 + tokens as i64 - replaced.tokens as i64,
    ))
}

fn is_object_with_keys_within(value: &Value, allowed: &[&str]) -> bool {
    match value.as_object() {
        Some(object) => object.keys().all(|key| allowed.contains(&key.as_str())),
        None => false,
    }
}

fn is_valid_breakdown(value: &Value) -> bool {
    is_object_with_keys_within(value, &["systemTokens", "toolsTokens", "messageTokens"])
        && ["systemTokens", "toolsTokens", "messageTokens"]
            .iter()
            .all(|key| value.get(key).and_then(Value::as_u64).is_some())
}

fn is_valid_system_node(value: &Value) -> bool {
    is_object_with_keys_within(value, &["seq", "tokens"])
        && value.get("seq").and_then(Value::as_u64).is_some()
        && value.get("tokens").and_then(Value::as_u64).is_some()
}

fn is_valid_claim(value: &Value) -> bool {
    is_object_with_keys_within(value, &["start", "end", "tokens", "systemSeqs"])
        && nonneg(value.get("start").unwrap_or(&Value::Null)).is_some()
        && nonneg(value.get("end").unwrap_or(&Value::Null)).is_some()
        && nonneg(value.get("tokens").unwrap_or(&Value::Null)).is_some()
        && value
            .get("systemSeqs")
            .and_then(Value::as_array)
            .is_some_and(|seqs| seqs.iter().all(|seq| seq.as_u64().is_some()))
}

/// The `contextBreakdown` projection unit: heuristic system/tools/message
/// composition of the next request.
///
/// The oracle declares `summary: false`, so the unit does not ride the
/// Session summary.
#[derive(Debug, Clone, Copy, Default)]
pub struct ContextBreakdownProjectionUnit;

impl ContextBreakdownProjectionUnit {
    pub fn new() -> Self {
        Self
    }
}

/// Constructor mirroring the oracle's exported `contextBreakdownProjectionDefinition`.
pub fn context_breakdown_projection_definition() -> ContextBreakdownProjectionUnit {
    ContextBreakdownProjectionUnit::new()
}

impl ContextBreakdownProjectionUnit {
    pub fn id(&self) -> &str {
        CONTEXT_BREAKDOWN_PROJECTION_KEY
    }

    pub fn version(&self) -> u32 {
        CONTEXT_BREAKDOWN_STATE_VERSION
    }

    pub fn initial_state(&self) -> Value {
        BreakdownState::default().to_json()
    }

    pub fn try_apply(&self, state: &Value, event: &TokenMeterEvent) -> Result<Value, String> {
        let before = BreakdownState::from_json(state);
        if event.kind == "compaction/summary" || event.kind == "compaction/prune" {
            let shadowed: BTreeSet<u64> = event
                .data
                .get("shadowedSeqs")
                .and_then(Value::as_array)
                .map(|seqs| seqs.iter().filter_map(Value::as_u64).collect())
                .unwrap_or_default();
            let start = event
                .data
                .get("shadowedRange")
                .and_then(|range| range.get("start"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let end = event
                .data
                .get("shadowedRange")
                .and_then(|range| range.get("end"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let tokens = event
                .data
                .get("shadowedTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let mut next = before.clone();
            next.claim = Some(BreakdownClaim {
                start,
                end,
                tokens,
                system_seqs: before
                    .systems
                    .iter()
                    .filter(|system| shadowed.contains(&system.seq))
                    .map(|system| system.seq)
                    .collect(),
            });
            return Ok(next.to_json());
        }
        // A claim prices only the event immediately after its metering event.
        let mut unclaimed = before.clone();
        unclaimed.claim = None;
        if event.kind == "request/header" {
            let tools_tokens = estimate_tools_tokens(event.data.get("header"));
            if tools_tokens == unclaimed.tools_tokens {
                return Ok(unclaimed.to_json());
            }
            unclaimed.tools_tokens = tools_tokens;
            return Ok(unclaimed.to_json());
        }
        if !is_surface_event(event) {
            return Ok(unclaimed.to_json());
        }
        let tokens = derive_event_message(event)
            .map(|message| estimate_message(&message))
            .unwrap_or(0);
        let (systems, surface_tokens) =
            place_surface_event(&unclaimed, before.claim.as_ref(), event, tokens)?;
        Ok(unclaimed.with_totals(systems, surface_tokens).to_json())
    }

    pub fn apply(&self, state: &Value, event: &TokenMeterEvent) -> Value {
        self.try_apply(state, event)
            .unwrap_or_else(|message| panic!("{message}"))
    }

    pub fn validate_state(&self, state: &Value) -> bool {
        if !is_object_with_keys_within(state, &["systems", "surfaceTokens", "claim", "breakdown"]) {
            return false;
        }
        let systems_valid = state
            .get("systems")
            .and_then(Value::as_array)
            .is_some_and(|systems| systems.iter().all(is_valid_system_node));
        if !systems_valid {
            return false;
        }
        if nonneg(state.get("surfaceTokens").unwrap_or(&Value::Null)).is_none() {
            return false;
        }
        if let Some(claim) = state.get("claim") {
            if !is_valid_claim(claim) {
                return false;
            }
        }
        state.get("breakdown").is_some_and(is_valid_breakdown)
    }

    pub fn has_wire_view(&self) -> bool {
        true
    }

    pub fn wire_view(&self, state: &Value) -> Option<Value> {
        state.get("breakdown").cloned()
    }

    pub fn validate_view(&self, view: &Value) -> bool {
        is_valid_breakdown(view)
    }

    pub fn wire_summary(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(seq: u64, kind: &str, data: Value, surface_op: Option<Value>) -> TokenMeterEvent {
        let mut event = TokenMeterEvent::new(kind, seq, data);
        event.surface_op = surface_op;
        event
    }

    fn user_message_data(text: &str) -> Value {
        json!({
            "role": "user",
            "content": [{ "type": "text", "text": text }],
            "source": { "kind": "user" },
        })
    }

    fn append_user(seq: u64, text: &str) -> TokenMeterEvent {
        event(
            seq,
            "user/message",
            user_message_data(text),
            Some(json!("append")),
        )
    }

    fn append_system(seq: u64, text: &str) -> TokenMeterEvent {
        event(
            seq,
            "system/message",
            json!({
                "turn": 1,
                "step": 1,
                "message": {
                    "role": "system",
                    "content": [{ "type": "text", "text": text }],
                    "source": { "kind": "system-prompt" },
                },
            }),
            Some(json!("append")),
        )
    }

    fn replace(seq: u64, kind: &str, data: Value, start: u64, end: u64) -> TokenMeterEvent {
        event(
            seq,
            kind,
            data,
            Some(json!({ "op": "replace", "startSeq": start, "endSeq": end })),
        )
    }

    fn summary_meter(
        seq: u64,
        start: u64,
        end: u64,
        shadowed: &[u64],
        tokens: u64,
    ) -> TokenMeterEvent {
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

    fn apply_all(unit: &ContextBreakdownProjectionUnit, events: &[TokenMeterEvent]) -> Value {
        let mut state = unit.initial_state();
        for ev in events {
            state = unit.apply(&state, ev);
        }
        state
    }

    fn view_of(unit: &ContextBreakdownProjectionUnit, state: &Value) -> Value {
        unit.wire_view(state).unwrap()
    }

    #[test]
    fn empty_log_serves_zeros() {
        let unit = ContextBreakdownProjectionUnit::new();
        assert_eq!(
            view_of(&unit, &unit.initial_state()),
            json!({ "systemTokens": 0, "toolsTokens": 0, "messageTokens": 0 })
        );
        assert!(unit.validate_state(&unit.initial_state()));
    }

    #[test]
    fn prices_system_node_and_newest_envelope_last_wins() {
        let unit = ContextBreakdownProjectionUnit::new();
        let tools = json!([{
            "name": "bash",
            "description": "run a command",
            "parameters": { "type": "object", "properties": {} },
        }]);
        let header = json!({ "config": { "provider": "test", "model": "test-model" }, "tools": tools.clone() });
        let events = [
            append_system(0, "You are terse."),
            event(
                1,
                "request/header",
                json!({ "header": header, "reason": "initial" }),
                None,
            ),
        ];
        let state = apply_all(&unit, &events);
        // 'You are terse.' prices to 8 (4 text + 4 role).
        assert_eq!(
            view_of(&unit, &state),
            json!({
                "systemTokens": 8,
                "toolsTokens": estimate_tools_tokens(Some(&header)),
                "messageTokens": 0,
            })
        );
        // A restated envelope is a no-op.
        let restated = event(
            2,
            "request/header",
            json!({ "header": header, "reason": "change" }),
            None,
        );
        assert_eq!(unit.apply(&state, &restated), state);
        assert_eq!(
            unit.apply(&state, &event(3, "session/end-seed", json!({}), None)),
            state
        );
        // A tool-less envelope prices the tools figure back to zero.
        let bare = json!({ "config": { "provider": "test", "model": "test-model" } });
        let state = unit.apply(
            &state,
            &event(
                4,
                "request/header",
                json!({ "header": bare, "reason": "change" }),
                None,
            ),
        );
        assert_eq!(
            view_of(&unit, &state),
            json!({ "systemTokens": 8, "toolsTokens": 0, "messageTokens": 0 })
        );
    }

    #[test]
    fn system_rewrite_replaces_the_retained_node_price() {
        let unit = ContextBreakdownProjectionUnit::new();
        let events = [append_system(0, "You are terse.")];
        let state = apply_all(&unit, &events);
        let longer = "You are terse and answer in one line.";
        let rewrite = replace(
            1,
            "system/message",
            json!({
                "turn": 1,
                "step": 1,
                "message": {
                    "role": "system",
                    "content": [{ "type": "text", "text": longer }],
                    "source": { "kind": "system-prompt" },
                },
            }),
            0,
            0,
        );
        let state = unit.apply(&state, &rewrite);
        let expected = (longer.encode_utf16().count() as u64).div_ceil(4) + 4;
        assert_eq!(
            view_of(&unit, &state).get("systemTokens"),
            Some(&json!(expected))
        );
        // An empty prompt records no tokens.
        let cleared = replace(
            2,
            "system/message",
            json!({
                "turn": 1,
                "step": 1,
                "message": {
                    "role": "system",
                    "content": [{ "type": "text", "text": "" }],
                    "source": { "kind": "system-prompt" },
                },
            }),
            1,
            1,
        );
        let state = unit.apply(&state, &cleared);
        assert_eq!(
            view_of(&unit, &state),
            json!({ "systemTokens": 0, "toolsTokens": 0, "messageTokens": 0 })
        );
    }

    #[test]
    fn empty_assistant_message_adds_nothing() {
        let unit = ContextBreakdownProjectionUnit::new();
        let events = [
            append_user(0, "abcd"),
            event(
                1,
                "assistant/message",
                json!({
                    "stream": [],
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "role": "assistant",
                        "content": [],
                        "source": { "kind": "model", "provider": "mock", "model": "mock" },
                    },
                    "usage": { "inputTokens": 9, "outputTokens": 0 },
                }),
                Some(json!("append")),
            ),
        ];
        let state = apply_all(&unit, &events);
        // 'abcd' prices to 9 (1 text + 4 block + 4 role).
        assert_eq!(view_of(&unit, &state).get("messageTokens"), Some(&json!(9)));
    }

    #[test]
    fn metered_compaction_shrinks_the_message_figure() {
        let unit = ContextBreakdownProjectionUnit::new();
        let first = append_user(0, "before compaction, a longer message");
        let second = append_user(1, "and a second entry");
        let grown = apply_all(&unit, &[first, second]);
        let surface = grown.get("surfaceTokens").unwrap().as_u64().unwrap();
        let meter = summary_meter(2, 0, 1, &[0, 1], surface);
        let replacement = replace(3, "user/message", user_message_data("summary"), 0, 1);
        let state = unit.apply(&grown, &meter);
        // The armed shadow price must not move the published figure by itself.
        assert_eq!(
            view_of(&unit, &state).get("messageTokens"),
            view_of(&unit, &grown).get("messageTokens")
        );
        let state = unit.apply(&state, &replacement);
        assert_eq!(
            view_of(&unit, &state).get("messageTokens"),
            Some(&json!(estimate_message(&user_message_data("summary"))))
        );
    }

    #[test]
    fn unmetered_non_system_replacement_folds_at_zero_delta() {
        let unit = ContextBreakdownProjectionUnit::new();
        let events = [
            append_user(0, "first message"),
            append_user(1, "last message"),
        ];
        let state = apply_all(&unit, &events);
        let replacement = replace(2, "user/message", user_message_data("summary"), 0, 1);
        assert_eq!(unit.apply(&state, &replacement), state);
    }

    #[test]
    fn claim_expires_at_the_next_event() {
        let unit = ContextBreakdownProjectionUnit::new();
        let events = [
            append_user(0, "first message"),
            append_user(1, "last message"),
            summary_meter(2, 0, 1, &[0, 1], 20),
        ];
        let state = apply_all(&unit, &events);
        assert!(state.get("claim").is_some());
        let state = unit.apply(
            &state,
            &event(3, "step/start", json!({ "turn": 1, "step": 1 }), None),
        );
        assert!(state.get("claim").is_none());
        // A later replacement folds at zero delta.
        let replacement = replace(4, "user/message", user_message_data("summary"), 0, 1);
        let before = view_of(&unit, &state);
        let state = unit.apply(&state, &replacement);
        assert_eq!(view_of(&unit, &state), before);
    }

    #[test]
    #[should_panic(expected = "has no adjacent shadow price")]
    fn mismatched_claim_fails_loud() {
        let unit = ContextBreakdownProjectionUnit::new();
        let events = [
            append_user(0, "first"),
            append_user(1, "last"),
            summary_meter(2, 0, 1, &[0, 1], 20),
        ];
        let state = apply_all(&unit, &events);
        let _ = unit.apply(
            &state,
            &replace(3, "user/message", user_message_data("summary"), 0, 0),
        );
    }

    #[test]
    #[should_panic(expected = "puts a system message in place of a metered range")]
    fn system_replacing_metered_range_fails_loud() {
        let unit = ContextBreakdownProjectionUnit::new();
        let events = [append_user(0, "first"), summary_meter(1, 0, 0, &[0], 15)];
        let state = apply_all(&unit, &events);
        let as_system = replace(
            2,
            "system/message",
            json!({
                "turn": 1,
                "step": 1,
                "message": {
                    "role": "system",
                    "content": [{ "type": "text", "text": "prompt" }],
                    "source": { "kind": "system-prompt" },
                },
            }),
            0,
            0,
        );
        let _ = unit.apply(&state, &as_system);
    }

    #[test]
    fn compaction_drops_shadowed_system_prompts() {
        let unit = ContextBreakdownProjectionUnit::new();
        let events = [
            append_system(0, "head"),
            append_user(1, "abcd"),
            append_system(2, &"x".repeat(4000)),
        ];
        let state = apply_all(&unit, &events);
        let surface = state.get("surfaceTokens").unwrap().as_u64().unwrap();
        // Compact the span holding the user message and the newest large prompt.
        let question_tokens = 9u64; // 'abcd'
        let newest_tokens = 1004 + 4; // 4000/4 text + role framing... computed below is exact anyway
        let shadowed_tokens = surface - 5; // minus the surviving 'head' price (1+4)
        let _ = (question_tokens, newest_tokens);
        let meter = summary_meter(3, 1, 2, &[1, 2], shadowed_tokens);
        let replacement = replace(4, "user/message", user_message_data("summary"), 1, 2);
        let state = unit.apply(&state, &meter);
        // The claim names the shadowed system seq.
        assert_eq!(
            state.get("claim").unwrap().get("systemSeqs"),
            Some(&json!([2]))
        );
        let state = unit.apply(&state, &replacement);
        // 'head' survives: 1 text + 4 role = 5.
        assert_eq!(
            view_of(&unit, &state),
            json!({
                "systemTokens": 5,
                "toolsTokens": 0,
                "messageTokens": estimate_message(&user_message_data("summary")),
            })
        );
    }

    #[test]
    fn system_prompts_sum_separately_across_appends() {
        let unit = ContextBreakdownProjectionUnit::new();
        let verbose = "You are verbose and thorough.";
        let events = [
            append_system(0, "You are terse."),
            append_user(1, "abcd"),
            append_system(2, verbose),
        ];
        let state = apply_all(&unit, &events);
        let expected = 8 + (verbose.encode_utf16().count() as u64).div_ceil(4) + 4;
        assert_eq!(
            view_of(&unit, &state),
            json!({ "systemTokens": expected, "toolsTokens": 0, "messageTokens": 9 })
        );
    }

    #[test]
    fn validation_rejects_malformed_states() {
        let unit = ContextBreakdownProjectionUnit::new();
        assert!(!unit.validate_state(&json!({})));
        assert!(!unit.validate_state(&json!({
            "systems": [{ "seq": 0, "tokens": -1 }],
            "surfaceTokens": 0,
            "breakdown": { "systemTokens": 0, "toolsTokens": 0, "messageTokens": 0 },
        })));
        assert!(!unit.validate_state(&json!({
            "systems": [],
            "surfaceTokens": 0,
            "breakdown": { "systemTokens": 0, "toolsTokens": 0, "messageTokens": 0 },
            "extra": 1,
        })));
        assert!(unit.validate_state(&unit.initial_state()));
    }
}
