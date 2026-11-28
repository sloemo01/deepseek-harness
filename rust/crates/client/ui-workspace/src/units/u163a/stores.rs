//! Persisted workspace-browser viewing state (`dsh.workspace.view.v5`).

use std::collections::HashMap;

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u163a::model::{SessionId, SessionSummary};
use crate::units::u163a::tree::{ArchivedFilter, SessionRowState, reconcile_manual_order};

pub const WORKSPACE_VIEW_PERSIST_KEY: &str = "dsh.workspace.view.v5";
pub use crate::units::u163a::tree::FLAT_SESSION_ORDER_KEY;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionGroupBy {
    #[default]
    Workspace,
    WorkspaceTree,
    Flat,
}

pub use crate::units::u163a::tree::SessionOrderBy;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", default, rename_all = "camelCase")]
pub struct WorkspaceViewState {
    pub group_by: SessionGroupBy,
    pub order_by: SessionOrderBy,
    /// Explicit group expansion keyed by Workspace identity, including tree descendants.
    pub group_expansion: HashMap<String, bool>,
    /// Saved manual order per Workspace group plus the flat-list account.
    pub session_order_by_account: HashMap<String, Vec<String>>,
    /// Omitted by pre-filter-v5 snapshots and read as the default filter.
    #[serde(default)]
    pub archived_filter: ArchivedFilter,
}

