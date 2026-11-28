//! `todo_write` tool contract and durable session todo projection.
//!
//! Ported from `packages/todo/tool-todo/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const TOOL_TODO_WRITE_NAME: &str = "todo_write";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    pub status: TodoStatus,
}

/// Validate todo list invariants (nonempty unique IDs, nonempty content).
pub fn validate_todo_items(items: &[TodoItem]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for item in items {
        if item.id.trim().is_empty() {
            return Err("todo item id must be nonempty".into());
        }
        if !seen.insert(item.id.as_str()) {
            return Err(format!("duplicate todo item id `{}`", item.id));
        }
        if item.content.trim().is_empty() {
            return Err(format!("todo item `{}` content must be nonempty", item.id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_unique_ids_and_nonempty_content() {
        let ok = vec![
            TodoItem {
                id: "1".into(),
                content: "Build".into(),
                status: TodoStatus::InProgress,
            },
            TodoItem {
                id: "2".into(),
                content: "Test".into(),
                status: TodoStatus::Pending,
            },
        ];
        assert!(validate_todo_items(&ok).is_ok());

        let dup = vec![
            TodoItem {
                id: "1".into(),
                content: "A".into(),
                status: TodoStatus::Pending,
            },
            TodoItem {
                id: "1".into(),
                content: "B".into(),
                status: TodoStatus::Pending,
            },
        ];
        assert!(validate_todo_items(&dup).is_err());
    }
}
