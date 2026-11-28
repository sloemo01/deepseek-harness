//! Session query service: filtering, sorting, pagination, and full-text search over sessions.
//!
//! Ported from `packages/session-query/session-query/src/index.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionIndexRow {
    pub session_id: String,
    pub title: String,
    pub workspace_id: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub event_count: u64,
    pub archived: bool,
    pub pinned: bool,
    pub searchable_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionQueryFilter {
    pub workspace_id: Option<String>,
    pub include_archived: bool,
    pub query: Option<String>,
    pub limit: Option<usize>,
    pub offset: usize,
}

/// Filter, rank (pinned first, then newest `updated_at_ms`), and paginate session rows.
pub fn query_sessions(
    rows: &[SessionIndexRow],
    filter: &SessionQueryFilter,
) -> Vec<SessionIndexRow> {
    let q_lower = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut matched: Vec<SessionIndexRow> = rows
        .iter()
        .filter(|r| filter.include_archived || !r.archived)
        .filter(|r| {
            filter
                .workspace_id
                .as_deref()
                .is_none_or(|ws| r.workspace_id.as_deref() == Some(ws))
        })
        .filter(|r| {
            q_lower.as_deref().is_none_or(|q| {
                r.title.to_ascii_lowercase().contains(q)
                    || r.searchable_text.to_ascii_lowercase().contains(q)
            })
        })
        .cloned()
        .collect();

    matched.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
            .then_with(|| a.session_id.cmp(&b.session_id))
    });

    let iter = matched.into_iter().skip(filter.offset);
    match filter.limit {
        Some(lim) => iter.take(lim).collect(),
        None => iter.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_orders_pinned_before_recent() {
        let rows = vec![
            SessionIndexRow {
                session_id: "s1".into(),
                title: "Old pinned".into(),
                workspace_id: Some("w1".into()),
                created_at_ms: 1,
                updated_at_ms: 10,
                event_count: 5,
                archived: false,
                pinned: true,
                searchable_text: "sqlite".into(),
            },
            SessionIndexRow {
                session_id: "s2".into(),
                title: "Newer".into(),
                workspace_id: Some("w1".into()),
                created_at_ms: 2,
                updated_at_ms: 20,
                event_count: 3,
                archived: false,
                pinned: false,
                searchable_text: "sqlite query".into(),
            },
        ];
        let res = query_sessions(
            &rows,
            &SessionQueryFilter {
                query: Some("sqlite".into()),
                ..Default::default()
            },
        );
        assert_eq!(res[0].session_id, "s1");
        assert_eq!(res[1].session_id, "s2");
    }
}
