//! Flatten host Session summaries into lineage-indented display rows.
//!
//! Input order is authoritative; lineage only makes each subagent child adjacent
//! to its parent. Orphaned lineage degrades to root level, and cycles fail soft
//! without dropping an entry.

use crate::units::u003::wire::{
    SessionFormatStatus, SessionId, SessionOrigin, SessionProjectionValues,
};
use std::collections::{HashMap, HashSet};

/// Host list summary enriched with the latest Session Controller title projection.
#[derive(Clone, Debug, PartialEq)]
pub struct TitledSessionSummary {
    pub agent_available: bool,
    pub format_status: Option<SessionFormatStatus>,
    pub session_id: SessionId,
    pub updated_at: i64,
    pub running: bool,
    pub blank: bool,
    pub parent_session_id: Option<SessionId>,
    pub origin: Option<SessionOrigin>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    /// The row's summary projection values, never the full projection set.
    pub projection_values: Option<SessionProjectionValues>,
}

impl TitledSessionSummary {
    /// Construct a row with only the required Host fields; optional metadata is absent.
    pub fn required(session_id: SessionId, updated_at: i64, running: bool, blank: bool) -> Self {
        Self {
            agent_available: false,
            format_status: None,
            session_id,
            updated_at,
            running,
            blank,
            parent_session_id: None,
            origin: None,
            cwd: None,
            title: None,
            projection_values: None,
        }
    }
}

/// One flattened session-list row with lineage depth.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionListEntry {
    pub session_id: SessionId,
    pub title: Option<String>,
    pub updated_at: i64,
    pub running: bool,
    pub blank: bool,
    pub parent_session_id: Option<SessionId>,
    pub origin: Option<SessionOrigin>,
    pub format_status: Option<SessionFormatStatus>,
    pub cwd: Option<String>,
    /// The row's summary projection values, never the full projection set.
    pub projection_values: Option<SessionProjectionValues>,
    /// Lineage indent depth: root = 0; UI multiplies by its indent width.
    pub depth: usize,
}

fn entry_for(summary: &TitledSessionSummary, depth: usize) -> SessionListEntry {
    SessionListEntry {
        session_id: summary.session_id.clone(),
        title: summary.title.clone(),
        updated_at: summary.updated_at,
        running: summary.running,
        blank: summary.blank,
        parent_session_id: summary.parent_session_id.clone(),
        origin: summary.origin,
        format_status: summary.format_status,
        cwd: summary.cwd.clone(),
        projection_values: summary.projection_values.clone(),
        depth,
    }
}

/// Summaries -> flat list with lineage indentation. Root and sibling order
/// follows the established input order; this projection never re-sorts a
/// hydrated list from mutable timestamps.
pub fn flatten_lineage(summaries: &[TitledSessionSummary]) -> Vec<SessionListEntry> {
    let by_id: HashMap<SessionId, usize> = summaries
        .iter()
        .enumerate()
        .map(|(index, summary)| (summary.session_id.clone(), index))
        .collect();

    let mut children: HashMap<SessionId, Vec<usize>> = HashMap::new();
    let mut roots = Vec::new();
    for (index, summary) in summaries.iter().enumerate() {
        if summary.origin == Some(SessionOrigin::Subagent)
            && summary
                .parent_session_id
                .as_ref()
                .is_some_and(|parent| by_id.contains_key(parent))
        {
            children
                .entry(summary.parent_session_id.clone().expect("checked above"))
                .or_default()
                .push(index);
        } else {
            // Root, ordinary historical fork, or an orphan whose parent is absent.
            roots.push(index);
        }
    }

    fn walk(
        index: usize,
        depth: usize,
        summaries: &[TitledSessionSummary],
        children: &HashMap<SessionId, Vec<usize>>,
        visited: &mut HashSet<SessionId>,
        out: &mut Vec<SessionListEntry>,
    ) {
        let summary = &summaries[index];
        if !visited.insert(summary.session_id.clone()) {
            eprintln!(
                "[session-controller] lineage cycle at {}; emitting as root",
                summary.session_id
            );
            return;
        }
        out.push(entry_for(summary, depth));
        if let Some(kids) = children.get(&summary.session_id) {
            for child in kids {
                walk(*child, depth + 1, summaries, children, visited, out);
            }
        }
    }

    let mut out = Vec::new();
    let mut visited = HashSet::new();
    for root in roots {
        walk(root, 0, summaries, &children, &mut visited, &mut out);
    }
    // Cycle members unreachable from any root: emit as roots so no entry is lost.
    for index in 0..summaries.len() {
        if !visited.contains(&summaries[index].session_id) {
            walk(index, 0, summaries, &children, &mut visited, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{TitledSessionSummary, flatten_lineage};
    use crate::units::u003::wire::{SessionId, SessionOrigin};

    #[test]
    fn keeps_input_order_and_nests_direct_subagent_children() {
        let mut parent = TitledSessionSummary::required(SessionId::from("parent"), 1, false, false);
        parent.title = Some("Parent".into());
        let mut child = TitledSessionSummary::required(SessionId::from("child"), 3, true, false);
        child.origin = Some(SessionOrigin::Subagent);
        child.parent_session_id = Some(SessionId::from("parent"));
        let sibling = TitledSessionSummary::required(SessionId::from("sibling"), 2, false, false);
        let rows = flatten_lineage(&[parent, sibling, child]);
        assert_eq!(
            rows.iter()
                .map(|row| (row.session_id.as_str(), row.depth))
                .collect::<Vec<_>>(),
            vec![("parent", 0), ("child", 1), ("sibling", 0)]
        );
    }

    #[test]
    fn orphan_subagent_degrades_to_root() {
        let mut child = TitledSessionSummary::required(SessionId::from("child"), 3, true, false);
        child.origin = Some(SessionOrigin::Subagent);
        child.parent_session_id = Some(SessionId::from("missing"));
        let rows = flatten_lineage(&[child]);
        assert_eq!(rows[0].depth, 0);
    }
}
