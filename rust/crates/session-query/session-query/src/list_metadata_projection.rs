//! Owner fold for the `sessionListMetadata` session projection.
//!
//! Native port of `sessionListMetadataDefinition` from
//! `packages/session-query/session-query/src/list-metadata.ts` (state version
//! 1). This module is the fold OWNER: it implements the `SessionProjection`
//! unit trait of `dsh-session-session-projection` unit `u038a` so any
//! projection runtime (the registry in that crate, or the integration-layer
//! `SessionProjectionRuntime` on the hardening branch) can register it. This
//! module itself registers nothing; registration is host wiring.
//!
//! Behavioral contract (oracle-faithful): the fold advances blankness and
//! human-prompt recency without retaining history.
//! - `blank` starts `true` and becomes permanently `false` at the first
//!   `turn/start` event.
//! - `lastPromptAt` is the commit time (`ProjectionEvent.time`, the oracle's
//!   `event.time`) of the newest `user/message` whose `data.source.kind` is
//!   exactly `"user"`; messages from any other source (automation, schedule,
//!   subagent, …) do not count.
//! - The wire view IS the state; the oracle declares no `summary` override,
//!   so the unit carries the Session summary default (`true`).
//!
//! The state shape is identical to `units::u026c::types::SessionListMetadata`
//! (`{ blank, lastPromptAt }`); this module works in plain JSON because the
//! `u038a` unit contract requires plain-JSON states for the persisted cache.

use std::sync::Arc;

use dsh_session_session_projection::units::u038a::{ProjectionEvent, SessionProjection};
use serde_json::{Value, json};

/// Projection key owned by this unit
/// (`SessionProjectionMap['sessionListMetadata']`).
pub const SESSION_LIST_METADATA_PROJECTION_KEY: &str = "sessionListMetadata";

/// Persisted-state invalidation version declared by the TypeScript unit.
pub const SESSION_LIST_METADATA_STATE_VERSION: u32 = 1;

fn is_valid_shape(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if object.len() != 2 {
        return false;
    }
    let blank_ok = object.get("blank").is_some_and(Value::is_boolean);
    let prompt_ok = match object.get("lastPromptAt") {
        Some(last) => last.is_null() || last.is_number(),
        None => false,
    };
    blank_ok && prompt_ok
}

/// The `sessionListMetadata` projection unit: a pure synchronous fold over
/// committed session events; the client wire view is the state itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct SessionListMetadataProjectionUnit;

impl SessionListMetadataProjectionUnit {
    pub fn new() -> Self {
        Self
    }
}

/// Constructor mirroring the oracle's exported
/// `sessionListMetadataDefinition`; the returned unit is ready for
/// `ProjectionRegistry::register`.
pub fn session_list_metadata_projection_definition() -> Arc<dyn SessionProjection> {
    Arc::new(SessionListMetadataProjectionUnit::new())
}

impl SessionProjection for SessionListMetadataProjectionUnit {
    fn id(&self) -> &str {
        SESSION_LIST_METADATA_PROJECTION_KEY
    }

    fn version(&self) -> u32 {
        SESSION_LIST_METADATA_STATE_VERSION
    }

    fn initial_state(&self) -> Value {
        json!({ "blank": true, "lastPromptAt": null })
    }

    fn apply(&self, state: &Value, event: &ProjectionEvent) -> Value {
        let previous_blank = state.get("blank").and_then(Value::as_bool).unwrap_or(true);
        let blank = previous_blank && event.kind != "turn/start";
        let is_human_prompt = event.kind == "user/message"
            && event
                .data
                .get("source")
                .and_then(|source| source.get("kind"))
                .and_then(Value::as_str)
                == Some("user");
        let previous_prompt_at = state.get("lastPromptAt").cloned().unwrap_or(Value::Null);
        let last_prompt_at = if is_human_prompt {
            json!(event.time)
        } else {
            previous_prompt_at.clone()
        };
        if blank == previous_blank && last_prompt_at == previous_prompt_at {
            return state.clone();
        }
        json!({
            "blank": blank,
            "lastPromptAt": last_prompt_at,
        })
    }

    fn validate_state(&self, state: &Value) -> bool {
        is_valid_shape(state)
    }

    fn has_wire_view(&self) -> bool {
        true
    }

