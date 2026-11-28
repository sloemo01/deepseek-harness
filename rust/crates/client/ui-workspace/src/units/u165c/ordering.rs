//! Ordering, nesting, and reveal pipelines of the workspace browser, ported
//! from `rows/WorkspaceBrowser.tsx`. Everything here is a pure function over
//! the controller projections and the persisted view state.

use std::collections::{HashMap, HashSet};

use crate::units::u163a::model::{SessionId, SessionListState, WorkspaceId, WorkspaceView};
use crate::units::u163a::tree::{
    ArchivedFilter, FLAT_SESSION_ORDER_KEY, GroupNode, SessionOrderBy, SessionRowState,
    UNGROUPED_KEY, order_by_recency, owning_group_key, owning_parent_folder, pin_current_blank,
    reconcile_manual_order, session_member_ids,
};

/// Sessions outside every workspace, in list order. The flat list's archived
/// visibility is filtered later; membership here is accounting.
pub fn ungrouped_member_ids(
    list: &SessionListState,
    workspaces: &[WorkspaceView],
) -> Vec<SessionId> {
    let accounted: HashSet<&str> = workspaces
        .iter()
        .flat_map(|workspace| workspace.session_ids.iter().map(String::as_str))
        .collect();
    list.ids
        .iter()
        .filter(|id| list.by_id.contains_key(*id) && !accounted.contains(id.as_str()))
        .cloned()
        .collect()
}

/// Inputs the ordering pipeline shares across accounts.
pub struct OrderingInputs<'a> {
    pub list: &'a SessionListState,
    pub order_by: SessionOrderBy,
    pub session_order_by_account: &'a HashMap<String, Vec<SessionId>>,
    pub row_state: SessionRowState,
    /// The main-view session when it is blank: the one row pinned first.
    pub current_blank: Option<SessionId>,
}

fn order_account(
    member_ids: &[SessionId],
    account_key: &str,
    inputs: &OrderingInputs<'_>,
) -> Vec<SessionId> {
    let base_order = match inputs.order_by {
        SessionOrderBy::Updated => order_by_recency(member_ids, &inputs.list.by_id),
        SessionOrderBy::Manual => reconcile_manual_order(
            member_ids,
            inputs
                .session_order_by_account
                .get(account_key)
                .map(Vec::as_slice),
            &inputs.list.by_id,
            Some(&inputs.row_state),
        ),
    };
    let blank = inputs
        .current_blank
        .as_ref()
        .filter(|blank| member_ids.contains(*blank));
    pin_current_blank(&base_order, blank)
}

/// Browser-projected session order for one workspace account.
pub fn ordered_workspace_sessions(
    workspace: &WorkspaceView,
    inputs: &OrderingInputs<'_>,
) -> Vec<SessionId> {
    order_account(&workspace.session_ids, &workspace.workspace_id, inputs)
}

/// Browser-projected order for sessions outside every workspace.
pub fn ordered_ungrouped_sessions(
    member_ids: &[SessionId],
    inputs: &OrderingInputs<'_>,
) -> Vec<SessionId> {
    order_account(member_ids, UNGROUPED_KEY, inputs)
}

/// Browser-projected flat-list order.
pub fn ordered_flat_sessions(inputs: &OrderingInputs<'_>) -> Vec<SessionId> {
    let member_ids = session_member_ids(inputs.list);
    order_account(&member_ids, FLAT_SESSION_ORDER_KEY, inputs)
}

/// Every active account order, keyed the way `actions.setSessionOrder` and
/// `actions.setOrderBy` consume them.
pub fn active_session_orders(
    workspaces: &[WorkspaceView],
    ungrouped: &[SessionId],
    flat: &[SessionId],
) -> HashMap<String, Vec<SessionId>> {
    let mut orders = HashMap::new();
    for workspace in workspaces {
        orders.insert(
            workspace.workspace_id.clone(),
            workspace.session_ids.clone(),
        );
    }
    orders.insert(UNGROUPED_KEY.to_owned(), ungrouped.to_vec());
    orders.insert(FLAT_SESSION_ORDER_KEY.to_owned(), flat.to_vec());
    orders
}

