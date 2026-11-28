//! Drag-and-drop reordering logic, ported from `rows/WorkspaceBrowser.tsx`.
//!
//! Session drags never leave their browser-local account, and pinned rows
//! reorder only within their leading pinned block. Workspace drags reorder
//! siblings under one parent. The functions here are the pure decisions; the
//! view owns pointer capture and marker rendering.

use crate::units::u163a::model::{SessionId, WorkspaceId};
use crate::units::u163a::tree::{SessionNode, pin_current_blank};

/// Which half of the row under the pointer receives the insertion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DropHalf {
    Before,
    After,
}

/// In-flight root-row drag: source identity plus the current insert marker.
#[derive(Clone, Debug, PartialEq)]
pub struct DragState {
    /// Workspace id, or `UNGROUPED_KEY` for the browser-local loose-session account.
    pub account_key: String,
    pub session_id: SessionId,
    /// Source row was pinned at drag start; drop targets share the pinned block.
    pub pinned: bool,
    /// Row the marker sits on and which half (insert above/below it).
    pub over: Option<DragOver>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DragOver {
    pub id: SessionId,
    pub half: DropHalf,
}

/// In-flight Workspace-row drag: source identity plus the current marker.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceDragState {
    pub workspace_id: WorkspaceId,
    pub over: Option<WorkspaceDragOver>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceDragOver {
    pub id: WorkspaceId,
    pub half: DropHalf,
}

/// The blank row is always the insertion floor of its account: dropping onto
/// it normalizes to "after" so no row can land before it.
pub fn normalize_half(blank: bool, half: DropHalf) -> DropHalf {
    if blank { DropHalf::After } else { half }
}

/// Apply a visible drop to the complete account without removing hidden
/// members. Returns `None` when the drop is a no-op or invalid.
pub fn session_drag_order(
    order: &[SessionId],
    rows: &[SessionNode],
    drag: &DragState,
    over: &DragOver,
) -> Option<Vec<SessionId>> {
    let source = rows.iter().find(|row| row.id == drag.session_id);
    let target = rows.iter().find(|row| row.id == over.id);
    let (Some(source), Some(target)) = (source, target) else {
        return None;
    };
    if source.blank
        || source.pinned != drag.pinned
        || target.pinned != drag.pinned
        || source.id == target.id
        || !order.contains(&source.id)
    {
        return None;
    }
    let section: Vec<&SessionNode> = rows
        .iter()
        .filter(|row| row.pinned == drag.pinned)
        .collect();
    let source_index = section.iter().position(|row| row.id == source.id)?;
    let without_source: Vec<&SessionNode> = section
        .iter()
        .copied()
        .filter(|row| row.id != source.id)
        .collect();
    let Some(target_in_section) = without_source.iter().position(|row| row.id == target.id) else {
        return None;
    };
    let insert_at = target_in_section + usize::from(over.half == DropHalf::After);
    if insert_at == source_index {
        return None;
    }
    let mut next: Vec<SessionId> = order
        .iter()
        .filter(|id| **id != source.id)
        .cloned()
        .collect();
    let target_index = next.iter().position(|id| *id == target.id)?;
    next.insert(
        target_index + usize::from(over.half == DropHalf::After),
        source.id.clone(),
    );
    let blank_id = rows.iter().find(|row| row.blank).map(|row| row.id.clone());
    Some(pin_current_blank(&next, blank_id.as_ref()))
}

/// Resolve an insertion side across the Workspace header, descendants, and
/// Sessions from the pointer's client-Y within the row's bounding rect.
pub fn workspace_group_half(client_y: f64, rect_top: f64, rect_height: f64) -> DropHalf {
    if client_y < rect_top + rect_height / 2.0 {
        DropHalf::Before
    } else {
        DropHalf::After
    }
}

/// The resolution of a Workspace drop, expressed against the sibling list of
/// the source's parent in display order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceDropResolution {
    /// The drop changes nothing: same position, invalid target, or self-drop.
    NoOp,
    /// Insert the dragged workspace before `anchor`; `None` appends after the
    /// last sibling.
    InsertBefore { anchor: Option<WorkspaceId> },
}