    fn wire_view(&self, state: &Value) -> Option<Value> {
        Some(state.clone())
    }

    fn validate_view(&self, view: &Value) -> bool {
        is_valid_shape(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(seq: u64, time: i64, kind: &str, data: Value) -> ProjectionEvent {
        ProjectionEvent {
            kind: kind.to_owned(),
            seq,
            time,
            data,
            surface_op: None,
        }
    }

    #[test]
    fn init_is_blank_without_prompt() {
        let unit = SessionListMetadataProjectionUnit::new();
        assert_eq!(
            unit.initial_state(),
            json!({ "blank": true, "lastPromptAt": null })
        );
        assert!(unit.validate_state(&unit.initial_state()));
    }

    #[test]
    fn turn_start_unblanks_permanently() {
        let unit = SessionListMetadataProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(&state, &event(0, 100, "turn/start", json!({ "turn": 1 })));
        assert_eq!(state, json!({ "blank": false, "lastPromptAt": null }));
        // A second turn/start does not change anything further.
        let before = state.clone();
        state = unit.apply(&state, &event(1, 200, "turn/start", json!({ "turn": 2 })));
        assert_eq!(state, before);
    }

    #[test]
    fn human_prompt_records_event_time() {
        let unit = SessionListMetadataProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(
            &state,
            &event(
                0,
                1_700_000_000_000,
                "user/message",
                json!({ "source": { "kind": "user" } }),
            ),
        );
        assert_eq!(
            state,
            json!({ "blank": true, "lastPromptAt": 1_700_000_000_000_i64 })
        );
        // A later human prompt overwrites the time.
        state = unit.apply(
            &state,
            &event(
                1,
                1_700_000_000_500,
                "user/message",
                json!({ "source": { "kind": "user" } }),
            ),
        );
        assert_eq!(
            unit.wire_view(&state),
            Some(json!({ "blank": true, "lastPromptAt": 1_700_000_000_500_i64 }))
        );
    }

    #[test]
    fn non_user_sources_do_not_count_as_human_prompts() {
        let unit = SessionListMetadataProjectionUnit::new();
        let state = unit.initial_state();
        for data in [
            json!({ "source": { "kind": "automation" } }),
            json!({ "source": { "kind": "schedule" } }),
            json!({ "source": {} }),
            json!({}),
        ] {
            assert_eq!(
                unit.apply(&state, &event(0, 42, "user/message", data)),
                state
            );
        }
    }

    #[test]
    fn unrelated_events_leave_state_unchanged() {
        let unit = SessionListMetadataProjectionUnit::new();
        let state = json!({ "blank": false, "lastPromptAt": 7_i64 });
        for (kind, data) in [
            ("assistant/message", json!({ "turn": 1, "step": 0 })),
            ("turn/end", json!({ "turn": 1 })),
            ("llm/retry-started", json!({ "turn": 1, "step": 0 })),
        ] {
            assert_eq!(unit.apply(&state, &event(0, 99, kind, data)), state);
        }
    }

    #[test]
    fn oracle_sequence_turn_then_prompt() {
        // Canonical session shape: human prompt opens the turn, turn/start
        // unblanks, later prompts only move lastPromptAt.
        let unit = SessionListMetadataProjectionUnit::new();
        let mut state = unit.initial_state();
        state = unit.apply(
            &state,
            &event(
                0,
                10,
                "user/message",
                json!({ "source": { "kind": "user" } }),
            ),
        );
        state = unit.apply(&state, &event(1, 11, "turn/start", json!({ "turn": 1 })));
        state = unit.apply(
            &state,
            &event(2, 12, "assistant/message", json!({ "turn": 1, "step": 0 })),
        );
        assert_eq!(state, json!({ "blank": false, "lastPromptAt": 10_i64 }));
    }

    #[test]
    fn validation_rejects_malformed_states() {
        let unit = SessionListMetadataProjectionUnit::new();
        assert!(!unit.validate_state(&json!({ "blank": true })));
        assert!(!unit.validate_state(&json!({
            "blank": true,
            "lastPromptAt": null,
            "extra": 1,
        })));
        assert!(!unit.validate_state(&json!({ "blank": "yes", "lastPromptAt": null })));
        assert!(unit.validate_state(&json!({ "blank": false, "lastPromptAt": 5 })));
    }
}
