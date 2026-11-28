//! Pure tree helpers over `LayoutState`. Every reader errors on a dangling id
//! (the operation vocabulary is closed, so a miss is a caller defect), and
//! every writer returns a new state that keeps untouched nodes at their old
//! identity.

use indexmap::IndexMap;

use crate::units::u128b::types::{
    FloatRect, LayoutNode, LayoutState, NodeId, NodeMap, PaneId, PaneNode, SplitNode, TabId,
    TabMap, TabRecord,
};

/// The error type every reader and writer in this kit fails with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutError(pub String);

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LayoutError {}

/// Fail with a `layout:`-prefixed message, matching the TypeScript throws.
macro_rules! layout_err {
    ($($arg:tt)*) => {
        $crate::units::u128c::tree::LayoutError(format!($($arg)*))
    };
}
pub(crate) use layout_err;

/// The result type used across the kit.
pub type LayoutResult<T> = Result<T, LayoutError>;

/// Read any node.
///
/// # Errors
/// When `id` is not in the tree.
pub fn get_node<'a>(state: &'a LayoutState, id: &NodeId) -> LayoutResult<&'a LayoutNode> {
    state
        .nodes
        .get(id)
        .ok_or_else(|| layout_err!("layout: unknown node {id}"))
}

/// Read a pane.
///
/// # Errors
/// When `id` is missing or names a split.
pub fn get_pane<'a>(state: &'a LayoutState, id: &NodeId) -> LayoutResult<&'a PaneNode> {
    match get_node(state, id)? {
        LayoutNode::Pane(pane) => Ok(pane),
        _ => Err(layout_err!("layout: {id} is not a pane")),
    }
}

/// Read a pane by its own id type.
pub fn get_pane_node<'a>(state: &'a LayoutState, id: &PaneId) -> LayoutResult<&'a PaneNode> {
    get_pane(state, &NodeId::Pane(id.clone()))
}

/// Read a split.
///
/// # Errors
/// When `id` is missing or names a pane.
pub fn get_split<'a>(state: &'a LayoutState, id: &NodeId) -> LayoutResult<&'a SplitNode> {
    match get_node(state, id)? {
        LayoutNode::Split(split) => Ok(split),
        _ => Err(layout_err!("layout: {id} is not a split")),
    }
}

/// Read a tab record.
///
/// # Errors
/// When `id` is not open.
pub fn get_tab<'a>(state: &'a LayoutState, id: &TabId) -> LayoutResult<&'a TabRecord> {
    state
        .tabs
        .get(id)
        .ok_or_else(|| layout_err!("layout: unknown tab {id}"))
}

/// A floating pane's rectangle.
///
/// # Errors
/// When `pane` is docked.
pub fn float_rect(pane: &PaneNode) -> LayoutResult<FloatRect> {
    if pane.host != crate::units::u128b::types::PaneHost::Float {
        return Err(layout_err!("layout: {} is not floating", pane.id));
    }
    pane.rect
        .ok_or_else(|| layout_err!("layout: {} is not floating", pane.id))
}

/// A floating pane's position in the z order.
///
/// # Errors
/// When `id` is not listed in `floats`.
pub fn float_index(state: &LayoutState, id: &PaneId) -> LayoutResult<usize> {
    state
        .floats
        .iter()
        .position(|pane| pane == id)
        .ok_or_else(|| layout_err!("layout: floating pane {id} is not in the z order"))
}

/// The one tab a pane holds.
///
/// # Errors
/// When `pane` holds any other number of tabs.
pub fn only_tab_id(pane: &PaneNode) -> LayoutResult<TabId> {
    if pane.tabs.len() != 1 {
        return Err(layout_err!(
            "layout: {} does not hold exactly one tab",
            pane.id
        ));
    }
    Ok(pane.tabs[0].clone())
}

/// The split holding a node, or `None` for the docked root and floating panes.
pub fn find_parent<'a>(state: &'a LayoutState, id: &NodeId) -> Option<&'a SplitNode> {
    for node in state.nodes.values() {
        if let LayoutNode::Split(split) = node {
            if split.children.contains(id) {
                return Some(split);
            }
        }
    }
    None
}

/// The pane holding a tab.
///
/// # Errors
/// When no pane lists it.
pub fn find_tab_pane<'a>(state: &'a LayoutState, tab_id: &TabId) -> LayoutResult<&'a PaneNode> {
    for node in state.nodes.values() {
        if let LayoutNode::Pane(pane) = node {
            if pane.tabs.contains(tab_id) {
                return Ok(pane);
            }
        }
    }
    Err(layout_err!("layout: tab {tab_id} has no pane"))
}

/// Docked pane ids in visual order (depth-first through the split tree);
/// floating panes are absent.
pub fn dock_pane_ids(state: &LayoutState) -> Vec<PaneId> {
    let mut out = Vec::new();
    fn walk(state: &LayoutState, id: &NodeId, out: &mut Vec<PaneId>) {
        if let Some(node) = state.nodes.get(id) {
            match node {
                LayoutNode::Pane(pane) => out.push(pane.id.clone()),
                LayoutNode::Split(split) => {
                    for child in &split.children {
                        walk(state, child, out);
                    }
                }
            }
        }
    }
    walk(state, &state.root_id.clone(), &mut out);
    out
}