/// First blank-pinning effect: while the workspace baseline is incomplete, a
/// first prompt can end blank pinning early. Preserve saved members by
/// prepending the blank id wherever the projected order leads with it but the
/// saved order does not. Returns the accounts to sync, or an empty map.
pub fn blank_pin_preservation_changes(
    active_orders: &HashMap<String, Vec<SessionId>>,
    session_order_by_account: &HashMap<String, Vec<SessionId>>,
    current_blank: &SessionId,
    workspace_phase_ready: bool,
) -> HashMap<String, Vec<SessionId>> {
    let mut changed = HashMap::new();
    for (key, ids) in active_orders {
        if key != FLAT_SESSION_ORDER_KEY && !workspace_phase_ready {
            // Workspaces whose stream phase is not ready cannot establish
            // departures yet; only the flat account syncs without it.
            continue;
        }
        let saved = session_order_by_account
            .get(key)
            .cloned()
            .unwrap_or_default();
        if ids.first() != Some(current_blank) || saved.first() == Some(current_blank) {
            continue;
        }
        let mut order = vec![current_blank.clone()];
        order.extend(saved.iter().filter(|id| *id != current_blank).cloned());
        changed.insert(key.clone(), order);
    }
    changed
}

/// Second blank-pinning effect: once the baseline is ready, any account whose
/// projected order now leads with the blank while its saved order does not
/// must sync the complete projected order.
pub fn blank_orders_moved(
    active_orders: &HashMap<String, Vec<SessionId>>,
    session_order_by_account: &HashMap<String, Vec<SessionId>>,
    current_blank: &SessionId,
) -> bool {
    active_orders.iter().any(|(key, ids)| {
        ids.first() == Some(current_blank)
            && session_order_by_account
                .get(key)
                .and_then(|saved| saved.first())
                != Some(current_blank)
    })
}

/// Workspace-id → parent workspace-id nesting map. Empty unless the tree mode
/// nests workspaces under their nearest registered ancestors.
pub fn workspace_parents(
    workspaces: &[WorkspaceView],
    nest_workspaces: bool,
) -> HashMap<String, Option<WorkspaceId>> {
    let mut parents = HashMap::new();
    if !nest_workspaces {
        for workspace in workspaces {
            parents.insert(workspace.workspace_id.clone(), None);
        }
        return parents;
    }
    let keys_by_path: HashMap<&str, &str> = workspaces
        .iter()
        .map(|workspace| (workspace.path.as_str(), workspace.workspace_id.as_str()))
        .collect();
    let paths: Vec<String> = workspaces.iter().map(|w| w.path.clone()).collect();
    for workspace in workspaces {
        let parent_path = owning_parent_folder(&workspace.path, &paths);
        let parent =
            parent_path.and_then(|path| keys_by_path.get(path.as_str()).map(|s| (*s).to_owned()));
        parents.insert(workspace.workspace_id.clone(), parent);
    }
    parents
}

/// Ancestor chain of `key` through the parents map, walking towards the root.
/// The key itself is not included.
pub fn ancestor_chain(
    key: Option<&str>,
    parents: &HashMap<String, Option<WorkspaceId>>,
) -> Vec<String> {
    let mut chain = Vec::new();
    let mut current = key.and_then(|key| parents.get(key).cloned()).flatten();
    while let Some(owner) = current {
        chain.push(owner.clone());
        current = parents.get(&owner).cloned().flatten();
    }
    chain
}

/// Explicit expansion wins; groups that are an ancestor of another workspace
/// default to expanded so their descendants stay visible.
pub fn expanded_groups(
    workspaces: &[WorkspaceView],
    group_expansion: &HashMap<String, bool>,
    parents: &HashMap<String, Option<WorkspaceId>>,
) -> Vec<String> {
    let ancestor_keys: HashSet<&str> = parents.values().flatten().map(String::as_str).collect();
    workspaces
        .iter()
        .map(|workspace| workspace.workspace_id.clone())
        .chain(std::iter::once(UNGROUPED_KEY.to_owned()))
        .filter(|key| {
            group_expansion
                .get(key)
                .copied()
                .unwrap_or_else(|| ancestor_keys.contains(key.as_str()))
        })
        .collect()
}

/// Groups nested under their nearest rendered ancestor. The archived-only
/// view drops empty groups, so an ancestor may be absent; descendants nest
/// under the nearest rendered one.
pub fn children_by_parent(
    groups: &[GroupNode],
    parents: &HashMap<String, Option<WorkspaceId>>,
) -> HashMap<Option<String>, Vec<String>> {
    let rendered: HashSet<&str> = groups.iter().map(|group| group.key.as_str()).collect();
    let mut children: HashMap<Option<String>, Vec<String>> = HashMap::new();
    for group in groups {
        let mut parent = parents.get(&group.key).cloned().flatten();
        while let Some(owner) = parent.clone() {
            if rendered.contains(owner.as_str()) {
                break;
            }
            parent = parents.get(&owner).cloned().flatten();
        }
        children.entry(parent).or_default().push(group.key.clone());
    }
    children
}

