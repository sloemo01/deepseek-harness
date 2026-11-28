//! Workspace browser tree derivation.
//!
//! This is a faithful port of `client/tree.ts`: authoritative Workspace
//! membership supplies grouping, local expansion/manual-order state supplies
//! presentation order, subagent rows stay in their parent's catalog, blank
//! sessions are visible only while selected, and archived rows follow one
//! global filter without losing their accounting slots.

use std::collections::{HashMap, HashSet};

use crate::units::u163a::text_search::{SearchKeys, TextSearchIndex};
use crate::units::u165a::model::{
    ContentSearchPage, SessionId, SessionListState, SessionPendingInteractionStatus,
    SessionStatuses, SessionSummary, WorkspaceId, WorkspaceView,
};

pub const UNGROUPED_KEY: &str = "";
pub const FLAT_SESSION_ORDER_KEY: &str = "__flat_session_order__";

pub fn owning_group_key(workspaces: &[WorkspaceView], session_id: &str) -> String {
    workspaces
        .iter()
        .find(|workspace| workspace.session_ids.iter().any(|id| id == session_id))
        .map(|workspace| workspace.workspace_id.clone())
        .unwrap_or_default()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionNode {
    pub id: SessionId,
    /// Stored title, or empty. Renderers localize blank/unnamed labels.
    pub title: String,
    pub blank: bool,
    pub pending_interaction: Option<SessionPendingInteractionStatus>,
    pub running: bool,
    pub running_subagent_count: usize,
    pub completed: bool,
    pub failed: bool,
    pub pinned: bool,
    pub archived: bool,
    pub updated_at: u64,
    pub cwd: Option<String>,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    Hash,
    dsh_prelude::serde::Deserialize,
    dsh_prelude::serde::Serialize,
)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SessionOrderBy {
    Manual,
    #[default]
    Updated,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupNode {
    pub key: String,
    pub workspace_id: Option<WorkspaceId>,
    pub cwd: Option<String>,
    /// Milliseconds since the Unix epoch when parsing succeeds.
    pub created_at: Option<i64>,
    pub label: String,
    pub session_count: usize,
    pub expanded: bool,
    pub contains_current: bool,
    pub sessions: Vec<SessionNode>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResultNode {
    pub id: SessionId,
    pub title: String,
    pub workspace: String,
    pub pending_interaction: Option<SessionPendingInteractionStatus>,
    pub running: bool,
    pub running_subagent_count: usize,
    pub completed: bool,
    pub failed: bool,
    pub archived: bool,
    pub snippet: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResultSet {
    pub items: Vec<SearchResultNode>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeView {
    pub expanded_groups: Vec<String>,
    pub ungrouped_order: Option<Vec<String>>,
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    Hash,
    dsh_prelude::serde::Deserialize,
    dsh_prelude::serde::Serialize,
)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ArchivedFilter {
    #[default]
    Default,
    Show,
    Only,
}

#[derive(Clone, Debug, Default)]
pub struct SessionRowState {
    pub pinned_session_ids: Vec<SessionId>,
    pub archived_session_ids: Vec<SessionId>,
    pub archived_filter: ArchivedFilter,
}

fn parse_created_at(value: &str) -> Option<i64> {
    // The controller emits ISO-8601. chrono is a shared migration dependency and
    // accepts the same timestamp forms relevant to this data path.
    dsh_prelude::chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

pub fn workspace_label(cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return String::new();
    };
    let trimmed = cwd.trim_end_matches(['/', '\\']);
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    if base.is_empty() {
        cwd.to_owned()
    } else {
        base.to_owned()
    }
}

pub fn order_by_recency(
    session_ids: &[SessionId],
    summaries: &HashMap<SessionId, SessionSummary>,
) -> Vec<SessionId> {
    let mut rows: Vec<_> = session_ids
        .iter()
        .filter_map(|id| {
            summaries
                .get(id)
                .map(|summary| (id.clone(), summary.updated_at))
        })
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.into_iter().map(|(id, _)| id).collect()
}

pub fn reconcile_manual_order(
    member_ids: &[SessionId],
    saved_order: Option<&[String]>,
    summaries: &HashMap<SessionId, SessionSummary>,
    row_state: Option<&SessionRowState>,
) -> Vec<SessionId> {
    let members: HashMap<&str, &SessionId> =
        member_ids.iter().map(|id| (id.as_str(), id)).collect();
    let mut included = HashSet::new();
    let mut ordered = Vec::new();
    for key in saved_order.unwrap_or(&[]) {
        let Some(id) = members.get(key.as_str()) else {
            continue;
        };
        if included.insert(key.as_str()) {
            ordered.push((*id).clone());
        }
    }
    let archived: HashSet<&str> = row_state.map_or_else(HashSet::new, |state| {
        state
            .archived_session_ids
            .iter()
            .map(String::as_str)
            .collect()
    });
    let mut pins = Vec::new();
    if let Some(state) = row_state {
        for session_id in &state.pinned_session_ids {
            let Some(id) = members.get(session_id.as_str()) else {
                continue;
            };
            if included.contains(id.as_str())
                || archived.contains(id.as_str())
                || !summaries.contains_key(*id)
            {
                continue;
            }
            included.insert(id.as_str());
            pins.push((*id).clone());
        }
    }
    let remaining: Vec<SessionId> = members
        .values()
        .filter(|id| !included.contains(id.as_str()))
        .map(|id| (*id).clone())
        .collect();
    let mut ordinary = Vec::new();
    let mut archives = Vec::new();
    for id in order_by_recency(&remaining, summaries) {
        if archived.contains(id.as_str()) {
            archives.push(id);
        } else {
            ordinary.push(id);
        }
    }
    pins.extend(ordered);
    pins.extend(ordinary);
    pins.extend(archives);
    pins
}

pub fn pin_current_blank(order: &[SessionId], current_blank: Option<&SessionId>) -> Vec<SessionId> {
    let Some(current) = current_blank else {
        return order.to_vec();
    };
    let mut out = vec![current.clone()];
    out.extend(order.iter().filter(|id| *id != current).cloned());
    out
}

fn session_visible(
    session: &SessionSummary,
    current: Option<&SessionId>,
    archived: &HashSet<&str>,
    filter: ArchivedFilter,
) -> bool {
    if session.origin.as_deref() == Some("subagent") {
        return false;
    }
    if session.blank && Some(&session.id) != current {
        return false;
    }
    let is_archived = archived.contains(session.id.as_str());
    match filter {
        ArchivedFilter::Default => !is_archived,
        ArchivedFilter::Show => true,
        ArchivedFilter::Only => is_archived,
    }
}

fn section_members(
    members: &[SessionSummary],
    pinned: &HashSet<&str>,
    archived: &HashSet<&str>,
) -> Vec<SessionSummary> {
    let mut placeholders = Vec::new();
    let mut leading = Vec::new();
    let mut rest = Vec::new();
    for member in members {
        if member.blank {
            placeholders.push(member.clone());
        } else if !archived.contains(member.id.as_str()) && pinned.contains(member.id.as_str()) {
            leading.push(member.clone());
        } else {
            rest.push(member.clone());
        }
    }
    placeholders.extend(leading);
    placeholders.extend(rest);
    placeholders
}

fn session_title(session: &SessionSummary) -> String {
    if session.blank {
        String::new()
    } else {
        session.title.as_deref().unwrap_or("").trim().to_owned()
    }
}

fn archived_set(ids: &[SessionId]) -> HashSet<&str> {
    ids.iter().map(String::as_str).collect()
}

fn ordered_ungrouped(
    members: &[SessionSummary],
    stored: Option<&[String]>,
    summaries: &HashMap<SessionId, SessionSummary>,
) -> Vec<SessionSummary> {
    let by_id: HashMap<&str, &SessionSummary> =
        members.iter().map(|s| (s.id.as_str(), s)).collect();
    let ids: Vec<SessionId> = members.iter().map(|s| s.id.clone()).collect();
    let ordered = match stored {
        None => order_by_recency(&ids, summaries),
        Some(stored) => reconcile_manual_order(&ids, Some(stored), summaries, None),
    };
    ordered
        .into_iter()
        .filter_map(|id| by_id.get(id.as_str()).map(|s| (*s).clone()))
        .collect()
}

#[derive(Clone, Debug)]
struct Group {
    key: String,
    workspace_id: Option<WorkspaceId>,
    cwd: Option<String>,
    created_at: Option<i64>,
    label: String,
    sessions: Vec<SessionSummary>,
}

fn group_by_workspace(
    list: &SessionListState,
    workspaces: &[WorkspaceView],
    archived: &HashSet<&str>,
    filter: ArchivedFilter,
    ungrouped_order: Option<&[String]>,
) -> Vec<Group> {
    let current = list.main_session_id();
    let mut groups = Vec::new();
    let mut accounted = HashSet::new();
    for workspace in workspaces {
        let mut members = Vec::new();
        for id in &workspace.session_ids {
            let Some(summary) = list.by_id.get(id) else {
                continue;
            };
            accounted.insert(id.as_str());
            if !session_visible(summary, current, archived, filter) {
                continue;
            }
            members.push(summary.clone());
        }
        if filter == ArchivedFilter::Only && members.is_empty() {
            continue;
        }
        groups.push(Group {
            key: workspace.workspace_id.clone(),
            workspace_id: Some(workspace.workspace_id.clone()),
            cwd: Some(workspace.path.clone()),
            created_at: parse_created_at(&workspace.created_at),
            label: workspace.title.clone(),
            sessions: members,
        });
    }
    let mut stray: Vec<_> = list
        .ids
        .iter()
        .filter_map(|id| list.by_id.get(id))
        .filter(|summary| {
            !accounted.contains(summary.id.as_str())
                && session_visible(summary, current, archived, filter)
        })
        .cloned()
        .collect();
    if !stray.is_empty() {
        stray = ordered_ungrouped(&stray, ungrouped_order, &list.by_id);
        groups.push(Group {
            key: UNGROUPED_KEY.into(),
            workspace_id: None,
            cwd: None,
            created_at: None,
            label: String::new(),
            sessions: stray,
        });
    }
    groups
}

fn running_child_count(
    list: &SessionListState,
    parent_id: &str,
    statuses: &SessionStatuses,
) -> usize {
    list.projections_by_session
        .get(parent_id)
        .map_or(0, |projection| {
            projection
                .values
                .subagent_catalog
                .iter()
                .filter(|child| {
                    statuses
                        .get(&child.id)
                        .map(|s| s.running)
                        .unwrap_or_else(|| list.by_id.get(&child.id).is_some_and(|s| s.running))
                })
                .count()
        })
}

/// Projected `workingDirectory`, then the summary projection, then the
/// list-row checkout — the same fallback chain as `selectSessionDirectory`.
fn select_session_directory<'a>(
    list: &'a SessionListState,
    session: &'a SessionSummary,
) -> Option<&'a str> {
    list.projections_by_session
        .get(&session.id)
        .and_then(|projection| projection.values.working_directory.as_deref())
        .or(session.projection_values.working_directory.as_deref())
        .or(session.cwd.as_deref())
}

fn session_node(
    session: &SessionSummary,
    list: &SessionListState,
    statuses: &SessionStatuses,
    pinned: &HashSet<&str>,
    archived: &HashSet<&str>,
) -> SessionNode {
    let status = statuses.get(&session.id);
    let root = select_session_directory(list, session);
    SessionNode {
        id: session.id.clone(),
        title: session_title(session),
        blank: session.blank,
        pending_interaction: status.and_then(|s| s.pending_interaction),
        running: status.map_or(session.running, |s| s.running),
        running_subagent_count: running_child_count(list, &session.id, statuses),
        completed: status.is_some_and(|s| s.completion_unread),
        failed: status.is_some_and(|s| s.completion_failed),
        pinned: !archived.contains(session.id.as_str()) && pinned.contains(session.id.as_str()),
        archived: archived.contains(session.id.as_str()),
        updated_at: session.updated_at,
        cwd: root.filter(|cwd| !cwd.is_empty()).map(str::to_owned),
    }
}

pub fn derive_groups(
    list: &SessionListState,
    workspaces: &[WorkspaceView],
    row_state: &SessionRowState,
    statuses: &SessionStatuses,
    view: &TreeView,
) -> Vec<GroupNode> {
    let archived = archived_set(&row_state.archived_session_ids);
    let pinned = archived_set(&row_state.pinned_session_ids);
    let expanded: HashSet<&str> = view.expanded_groups.iter().map(String::as_str).collect();
    let current = list.main_session_id();
    let current_group = current.map(|id| owning_group_key(workspaces, id));
    group_by_workspace(
        list,
        workspaces,
        &archived,
        row_state.archived_filter,
        view.ungrouped_order.as_deref(),
    )
    .into_iter()
    .map(|group| {
        let is_expanded = expanded.contains(group.key.as_str());
        let sessions = if is_expanded {
            section_members(&group.sessions, &pinned, &archived)
                .iter()
                .map(|session| session_node(session, list, statuses, &pinned, &archived))
                .collect()
        } else {
            Vec::new()
        };
        GroupNode {
            session_count: group.sessions.len(),
            contains_current: Some(&group.key) == current_group.as_ref(),
            key: group.key,
            workspace_id: group.workspace_id,
            cwd: group.cwd,
            created_at: group.created_at,
            label: group.label,
            expanded: is_expanded,
            sessions,
        }
    })
    .collect()
}

pub fn session_member_ids(list: &SessionListState) -> Vec<SessionId> {
    visible_session_ids(list, &[], ArchivedFilter::Show)
}

pub fn visible_session_ids(
    list: &SessionListState,
    archived_session_ids: &[SessionId],
    filter: ArchivedFilter,
) -> Vec<SessionId> {
    let archived = archived_set(archived_session_ids);
    let current = list.main_session_id();
    list.ids
        .iter()
        .filter(|id| {
            list.by_id
                .get(*id)
                .is_some_and(|summary| session_visible(summary, current, &archived, filter))
        })
        .cloned()
        .collect()
}

pub fn derive_flat(
    list: &SessionListState,
    session_ids: &[SessionId],
    row_state: &SessionRowState,
    statuses: &SessionStatuses,
) -> Vec<SessionNode> {
    let archived = archived_set(&row_state.archived_session_ids);
    let pinned = archived_set(&row_state.pinned_session_ids);
    let current = list.main_session_id();
    let members: Vec<_> = session_ids
        .iter()
        .filter_map(|id| list.by_id.get(id))
        .filter(|session| session_visible(session, current, &archived, row_state.archived_filter))
        .cloned()
        .collect();
    section_members(&members, &pinned, &archived)
        .iter()
        .map(|session| session_node(session, list, statuses, &pinned, &archived))
        .collect()
}

fn workspace_labels<'a>(
    workspaces: &'a [WorkspaceView],
) -> impl Fn(&SessionSummary) -> String + 'a {
    let mut by_session: HashMap<&str, &str> = HashMap::new();
    for workspace in workspaces {
        for session_id in &workspace.session_ids {
            by_session.entry(session_id).or_insert(&workspace.title);
        }
    }
    move |summary| {
        by_session.get(summary.id.as_str()).map_or_else(
            || workspace_label(summary.cwd.as_deref()),
            |s| (*s).to_owned(),
        )
    }
}

pub fn session_search_index(
    list: &SessionListState,
    workspaces: &[WorkspaceView],
    archived_session_ids: &[SessionId],
    filter: ArchivedFilter,
) -> TextSearchIndex<SessionSummary> {
    session_search_index_with_previous(list, workspaces, archived_session_ids, filter, None)
}

/// Build or update the reusable search index. Rebuilding and updating are
/// behaviorally identical; the previous index is an incremental-preparation
/// ownership hook just as in the TypeScript `TextSearchIndex`.
pub fn session_search_index_with_previous(
    list: &SessionListState,
    workspaces: &[WorkspaceView],
    archived_session_ids: &[SessionId],
    filter: ArchivedFilter,
    previous: Option<&TextSearchIndex<SessionSummary>>,
) -> TextSearchIndex<SessionSummary> {
    let archived = archived_set(archived_session_ids);
    let current = list.main_session_id();
    let label_of = workspace_labels(workspaces);
    let visible: Vec<_> = list
        .ids
        .iter()
        .filter_map(|id| list.by_id.get(id))
        .filter(|summary| !summary.blank && session_visible(summary, current, &archived, filter))
        .cloned()
        .collect();
    let ordered = order_by_recency(
        &visible.iter().map(|s| s.id.clone()).collect::<Vec<_>>(),
        &list.by_id,
    )
    .into_iter()
    .filter_map(|id| list.by_id.get(&id).cloned())
    .collect::<Vec<_>>();
    let keys = move |summary: &SessionSummary| SearchKeys {
        fuzzy: vec![session_title(summary), label_of(summary)],
        substring: vec![summary.id.clone()],
    };
    match previous {
        Some(previous) => previous.update(ordered, keys),
        None => TextSearchIndex::new(ordered, keys),
    }
}

pub fn derive_search_results(
    list: &SessionListState,
    workspaces: &[WorkspaceView],
    query: &str,
    archived_session_ids: &[SessionId],
    filter: ArchivedFilter,
    statuses: &SessionStatuses,
    content: &ContentSearchPage,
    limit: usize,
    index: &TextSearchIndex<SessionSummary>,
) -> SearchResultSet {
    if query.trim().is_empty() {
        return SearchResultSet::default();
    }
    let archived = archived_set(archived_session_ids);
    let pinned = HashSet::new();
    let current = list.main_session_id();
    let label_of = workspace_labels(workspaces);
    let mut content_by_session = HashMap::new();
    for item in &content.items {
        content_by_session
            .entry(item.session_id.clone())
            .or_insert(item);
    }
    let mut ordered = Vec::new();
    let mut included = HashSet::new();
    for summary in index.search(query) {
        if included.insert(summary.id.clone()) {
            ordered.push(summary);
        }
    }
    for item in &content.items {
        if let Some(summary) = list.by_id.get(&item.session_id) {
            if !summary.blank
                && session_visible(summary, current, &archived, filter)
                && included.insert(summary.id.clone())
            {
                ordered.push(summary.clone());
            }
        }
    }
    let has_more = content.has_more || ordered.len() > limit;
    let items = ordered
        .into_iter()
        .take(limit)
        .map(|summary| {
            let node = session_node(&summary, list, statuses, &pinned, &archived);
            SearchResultNode {
                id: summary.id.clone(),
                title: session_title(&summary),
                workspace: label_of(&summary),
                pending_interaction: node.pending_interaction,
                running: node.running,
                running_subagent_count: node.running_subagent_count,
                completed: node.completed,
                failed: node.failed,
                archived: node.archived,
                snippet: content_by_session
                    .get(&summary.id)
                    .map(|item| item.snippet.clone()),
            }
        })
        .collect();
    SearchResultSet { items, has_more }
}

fn folder_path(path: &str) -> String {
    let windows = (path.len() >= 3
        && path.as_bytes()[1] == b':'
        && matches!(path.as_bytes()[2], b'/' | b'\\')
        && path.as_bytes()[0].is_ascii_alphabetic())
        || path.starts_with("\\\\");
    let normalized = if windows {
        path.replace('\\', "/")
    } else {
        path.to_owned()
    };
    normalized.trim_end_matches('/').to_owned()
}

pub fn owning_parent_folder(path: &str, parents: &[String]) -> Option<String> {
    let child = folder_path(path);
    let mut owner = None;
    let mut length = -1isize;
    for parent in parents {
        let root = folder_path(parent);
        if root.len() as isize > length && child != root && child.starts_with(&(root.clone() + "/"))
        {
            owner = Some(parent.clone());
            length = root.len() as isize;
        }
    }
    owner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u165a::model::{
        SessionProjectionSnapshot, SessionProjectionValues, SubagentCatalogEntry,
    };

    fn summary(id: &str, updated: u64) -> SessionSummary {
        SessionSummary {
            id: id.into(),
            title: Some(format!("Title {id}")),
            updated_at: updated,
            ..Default::default()
        }
    }

    #[test]
    fn manual_order_reconciles_pins_membership_and_archives() {
        let members = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        let summaries: HashMap<_, _> = [
            ("a", summary("a", 1)),
            ("b", summary("b", 4)),
            ("c", summary("c", 3)),
            ("d", summary("d", 2)),
        ]
        .into_iter()
        .map(|(id, s)| (id.to_string(), s))
        .collect();
        let row = SessionRowState {
            pinned_session_ids: vec!["d".into()],
            archived_session_ids: vec!["c".into()],
            ..Default::default()
        };
        assert_eq!(
            reconcile_manual_order(
                &members,
                Some(&["x".into(), "a".into()]),
                &summaries,
                Some(&row)
            ),
            vec!["d", "a", "b", "c"]
        );
    }

    #[test]
    fn grouped_tree_hides_noncurrent_blanks_and_subagents() {
        let mut list = SessionListState::default();
        for id in ["main", "blank", "child", "old"] {
            let mut s = summary(id, 1);
            s.blank = id == "blank";
            s.origin = (id == "child").then(|| "subagent".into());
            if id == "main" {
                s.retained_by.insert("mainView".into(), 1);
            }
            list.ids.push(id.into());
            list.by_id.insert(id.into(), s);
        }
        list.projections_by_session.insert(
            "main".into(),
            SessionProjectionSnapshot {
                values: SessionProjectionValues {
                    working_directory: None,
                    subagent_catalog: vec![SubagentCatalogEntry { id: "child".into() }],
                },
            },
        );
        let workspace = WorkspaceView {
            workspace_id: "w".into(),
            path: "/repo".into(),
            title: "repo".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            session_ids: list.ids.clone(),
        };
        let groups = derive_groups(
            &list,
            &[workspace],
            &SessionRowState::default(),
            &SessionStatuses::new(),
            &TreeView {
                expanded_groups: vec!["w".into()],
                ..Default::default()
            },
        );
        let ids: Vec<_> = groups[0].sessions.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["main", "old"]);
        assert!(groups[0].contains_current);
    }

    #[test]
    fn owning_parent_uses_nearest_platform_aware_prefix() {
        let parents = vec!["/a".into(), "/a/b".into(), "/x".into()];
        assert_eq!(
            owning_parent_folder("/a/b/c", &parents).as_deref(),
            Some("/a/b")
        );
        assert_eq!(
            owning_parent_folder(r"C:\a\b", &["C:\\a".into()]).as_deref(),
            Some("C:\\a")
        );
    }
}
