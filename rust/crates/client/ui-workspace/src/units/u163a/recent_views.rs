//! Recently viewed Sessions that keep their history stream after leaving the main view.

use std::collections::HashSet;

use crate::units::u163a::model::{SessionId, SessionListState, SessionStatuses, WorkspaceSnapshot};

/// Pure attention-ordered retention policy. The session controller supplies
/// reference acquire/release side effects; this type records only user order
/// and derives the exact wanted set. Keeping the side effect outside makes the
/// re-entrancy-sensitive policy deterministic and testable in native Rust.
#[derive(Clone, Debug, Default)]
pub struct RecentSessionViews {
    /// Sessions the main view left that are still candidates, most recent first.
    order: Vec<SessionId>,
    current: Option<SessionId>,
}

impl RecentSessionViews {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the Session the main view shows now. The previously shown Session
    /// leads the candidate order unless it is still current.
    pub fn show(&mut self, session_id: Option<SessionId>) {
        let previous = self.current.clone();
        if let Some(previous) = previous.filter(|previous| Some(previous) != session_id.as_ref()) {
            self.order.retain(|id| id != &previous);
            self.order.insert(0, previous);
        }
        if let Some(current) = &session_id {
            self.order.retain(|id| id != current);
        }
        self.current = session_id;
    }

    pub fn current(&self) -> Option<&SessionId> {
        self.current.as_ref()
    }
    pub fn order(&self) -> &[SessionId] {
        &self.order
    }

    /// The candidates to keep, in order: every eligible Session needing
    /// attention plus the first `limit` others. `None` means the synced Host
    /// limit has not arrived yet and every counted Session is kept.
    pub fn selected(
        &self,
        list: &SessionListState,
        workspaces: &WorkspaceSnapshot,
        statuses: &SessionStatuses,
        limit: Option<usize>,
    ) -> Vec<SessionId> {
        let eligible: Vec<_> = self
            .order
            .iter()
            .filter(|id| Some(*id) != self.current.as_ref())
            .filter(|id| is_eligible(id, list, workspaces))
            .cloned()
            .collect();
        let counted: Vec<_> = eligible
            .iter()
            .filter(|id| {
                !needs_attention(id, list, statuses)
                    && list
                        .by_id
                        .get(*id)
                        .and_then(|s| s.retained_by.get("mainView"))
                        .copied()
                        .unwrap_or(0)
                        == 0
            })
            .cloned()
            .collect();
        let counted_ids: HashSet<_> = counted.iter().collect();
        let pinned: HashSet<_> = workspaces.pinned_session_ids.iter().collect();
        let mut ranked = Vec::new();
        ranked.extend(counted.iter().filter(|id| pinned.contains(*id)).cloned());
        ranked.extend(counted.iter().filter(|id| !pinned.contains(*id)).cloned());
        let keep_count = limit.unwrap_or(usize::MAX);
        let kept: HashSet<_> = ranked.into_iter().take(keep_count).collect();
        eligible
            .into_iter()
            .filter(|id| kept.contains(id) || !counted_ids.contains(id))
            .collect()
    }

    /// Drop candidates not present in `selected`; retention backends call this
    /// after a failed acquire or when their snapshot subscriptions stop.
    pub fn retain_only(&mut self, selected: &[SessionId]) {
        let wanted: HashSet<_> = selected.iter().collect();
        self.order.retain(|id| wanted.contains(id));
    }
}

/// Whether a left Session may be kept: it is listed, not blank, and not archived.
pub fn is_eligible(
    session_id: &str,
    list: &SessionListState,
    workspaces: &WorkspaceSnapshot,
) -> bool {
    list.by_id.get(session_id).is_some_and(|row| !row.blank)
        && !workspaces
            .archived_session_ids
            .iter()
            .any(|id| id == session_id)
}

/// Whether the user is likely to return: it runs, awaits the user, or has an unread completion.
pub fn needs_attention(
    session_id: &str,
    list: &SessionListState,
    statuses: &SessionStatuses,
) -> bool {
    let summary_running = list.by_id.get(session_id).is_some_and(|s| s.running);
    let status = statuses.get(session_id);
    summary_running
        || status
            .is_some_and(|s| s.running || s.pending_interaction.is_some() || s.completion_unread)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u163a::model::{SessionStatus, SessionSummary};

    #[test]
    fn attention_is_uncounted_and_unpinned_evicts_first() {
        let mut views = RecentSessionViews::new();
        views.show(Some("a".into()));
        views.show(Some("b".into()));
        views.show(Some("c".into()));
        views.show(None);
        let mut list = SessionListState::default();
        for id in ["a", "b", "c"] {
            list.by_id.insert(
                id.into(),
                SessionSummary {
                    id: id.into(),
                    ..Default::default()
                },
            );
        }
        list.by_id.get_mut("a").unwrap().running = true;
        let workspaces = WorkspaceSnapshot {
            pinned_session_ids: vec!["b".into()],
            ..Default::default()
        };
        assert_eq!(
            views.selected(&list, &workspaces, &SessionStatuses::new(), Some(1)),
            vec!["b", "a"]
        );
        let mut statuses = SessionStatuses::new();
        statuses.insert(
            "c".into(),
            SessionStatus {
                completion_unread: true,
                ..Default::default()
            },
        );
        assert_eq!(
            views.selected(&list, &workspaces, &statuses, Some(1)),
            vec!["c", "b", "a"]
        );
    }
}