/// Is `key` nested at or below `root` through the parents map?
pub fn within_group(key: &str, root: &str, parents: &HashMap<String, Option<WorkspaceId>>) -> bool {
    let mut current = Some(key.to_owned());
    while let Some(owner) = current {
        if owner == root {
            return true;
        }
        current = parents.get(&owner).cloned().flatten();
    }
    false
}

/// A group hidden by a folded ancestor keeps its own expansion and rows but
/// must not raise its watermark.
pub fn under_folded_ancestor(
    key: &str,
    folded: &HashSet<&str>,
    parents: &HashMap<String, Option<WorkspaceId>>,
) -> bool {
    let mut current = parents.get(key).cloned().flatten();
    while let Some(owner) = current {
        if folded.contains(owner.as_str()) {
            return true;
        }
        current = parents.get(&owner).cloned().flatten();
    }
    false
}

/// Group owning the reveal target, only meaningful once the workspace stream
/// has a complete baseline.
pub fn reveal_group(
    workspaces: &[WorkspaceView],
    reveal_session_id: Option<&SessionId>,
    workspace_ready: bool,
) -> Option<String> {
    if !workspace_ready {
        return None;
    }
    reveal_session_id.map(|id| owning_group_key(workspaces, id))
}

/// Groups along the reveal target's ancestor chain that must be expanded:
/// a folded ancestor, or the reveal group itself unless explicitly expanded.
pub fn groups_to_expand_for_reveal(
    reveal_group: Option<&str>,
    group_expansion: &HashMap<String, bool>,
    parents: &HashMap<String, Option<WorkspaceId>>,
) -> Vec<String> {
    let mut expand = Vec::new();
    let mut key = reveal_group.map(str::to_owned);
    while let Some(current) = key {
        let explicit = group_expansion.get(&current).copied();
        let is_reveal_root = Some(current.as_str()) == reveal_group;
        if explicit == Some(false) || (is_reveal_root && explicit != Some(true)) {
            expand.push(current.clone());
        }
        key = parents.get(&current).cloned().flatten();
    }
    expand
}

/// The one-key auto-expansion effect: the current session's group expands
/// unless the user chose an explicit expansion state for it.
pub fn current_group_needs_expansion(
    current_group: Option<&str>,
    group_expansion: &HashMap<String, bool>,
) -> Option<String> {
    let key = current_group?;
    if group_expansion.contains_key(key) {
        None
    } else {
        Some(key.to_owned())
    }
}