/// Scale `sizes` so they sum to 1. Input that already sums to 1 is copied
/// unchanged, so restoring recorded sizes never drifts.
///
/// # Errors
/// When the input cannot be normalized.
pub fn normalize_sizes(sizes: &[f64]) -> LayoutResult<Vec<f64>> {
    let total: f64 = sizes.iter().sum();
    if !(total > 0.0) {
        return Err(layout_err!("layout: sizes must sum above zero"));
    }
    if (total - 1.0).abs() < 1e-12 {
        return Ok(sizes.to_vec());
    }
    Ok(sizes.iter().map(|size| size / total).collect())
}

/// Replace or delete nodes: a `None` update deletes that id; untouched nodes
/// keep their identity and position.
pub fn with_nodes(state: &LayoutState, updates: &[(NodeId, Option<LayoutNode>)]) -> LayoutState {
    let mut nodes: NodeMap = IndexMap::new();
    for (id, node) in &state.nodes {
        if !updates.iter().any(|(update_id, _)| update_id == id) {
            nodes.insert(id.clone(), node.clone());
        }
    }
    for (id, node) in updates {
        if let Some(node) = node {
            nodes.insert(id.clone(), node.clone());
        }
    }
    LayoutState {
        nodes,
        ..state.clone()
    }
}

/// Replace or delete tab records; see [`with_nodes`].
pub fn with_tabs(state: &LayoutState, updates: &[(TabId, Option<TabRecord>)]) -> LayoutState {
    let mut tabs: TabMap = IndexMap::new();
    for (id, tab) in &state.tabs {
        if !updates.iter().any(|(update_id, _)| update_id == id) {
            tabs.insert(id.clone(), tab.clone());
        }
    }
    for (id, tab) in updates {
        if let Some(tab) = tab {
            tabs.insert(id.clone(), tab.clone());
        }
    }
    LayoutState {
        tabs,
        ..state.clone()
    }
}

/// Insert a value into a list; the slot is clamped to the list's bounds.
pub fn insert_at<T: Clone>(items: &[T], index: usize, value: T) -> Vec<T> {
    let at = index.min(items.len());
    let mut out = items[..at].to_vec();
    out.push(value);
    out.extend_from_slice(&items[at..]);
    out
}

/// Remove one entry from a list.
pub fn remove_at<T: Clone>(items: &[T], index: usize) -> Vec<T> {
    let mut out = items[..index.min(items.len())].to_vec();
    if index < items.len() {
        out.extend_from_slice(&items[index + 1..]);
    }
    out
}

/// Which tab a pane focuses after one leaves it: the previous neighbour when
/// one exists, otherwise the next, otherwise `None`.
pub fn neighbour_tab_id(tabs: &[TabId], removed_index: usize) -> Option<TabId> {
    let remaining = remove_at(tabs, removed_index);
    if remaining.is_empty() {
        return None;
    }
    Some(remaining[removed_index.saturating_sub(1)].clone())
}

/// Copy a pane with a new tab list; the caller keeps `active_tab_id`
/// consistent with `tabs`.
pub fn pane_with_tabs(pane: &PaneNode, tabs: Vec<TabId>, active_tab_id: Option<TabId>) -> PaneNode {
    PaneNode {
        tabs,
        active_tab_id,
        ..pane.clone()
    }
}

/// Swap a node for another in its parent's slot, or make the replacement the
/// docked root.
///
/// # Errors
/// When `target_id` is neither rooted nor parented.
pub fn replace_in_parent(
    state: &LayoutState,
    target_id: &NodeId,
    replacement_id: NodeId,
) -> LayoutResult<LayoutState> {
    match find_parent(state, target_id) {
        None => {
            if &state.root_id != target_id {
                return Err(layout_err!(
                    "layout: {target_id} is neither rooted nor parented"
                ));
            }
            Ok(LayoutState {
                root_id: replacement_id,
                ..state.clone()
            })
        }
        Some(parent) => {
            let children = parent
                .children
                .iter()
                .map(|child| {
                    if child == target_id {
                        replacement_id.clone()
                    } else {
                        child.clone()
                    }
                })
                .collect();
            let updated = SplitNode {
                children,
                ..parent.clone()
            };
            Ok(with_nodes(
                state,
                &[(parent.id.clone().into(), Some(LayoutNode::Split(updated)))],
            ))
        }
    }
}

/// Walk from the docked root to a pane, taking the child `choose` names at
/// every split.
fn descend(
    state: &LayoutState,
    choose: impl Fn(&SplitNode) -> Option<&NodeId>,
) -> LayoutResult<PaneId> {
    let mut node = get_node(state, &state.root_id.clone())?.clone();
    loop {
        match node {
            LayoutNode::Pane(pane) => return Ok(pane.id),
            LayoutNode::Split(split) => {
                let next = choose(&split)
                    .ok_or_else(|| layout_err!("layout: split {} has no children", split.id))?
                    .clone();
                node = get_node(state, &next)?.clone();
            }
        }
    }
}

/// The first docked pane in visual order: the docked root, or the first leaf
/// under it. Focus falls back here when the focused pane is removed, and a new
/// tab lands here when the focused pane floats.
pub fn first_dock_pane_id(state: &LayoutState) -> LayoutResult<PaneId> {
    descend(state, |split| split.children.first())
}

/// The docked pane in the top-right corner: from the root, the last child of
/// every row split and the first child of every column split. Its tab strip is
/// where an embedder's surface-wide controls sit, so they read as the
/// surface's own top-right corner however the tree is divided.
pub fn top_right_pane_id(state: &LayoutState) -> LayoutResult<PaneId> {
    descend(state, |split| match split.axis {
        crate::units::u128b::types::SplitAxis::Row => split.children.last(),
        crate::units::u128b::types::SplitAxis::Column => split.children.first(),
    })
}
