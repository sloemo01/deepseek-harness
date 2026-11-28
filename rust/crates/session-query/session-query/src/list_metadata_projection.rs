//! Owner fold for the `sessionListMetadata` session projection.
//!
//! Native port of `sessionListMetadataDefinition` from
//! `packages/session-query/session-query/src/list-metadata.ts` (state version
//! 1). The fold advances blankness and human-prompt recency without retaining
//! history:
//! - `blank` starts `true` and becomes permanently `false` at the first
//!   `turn/start` event.
//! - `lastPromptAt` is the commit time of the newest `user/message` whose
//!   `data.source.kind` is exactly `"user"`; messages from any other source do
//!   not count.
//! - The wire view IS the state; the oracle declares no `summary` override,
//!   so the Session summary default is `true`.

use serde_json::Value;

use crate::units::u026c::types::SessionListMetadata;

/// Projection key owned by this unit
/// (`SessionProjectionMap['sessionListMetadata']`).
pub const SESSION_LIST_METADATA_PROJECTION_KEY: &str = "sessionListMetadata";

/// Persisted-state invalidation version declared by the TypeScript unit.
pub const SESSION_LIST_METADATA_STATE_VERSION: u32 = 1;

pub fn initial_session_list_metadata_state() -> SessionListMetadata {
    SessionListMetadata {
        blank: true,
        last_prompt_at: None,
    }
}

/// Advance blankness and human-prompt recency for one committed event.
pub fn apply_session_list_metadata(
    state: &SessionListMetadata,
    kind: &str,
    time: i64,
    data: &Value,
) -> SessionListMetadata {
    let blank = state.blank && kind != "turn/start";
    let is_human_prompt = kind == "user/message"
        && data
            .get("source")
            .and_then(|source| source.get("kind"))
            .and_then(Value::as_str)
            == Some("user");
    let last_prompt_at = if is_human_prompt {
        Some(time)
    } else {
        state.last_prompt_at
    };
    if blank == state.blank && last_prompt_at == state.last_prompt_at {
        return *state;
    }
    SessionListMetadata {
        blank,
        last_prompt_at,
    }
}

/// Validate the strict persisted/wire shape `{ blank, lastPromptAt }`.
pub fn validate_session_list_metadata(value: &Value) -> bool {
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn init_is_blank_without_prompt() {
        let state = initial_session_list_metadata_state();
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            json!({ "blank": true, "lastPromptAt": null })
        );
        assert!(validate_session_list_metadata(
            &serde_json::to_value(state).unwrap()
        ));
    }

    #[test]
    fn turn_start_unblanks_permanently() {
        let mut state = initial_session_list_metadata_state();
        state = apply_session_list_metadata(&state, "turn/start", 100, &json!({ "turn": 1 }));
        assert!(!state.blank);
        let before = state;
        state = apply_session_list_metadata(&state, "turn/start", 200, &json!({ "turn": 2 }));
        assert_eq!(state, before);
    }

    #[test]
    fn human_prompt_records_event_time() {
        let mut state = initial_session_list_metadata_state();
        state = apply_session_list_metadata(
            &state,
            "user/message",
            1_700_000_000_000,
            &json!({ "source": { "kind": "user" } }),
        );
        assert_eq!(state.last_prompt_at, Some(1_700_000_000_000));
        state = apply_session_list_metadata(
            &state,
            "user/message",
            1_700_000_000_500,
            &json!({ "source": { "kind": "user" } }),
        );
        assert_eq!(state.last_prompt_at, Some(1_700_000_000_500));
    }

    #[test]
    fn non_user_sources_do_not_count_as_human_prompts() {
        let state = initial_session_list_metadata_state();
        for data in [
            json!({ "source": { "kind": "automation" } }),
            json!({ "source": { "kind": "schedule" } }),
            json!({ "source": {} }),
            json!({}),
        ] {
            assert_eq!(
                apply_session_list_metadata(&state, "user/message", 42, &data),
                state
            );
        }
    }

    #[test]
    fn oracle_sequence_turn_then_prompt() {
        let mut state = initial_session_list_metadata_state();
        state = apply_session_list_metadata(
            &state,
            "user/message",
            10,
            &json!({ "source": { "kind": "user" } }),
        );
        state = apply_session_list_metadata(&state, "turn/start", 11, &json!({ "turn": 1 }));
        state = apply_session_list_metadata(
            &state,
            "assistant/message",
            12,
            &json!({ "turn": 1, "step": 0 }),
        );
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            json!({ "blank": false, "lastPromptAt": 10 })
        );
    }

    #[test]
    fn validation_rejects_malformed_states() {
        assert!(!validate_session_list_metadata(&json!({ "blank": true })));
        assert!(!validate_session_list_metadata(&json!({
            "blank": true,
            "lastPromptAt": null,
            "extra": 1,
        })));
        assert!(!validate_session_list_metadata(
            &json!({ "blank": "yes", "lastPromptAt": null })
        ));
        assert!(validate_session_list_metadata(
            &json!({ "blank": false, "lastPromptAt": 5 })
        ));
    }
}