/// `archivedFilter` read from persisted state: blobs written before the field
/// existed rehydrate without it and read as the default hide-archived view.
pub fn archived_filter_or_default(filter: Option<ArchivedFilter>) -> ArchivedFilter {
    filter.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u163a::model::SessionSummary;
    use std::collections::HashMap as Map;

    fn workspace(id: &str, path: &str, sessions: &[&str]) -> WorkspaceView {
        WorkspaceView {
            workspace_id: id.into(),
            path: path.into(),
            title: id.into(),
            created_at: String::new(),
            session_ids: sessions.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn list_with(ids: &[&str]) -> SessionListState {
        let mut list = SessionListState::default();
        for id in ids {
            list.ids.push((*id).to_owned());
            list.by_id.insert(
                (*id).to_owned(),
                SessionSummary {
                    id: (*id).to_owned(),
                    ..SessionSummary::default()
                },
            );
        }
        list
    }

    #[test]
    fn ungrouped_members_exclude_accounted() {
        let list = list_with(&["a", "b", "c"]);
        let workspaces = vec![workspace("w", "/w", &["a"])];
        assert_eq!(ungrouped_member_ids(&list, &workspaces), vec!["b", "c"]);
    }

    #[test]
    fn nesting_by_parent_folder() {
        let workspaces = vec![
            workspace("root", "/home/u/a", &[]),
            workspace("child", "/home/u/a/b", &[]),
        ];
        let parents = workspace_parents(&workspaces, true);
        assert_eq!(parents.get("child"), Some(&Some("root".to_owned())));
        assert_eq!(parents.get("root"), Some(&None));
        let flat = workspace_parents(&workspaces, false);
        assert_eq!(flat.get("child"), Some(&None));
    }

    #[test]
    fn expanded_groups_defaults_ancestors_open() {
        let workspaces = vec![
            workspace("root", "/a", &[]),
            workspace("child", "/a/b", &[]),
        ];
        let parents = workspace_parents(&workspaces, true);
        let expanded = expanded_groups(&workspaces, &Map::new(), &parents);
        assert!(expanded.contains(&"root".to_owned()));
        assert!(!expanded.contains(&"child".to_owned()));
        // Explicit collapse wins over the ancestor default.
        let mut expansion = Map::new();
        expansion.insert("root".to_owned(), false);
        let expanded = expanded_groups(&workspaces, &expansion, &parents);
        assert!(!expanded.contains(&"root".to_owned()));
    }

    #[test]
    fn children_skip_unrendered_ancestors() {
        let workspaces = vec![
            workspace("root", "/a", &[]),
            workspace("mid", "/a/b", &[]),
            workspace("leaf", "/a/b/c", &[]),
        ];
        let parents = workspace_parents(&workspaces, true);
        // Only root and leaf rendered (archived-only dropped mid).
        let groups = vec![
            GroupNode {
                key: "root".into(),
                ..GroupNode::default()
            },
            GroupNode {
                key: "leaf".into(),
                ..GroupNode::default()
            },
        ];
        let children = children_by_parent(&groups, &parents);
        assert_eq!(
            children.get(&Some("root".to_owned())).map(Vec::as_slice),
            Some(&["leaf".to_owned()][..])
        );
    }

    #[test]
    fn within_group_walks_up() {
        let workspaces = vec![
            workspace("root", "/a", &[]),
            workspace("child", "/a/b", &[]),
        ];
        let parents = workspace_parents(&workspaces, true);
        assert!(within_group("child", "root", &parents));
        assert!(within_group("root", "root", &parents));
        assert!(!within_group("root", "child", &parents));
    }

    #[test]
    fn reveal_expansion_covers_folded_ancestors() {
        let workspaces = vec![
            workspace("root", "/a", &[]),
            workspace("child", "/a/b", &[]),
        ];
        let parents = workspace_parents(&workspaces, true);
        let mut expansion = Map::new();
        expansion.insert("root".to_owned(), false);
        let expand = groups_to_expand_for_reveal(Some("child"), &expansion, &parents);
        assert!(expand.contains(&"child".to_owned()));
        assert!(expand.contains(&"root".to_owned()));
    }

    #[test]
    fn blank_preservation_only_before_baseline() {
        let mut active = HashMap::new();
        active.insert("w".to_owned(), vec!["blank".to_owned(), "x".to_owned()]);
        active.insert(
            FLAT_SESSION_ORDER_KEY.to_owned(),
            vec!["blank".to_owned(), "x".to_owned()],
        );
        let saved = HashMap::new();
        // Workspace not ready: only the flat account syncs.
        let changed = blank_pin_preservation_changes(&active, &saved, &"blank".to_owned(), false);
        assert_eq!(changed.len(), 1);
        assert!(changed.contains_key(FLAT_SESSION_ORDER_KEY));
        assert_eq!(changed[FLAT_SESSION_ORDER_KEY][0], "blank");
        // Ready: both sync.
        let changed = blank_pin_preservation_changes(&active, &saved, &"blank".to_owned(), true);
        assert_eq!(changed.len(), 2);
    }

    #[test]
    fn blank_moved_detection() {
        let mut active = HashMap::new();
        active.insert("w".to_owned(), vec!["blank".to_owned()]);
        let saved = HashMap::new();
        assert!(blank_orders_moved(&active, &saved, &"blank".to_owned()));
        let mut saved = HashMap::new();
        saved.insert("w".to_owned(), vec!["blank".to_owned()]);
        assert!(!blank_orders_moved(&active, &saved, &"blank".to_owned()));
    }

    #[test]
    fn manual_ordering_pins_blank_first() {
        let mut list = list_with(&["x", "blank"]);
        list.by_id.get_mut("blank").unwrap().blank = true;
        let workspaces = vec![workspace("w", "/w", &["x", "blank"])];
        let row_state = SessionRowState::default();
        let inputs = OrderingInputs {
            list: &list,
            order_by: SessionOrderBy::Manual,
            session_order_by_account: &HashMap::new(),
            row_state,
            current_blank: Some("blank".to_owned()),
        };
        let order = ordered_workspace_sessions(&workspaces[0], &inputs);
        assert_eq!(order[0], "blank");
    }
}
