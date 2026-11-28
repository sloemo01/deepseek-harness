//! `session_list` tool contract: paginated listing and concise summary rendering.
//!
//! Ported from `packages/session-query/tool-session-list/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const TOOL_SESSION_LIST_NAME: &str = "session_list";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionListArgs {
    pub workspace_id: Option<String>,
    pub query: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionListItem {
    pub session_id: String,
    pub title: String,
    pub updated_at_ms: i64,
    pub turn_count: u64,
}

pub fn format_session_list(items: &[SessionListItem]) -> String {
    if items.is_empty() {
        return "No sessions found.".into();
    }
    items
        .iter()
        .map(|it| {
            format!(
                "- {} ({}, {} turns)",
                it.title, it.session_id, it.turn_count
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_empty_and_nonempty_lists() {
        assert_eq!(format_session_list(&[]), "No sessions found.");
        let s = format_session_list(&[SessionListItem {
            session_id: "s1".into(),
            title: "Main".into(),
            updated_at_ms: 1,
            turn_count: 2,
        }]);
        assert!(s.contains("Main (s1, 2 turns)"));
    }
}