/// Pure decision inside `commitWorkspaceDrag`: given the sibling workspaces in
/// display order, where does the dragged workspace land?
pub fn resolve_workspace_drop(
    siblings: &[WorkspaceId],
    drag: &WorkspaceDragState,
    over: &WorkspaceDragOver,
) -> WorkspaceDropResolution {
    let Some(row_index) = siblings.iter().position(|id| *id == over.id) else {
        return WorkspaceDropResolution::NoOp;
    };
    let anchor = match over.half {
        DropHalf::Before => Some(over.id.clone()),
        DropHalf::After => siblings.get(row_index + 1).cloned(),
    };
    if anchor.as_ref() == Some(&drag.workspace_id) {
        return WorkspaceDropResolution::NoOp;
    }
    let source_index = siblings.iter().position(|id| *id == drag.workspace_id);
    let anchor_index = anchor
        .as_ref()
        .and_then(|anchor| siblings.iter().position(|id| id == anchor))
        .unwrap_or(siblings.len());
    if let Some(source_index) = source_index {
        if anchor_index == source_index || anchor_index == source_index + 1 {
            return WorkspaceDropResolution::NoOp;
        }
    }
    WorkspaceDropResolution::InsertBefore { anchor }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, pinned: bool, blank: bool) -> SessionNode {
        SessionNode {
            id: id.to_owned(),
            pinned,
            blank,
            ..SessionNode::default()
        }
    }

    fn drag(session: &str, pinned: bool) -> DragState {
        DragState {
            account_key: "w".into(),
            session_id: session.into(),
            pinned,
            over: None,
        }
    }

    fn over(id: &str, half: DropHalf) -> DragOver {
        DragOver {
            id: id.into(),
            half,
        }
    }

    #[test]
    fn reorder_within_section() {
        let rows = vec![
            node("a", false, false),
            node("b", false, false),
            node("c", false, false),
        ];
        let order: Vec<SessionId> = rows.iter().map(|n| n.id.clone()).collect();
        let next = session_drag_order(
            &order,
            &rows,
            &drag("a", false),
            &over("c", DropHalf::After),
        )
        .expect("valid drop");
        assert_eq!(next, vec!["b", "c", "a"]);
    }

    #[test]
    fn dropping_before_itself_is_noop() {
        let rows = vec![node("a", false, false), node("b", false, false)];
        let order: Vec<SessionId> = rows.iter().map(|n| n.id.clone()).collect();
        // Moving "a" before "b" keeps the visible order: insert_at == source_index.
        assert!(
            session_drag_order(
                &order,
                &rows,
                &drag("a", false),
                &over("b", DropHalf::Before)
            )
            .is_none()
        );
    }

    #[test]
    fn pinned_rows_stay_in_pinned_block() {
        let rows = vec![
            node("p", true, false),
            node("a", false, false),
            node("b", false, false),
        ];
        let order: Vec<SessionId> = rows.iter().map(|n| n.id.clone()).collect();
        // Dragging pinned "p" onto unpinned target is rejected.
        assert!(
            session_drag_order(&order, &rows, &drag("p", true), &over("b", DropHalf::After))
                .is_none()
        );
    }

    #[test]
    fn blank_source_is_rejected() {
        let rows = vec![node("blank", false, true), node("a", false, false)];
        let order: Vec<SessionId> = rows.iter().map(|n| n.id.clone()).collect();
        assert!(
            session_drag_order(
                &order,
                &rows,
                &drag("blank", false),
                &over("a", DropHalf::After)
            )
            .is_none()
        );
    }

    #[test]
    fn drop_keeps_hidden_members_and_pins_blank_first() {
        // "hidden" is a member of the account but not rendered; it must survive.
        let rows = vec![
            node("blank", false, true),
            node("a", false, false),
            node("b", false, false),
        ];
        let order = vec![
            "blank".to_owned(),
            "a".to_owned(),
            "hidden".to_owned(),
            "b".to_owned(),
        ];
        let next = session_drag_order(
            &order,
            &rows,
            &drag("b", false),
            &over("a", DropHalf::Before),
        )
        .expect("valid drop");
        assert_eq!(next, vec!["blank", "b", "a", "hidden"]);
    }

    #[test]
    fn pin_current_blank_reorders_after_insert() {
        // Even if the blank id is not first in the account order after the
        // splice, the result pins it first.
        let rows = vec![
            node("blank", false, true),
            node("a", false, false),
            node("b", false, false),
        ];
        let order = vec!["a".to_owned(), "blank".to_owned(), "b".to_owned()];
        let next = session_drag_order(
            &order,
            &rows,
            &drag("b", false),
            &over("a", DropHalf::Before),
        )
        .expect("valid drop");
        assert_eq!(next[0], "blank");
    }

    #[test]
    fn half_resolution() {
        assert_eq!(workspace_group_half(5.0, 0.0, 20.0), DropHalf::Before);
        assert_eq!(workspace_group_half(15.0, 0.0, 20.0), DropHalf::After);
        assert_eq!(workspace_group_half(10.0, 0.0, 20.0), DropHalf::After);
    }

    #[test]
    fn normalize_half_forces_after_on_blank() {
        assert_eq!(normalize_half(true, DropHalf::Before), DropHalf::After);
        assert_eq!(normalize_half(false, DropHalf::Before), DropHalf::Before);
    }

    fn wid(name: &str) -> WorkspaceId {
        name.to_owned()
    }

    #[test]
    fn workspace_drop_insert_before() {
        let siblings = vec![wid("a"), wid("b"), wid("c")];
        let drag = WorkspaceDragState {
            workspace_id: wid("c"),
            over: None,
        };
        let resolution = resolve_workspace_drop(
            &siblings,
            &drag,
            &WorkspaceDragOver {
                id: wid("a"),
                half: DropHalf::Before,
            },
        );
        assert_eq!(
            resolution,
            WorkspaceDropResolution::InsertBefore {
                anchor: Some(wid("a"))
            }
        );
    }

    #[test]
    fn workspace_drop_after_last_appends() {
        let siblings = vec![wid("a"), wid("b"), wid("c")];
        let drag = WorkspaceDragState {
            workspace_id: wid("a"),
            over: None,
        };
        let resolution = resolve_workspace_drop(
            &siblings,
            &drag,
            &WorkspaceDragOver {
                id: wid("c"),
                half: DropHalf::After,
            },
        );
        assert_eq!(
            resolution,
            WorkspaceDropResolution::InsertBefore { anchor: None }
        );
    }

    #[test]
    fn workspace_drop_adjacent_is_noop() {
        let siblings = vec![wid("a"), wid("b"), wid("c")];
        let drag = WorkspaceDragState {
            workspace_id: wid("a"),
            over: None,
        };
        // Dropping "a" after "b" genuinely moves it past "b" (before "c").
        let resolution = resolve_workspace_drop(
            &siblings,
            &drag,
            &WorkspaceDragOver {
                id: wid("b"),
                half: DropHalf::After,
            },
        );
        assert_eq!(
            resolution,
            WorkspaceDropResolution::InsertBefore {
                anchor: Some(wid("c"))
            }
        );
        // Dropping "a" after itself reinserts at its own index + 1: no-op.
        let resolution = resolve_workspace_drop(
            &siblings,
            &drag,
            &WorkspaceDragOver {
                id: wid("a"),
                half: DropHalf::After,
            },
        );
        assert_eq!(resolution, WorkspaceDropResolution::NoOp);
        // Dropping "a" before "b" is its current position.
        let resolution = resolve_workspace_drop(
            &siblings,
            &drag,
            &WorkspaceDragOver {
                id: wid("b"),
                half: DropHalf::Before,
            },
        );
        assert_eq!(resolution, WorkspaceDropResolution::NoOp);
    }

    #[test]
    fn workspace_drop_self_anchor_is_noop() {
        let siblings = vec![wid("a"), wid("b")];
        let drag = WorkspaceDragState {
            workspace_id: wid("a"),
            over: None,
        };
        let resolution = resolve_workspace_drop(
            &siblings,
            &drag,
            &WorkspaceDragOver {
                id: wid("a"),
                half: DropHalf::Before,
            },
        );
        assert_eq!(resolution, WorkspaceDropResolution::NoOp);
    }
}
