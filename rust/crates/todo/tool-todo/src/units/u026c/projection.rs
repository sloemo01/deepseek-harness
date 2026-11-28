//! The `todos` session projection, ported from the oracle's
//! `ctx.sessionProjections.register` call in
//! `packages/todo/tool-todo/src/index.ts`.
//!
//! Standing-plan fold: latest whole `todo/write` list, cleared by the next
//! `turn/start` (`turn/end` keeps the finished checklist visible); `null`
//! before the first write or after a later turn begins; every other event
//! returns the same state reference.

use dsh_prelude::serde_json::Value;

use super::types::{TODO_WRITE_EVENT, TODOS_PROJECTION_KEY, TodoItem, TodoWriteData};

/// The registration's `stateVersion` in the oracle. Persisted projection state
/// written by an older version is discarded rather than migrated.
pub const STATE_VERSION: u32 = 2;

/// The oracle keeps the projection out of Session summary payloads
/// (`wire.summary: false`), with `null` kept outside the exclusion mark so the
/// pre-first-write value stays expressible.
pub const SUMMARY_INCLUDED: bool = false;

/// The state of the `todos` projection: the agent's current whole todo list
/// (the latest `todo/write` snapshot), or `None` before the first write.
pub type TodosState = Option<Vec<TodoItem>>;

/// `init` of the oracle registration: `null` before the first write.
pub fn init() -> TodosState {
    None
}

/// One fold step of the oracle registration.
///
/// - `todo/write` replaces the state with the event's complete list
///   (whole-value rule: every write carries the complete replacement list, so
///   the fold is last-wins);
/// - `turn/start` resets the state to `None`;
/// - every other event returns the state unchanged.
///
/// The event payload is a durable/file-boundary value, so malformed
/// `todo/write` data is a loud decode failure rather than a silent skip.
pub fn apply(
    state: TodosState,
    event_type: &str,
    data: &Value,
) -> Result<TodosState, dsh_prelude::serde_json::Error> {
    if event_type == TODO_WRITE_EVENT {
        let decoded: TodoWriteData = dsh_prelude::serde_json::from_value(data.clone())?;
        return Ok(Some(decoded.todos));
    }
    if event_type == "turn/start" {
        return Ok(None);
    }
    Ok(state)
}

/// The wire view of the projection (`wire.view` in the oracle): the identity
/// projection — the state is the view.
pub fn view(state: &TodosState) -> TodosState {
    state.clone()
}

/// Validate one decoded wire payload against the oracle's `todosProjectionSchema`:
/// `zod.union([array of {content: string, status: enum}, null])`. Zod object
/// semantics strip unknown keys rather than rejecting them, so validation
/// checks only the declared shape; array items require both declared keys.
pub fn state_wire_valid(value: &Value) -> bool {
    if value.is_null() {
        return true;
    }
    let Some(items) = value.as_array() else {
        return false;
    };
    items.iter().all(|item| {
        let Some(map) = item.as_object() else {
            return false;
        };
        let content_ok = map.get("content").is_some_and(Value::is_string);
        let status_ok = map
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|s| matches!(s, "pending" | "in_progress" | "completed"));
        content_ok && status_ok
    })
}

/// The projection key this unit registers.
pub fn projection_key() -> &'static str {
    TODOS_PROJECTION_KEY
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn write_event(items: &[(&str, &str)]) -> Value {
        json!({
            "todos": items.iter().map(|(content, status)| json!({
                "content": content,
                "status": status,
            })).collect::<Vec<_>>()
        })
    }

    #[test]
    fn fold_is_last_write_wins() {
        let state = init();
        assert_eq!(state, None);
        let state = apply(state, "todo/write", &write_event(&[("a", "pending")])).unwrap();
        assert_eq!(state.as_ref().unwrap().len(), 1);
        let state = apply(
            state,
            "todo/write",
            &write_event(&[("b", "completed"), ("c", "in_progress")]),
        )
        .unwrap();
        assert_eq!(state.as_ref().unwrap().len(), 2);
        assert_eq!(state.as_ref().unwrap()[0].content, "b");
    }

    #[test]
    fn turn_start_clears_but_turn_end_keeps_the_list() {
        let state = apply(init(), "todo/write", &write_event(&[("a", "completed")])).unwrap();
        let state = apply(state, "turn/end", &json!({})).unwrap();
        assert!(
            state.is_some(),
            "turn/end keeps the finished checklist visible"
        );
        let state = apply(state, "turn/start", &json!({})).unwrap();
        assert_eq!(state, None);
    }

    #[test]
    fn unrelated_events_return_the_state_unchanged() {
        let state = apply(init(), "todo/write", &write_event(&[("a", "pending")])).unwrap();
        let before = state.clone();
        let state = apply(state, "assistant/message", &json!({})).unwrap();
        assert_eq!(state, before);
    }

    #[test]
    fn malformed_write_data_fails_loud() {
        assert!(apply(init(), "todo/write", &json!({"todos": "nope"})).is_err());
    }

    #[test]
    fn wire_validation_matches_the_zod_union() {
        assert!(state_wire_valid(&Value::Null));
        assert!(state_wire_valid(&json!([])));
        assert!(state_wire_valid(&write_event(&[("a", "pending")])["todos"]));
        assert!(!state_wire_valid(
            &json!([{"content": 1, "status": "pending"}])
        ));
        assert!(!state_wire_valid(
            &json!([{"content": "a", "status": "done"}])
        ));
        assert!(!state_wire_valid(&json!([{"content": "a"}])));
        assert!(!state_wire_valid(&json!("null")));
        // Zod strips unknown object keys instead of rejecting them.
        assert!(state_wire_valid(
            &json!([{"content": "a", "status": "pending", "extra": 1}])
        ));
    }

    #[test]
    fn registration_constants_match_the_oracle() {
        assert_eq!(projection_key(), "todos");
        assert_eq!(STATE_VERSION, 2);
        assert!(!SUMMARY_INCLUDED);
        assert_eq!(view(&Some(vec![])), Some(vec![]));
    }
}
