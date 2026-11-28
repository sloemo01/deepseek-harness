//! Pure types of the todo domain, ported from
//! `packages/todo/tool-todo/src/types.ts`: the `todo/write` whole-list
//! snapshot payload and the `todos` projection payload, free of host-side
//! service imports. Both host and client consumers share these types, mirroring
//! the oracle's single-source `./types` projection re-exported by `./client`.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Session event type carrying a whole-list todo snapshot. Latest write wins
/// on replay; log-only UI state, never derived history.
pub const TODO_WRITE_EVENT: &str = "todo/write";

/// Projection key under which the current whole todo list is exposed.
pub const TODOS_PROJECTION_KEY: &str = "todos";

/// Lifecycle state of one todo entry, with the exact wire spellings the model,
/// the session log, and the projection schema share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoStatus {
    #[serde(rename = "pending")]
    Pending,
    #[serde(rename = "in_progress")]
    InProgress,
    #[serde(rename = "completed")]
    Completed,
}

impl TodoStatus {
    /// The valid statuses as a runtime ordered list, matching the oracle's
    /// `STATUSES` constant order used in the tool's parameter enum.
    pub const ALL: [TodoStatus; 3] = [
        TodoStatus::Pending,
        TodoStatus::InProgress,
        TodoStatus::Completed,
    ];

    /// The wire spelling of this status.
    pub fn as_str(self) -> &'static str {
        match self {
            TodoStatus::Pending => "pending",
            TodoStatus::InProgress => "in_progress",
            TodoStatus::Completed => "completed",
        }
    }
}

/// One entry in an agent's todo list — the unit of the `todo/write`
/// whole-list snapshot.
///
/// Deliberately minimal: a human-readable `content` line and a three-state
/// `status`. No id, priority, or `activeForm` — the list is replaced wholesale
/// on every write (last-write-wins), so entries need no stable identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    /// What this task is — a short imperative line shown in the UI.
    pub content: String,
    /// Lifecycle state. `in_progress` marks a task being worked now; parallel
    /// work may mark several.
    pub status: TodoStatus,
}

/// Payload of the `todo/write` session event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoWriteData {
    pub todos: Vec<TodoItem>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{from_value, json, to_value};

    #[test]
    fn status_wire_spellings_match_the_oracle() {
        assert_eq!(TodoStatus::Pending.as_str(), "pending");
        assert_eq!(TodoStatus::InProgress.as_str(), "in_progress");
        assert_eq!(TodoStatus::Completed.as_str(), "completed");
        assert_eq!(
            to_value(TodoStatus::InProgress).unwrap(),
            json!("in_progress")
        );
        assert_eq!(
            from_value::<TodoStatus>(json!("completed")).unwrap(),
            TodoStatus::Completed
        );
        assert!(from_value::<TodoStatus>(json!("done")).is_err());
    }

    #[test]
    fn event_payload_round_trips() {
        let data = TodoWriteData {
            todos: vec![TodoItem {
                content: "write tests".into(),
                status: TodoStatus::InProgress,
            }],
        };
        let wire = json!({"todos":[{"content":"write tests","status":"in_progress"}]});
        assert_eq!(to_value(&data).unwrap(), wire);
        assert_eq!(from_value::<TodoWriteData>(wire).unwrap(), data);
    }
}