impl Default for WorkspaceViewState {
    fn default() -> Self {
        Self {
            group_by: SessionGroupBy::Workspace,
            order_by: SessionOrderBy::Updated,
            group_expansion: HashMap::new(),
            session_order_by_account: HashMap::new(),
            archived_filter: ArchivedFilter::Default,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SessionOrderSource {
    pub members: HashMap<String, Vec<SessionId>>,
    pub summaries: HashMap<SessionId, SessionSummary>,
    pub row_state: SessionRowState,
}

/// Complete mutation API of the browser viewing store. Methods mirror the
/// TypeScript actions one-for-one but are ordinary Rust `&mut` operations.
#[derive(Clone, Debug, Default)]
pub struct WorkspaceViewStore {
    state: WorkspaceViewState,
}

impl WorkspaceViewStore {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn from_state(state: WorkspaceViewState) -> Self {
        Self { state }
    }
    pub fn state(&self) -> &WorkspaceViewState {
        &self.state
    }
    pub fn into_state(self) -> WorkspaceViewState {
        self.state
    }

    pub fn set_group_by(&mut self, mode: SessionGroupBy) {
        self.state.group_by = mode;
    }

    pub fn set_order_by(
        &mut self,
        mode: SessionOrderBy,
        initial_orders: &HashMap<String, Vec<String>>,
    ) {
        if mode == self.state.order_by {
            return;
        }
        self.state.session_order_by_account = if mode == SessionOrderBy::Manual {
            initial_orders.clone()
        } else {
            HashMap::new()
        };
        self.state.order_by = mode;
    }

    pub fn set_group_expanded(&mut self, key: impl Into<String>, expanded: bool) {
        self.state.group_expansion.insert(key.into(), expanded);
    }

    /// Drop expansion/order accounts of Workspaces no longer listed. The v4
    /// `sessionUpdatedAtByAccount` migration residue is intentionally absent
    /// from the Rust representation, matching the TypeScript delete.
    pub fn retain_account_keys(&mut self, workspace_keys: &[String]) {
        self.state
            .group_expansion
            .retain(|key, _| workspace_keys.iter().any(|k| k == key));
        self.state
            .session_order_by_account
            .retain(|key, _| workspace_keys.iter().any(|k| k == key));
    }

    pub fn sync_session_orders(&mut self, orders: &HashMap<String, Vec<String>>) {
        if self.state.order_by != SessionOrderBy::Manual {
            return;
        }
        for (account, order) in orders {
            self.state
                .session_order_by_account
                .insert(account.clone(), order.clone());
        }
    }

    pub fn set_session_order(
        &mut self,
        account_key: impl Into<String>,
        order: Vec<String>,
        initial_orders: &HashMap<String, Vec<String>>,
    ) {
        if self.state.order_by == SessionOrderBy::Updated {
            self.state.session_order_by_account = initial_orders.clone();
        } else {
            for (account, order) in initial_orders {
                self.state
                    .session_order_by_account
                    .insert(account.clone(), order.clone());
            }
        }
        self.state.order_by = SessionOrderBy::Manual;
        self.state
            .session_order_by_account
            .insert(account_key.into(), order);
    }

    /// Lead a newly pinned Session in the selected accounts after reconciling
    /// every account against the memberships current at completion.
    pub fn pin_session_order(
        &mut self,
        session_id: &str,
        account_keys: &[String],
        source: &SessionOrderSource,
    ) {
        let mut next = HashMap::new();
        for (key, members) in &source.members {
            let saved = self.state.session_order_by_account.get(key).cloned();
            let mut order = reconcile_manual_order(
                members,
                saved.as_deref(),
                &source.summaries,
                Some(&source.row_state),
            );
            if account_keys.iter().any(|account| account == key) {
                order.retain(|id| id != session_id);
                order.insert(0, session_id.to_owned());
            }
            next.insert(key.clone(), order);
        }
        self.state.session_order_by_account = next;
    }

    pub fn set_archived_filter(&mut self, filter: ArchivedFilter) {
        self.state.archived_filter = filter;
    }
}

/// Every account's complete membership: each Workspace, Ungrouped, and the flat list.
pub fn pin_order_source(
    workspaces: &[crate::units::u163a::model::WorkspaceView],
    list: &crate::units::u163a::model::SessionListState,
    row_state: SessionRowState,
) -> SessionOrderSource {
    let mut accounted = std::collections::HashSet::new();
    let mut members = HashMap::new();
    for workspace in workspaces {
        accounted.extend(workspace.session_ids.iter().cloned());
        members.insert(
            workspace.workspace_id.clone(),
            workspace.session_ids.clone(),
        );
    }
    members.insert(
        crate::units::u163a::tree::UNGROUPED_KEY.into(),
        list.ids
            .iter()
            .filter(|id| list.by_id.contains_key(*id) && !accounted.contains(*id))
            .cloned()
            .collect(),
    );
    members.insert(
        FLAT_SESSION_ORDER_KEY.into(),
        crate::units::u163a::tree::session_member_ids(list),
    );
    SessionOrderSource {
        members,
        summaries: list.by_id.clone(),
        row_state,
    }
}

/// The accounts a pinned Session leads: its group (or Ungrouped) and the flat list.
pub fn pin_order_accounts(
    workspaces: &[crate::units::u163a::model::WorkspaceView],
    session_id: &str,
) -> Vec<String> {
    vec![
        crate::units::u163a::tree::owning_group_key(workspaces, session_id),
        FLAT_SESSION_ORDER_KEY.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_manual_seeds_orders_once_and_pin_fronts_accounts() {
        let mut store = WorkspaceViewStore::new();
        let initial = HashMap::from([("w".to_string(), vec!["a".to_string(), "b".to_string()])]);
        store.set_order_by(SessionOrderBy::Manual, &initial);
        assert_eq!(store.state().session_order_by_account, initial);
        let summaries = HashMap::from([
            (
                "a".to_string(),
                SessionSummary {
                    id: "a".into(),
                    updated_at: 1,
                    ..Default::default()
                },
            ),
            (
                "b".to_string(),
                SessionSummary {
                    id: "b".into(),
                    updated_at: 2,
                    ..Default::default()
                },
            ),
        ]);
        let source = SessionOrderSource {
            members: HashMap::from([("w".to_string(), vec!["a".to_string(), "b".to_string()])]),
            summaries,
            row_state: SessionRowState::default(),
        };
        store.pin_session_order("b", &["w".to_string()], &source);
        assert_eq!(store.state().session_order_by_account["w"], vec!["b", "a"]);
    }
}
