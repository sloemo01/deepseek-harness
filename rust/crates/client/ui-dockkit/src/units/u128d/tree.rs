//! Pure tree helpers over `LayoutState`.
//!
//! This is the Rust port of `packages/client/ui-dockkit/src/engine/tree.ts`.
//! Readers fail with the TypeScript kit's exact `layout:` diagnostics when an
//! id dangles or names the wrong kind, while writers return a freshly shaped
//! state and leave untouched values cloned in their existing insertion order.
//! The module is platform-neutral: no GPUI types or host concepts appear here.

use std::hash::Hash;

use dsh_prelude::{serde::Serialize, serde_json};
use indexmap::IndexMap;

pub use crate::units::u128a::tree::{LayoutError, LayoutResult};
use crate::units::u128a::types::{
    FloatRect, LayoutNode, LayoutState, NodeId, PaneHost, PaneId, PaneNode, SplitAxis, SplitNode,
    TabId, TabRecord,
};

/// Fail with a `layout:`-prefixed message, matching the TypeScript throws.
macro_rules! layout_err {
    ($($arg:tt)*) => {
        LayoutError(format!($($arg)*))
    };
}

/// Reject an unhandled discriminant at the end of a closed switch.
///
/// Rust's exhaustive enums make the unhandled value impossible in typed use,
/// but the helper remains part of the kit's contract for boundaries that recover
/// an unexpected value. The value is rendered with JSON serialization, matching
/// `JSON.stringify` in the TypeScript diagnostic.
pub fn assert_never<T: Serialize + ?Sized>(value: &T, what: &str) -> ! {
    let rendered = serde_json::to_string(value).unwrap_or_else(|_| "undefined".to_string());
    panic!("{what}: unhandled {rendered}")
}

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
        LayoutNode::Split(_) => Err(layout_err!("layout: {id} is not a pane")),
    }
}

/// Read a pane by its own id type.
///
/// # Errors
/// When `id` is missing or names a split.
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
        LayoutNode::Pane(_) => Err(layout_err!("layout: {id} is not a split")),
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

/// A floating pane's viewport rectangle.
///
/// # Errors
/// When `pane` is docked or lacks the rectangle a floating pane carries.
pub fn float_rect(pane: &PaneNode) -> LayoutResult<FloatRect> {
    if pane.host != PaneHost::Float {
        return Err(layout_err!("layout: {} is not floating", pane.id));
    }
    pane.rect
        .ok_or_else(|| layout_err!("layout: {} is not floating", pane.id))
}

/// A floating pane's position in the z order, bottom first.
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

/// The pane whose strip lists a tab.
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

/// Docked pane ids in visual order, depth-first through the split tree.
///
/// Floating panes are absent. Unlike a lookup over `nodes`, this walk preserves
/// the TypeScript behavior of failing when the tree references a missing child.
///
/// # Errors
/// When the docked root or any split child is not present in `nodes`.
pub fn dock_pane_ids(state: &LayoutState) -> LayoutResult<Vec<PaneId>> {
    fn walk(state: &LayoutState, id: &NodeId, out: &mut Vec<PaneId>) -> LayoutResult<()> {
        match get_node(state, id)? {
            LayoutNode::Pane(pane) => out.push(pane.id.clone()),
            LayoutNode::Split(split) => {
                for child in &split.children {
                    walk(state, child, out)?;
                }
            }
        }
        Ok(())
    }

    let mut out = Vec::new();
    walk(state, &state.root_id, &mut out)?;
    Ok(out)
}

/// Scale `sizes` so they sum to 1.
///
/// Input that already sums to 1 within the TypeScript kit's tolerance is copied
/// unchanged, so restoring recorded sizes never drifts.
///
/// # Errors
/// When the input total is not above zero.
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

/// `Object.entries` for the insertion-ordered records this kit uses, keeping
/// ownership of both keys and values in the returned entries.
pub fn entries_of<K, V>(record: &IndexMap<K, V>) -> Vec<(K, V)>
where
    K: Clone,
    V: Clone,
{
    record
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `Object.keys` for the insertion-ordered records this kit uses.
pub fn keys_of<K, V>(record: &IndexMap<K, V>) -> Vec<K>
where
    K: Clone,
{
    record.keys().cloned().collect()
}

fn ordered_updates<K, V>(updates: &[(K, Option<V>)]) -> Vec<(K, Option<V>)>
where
    K: Clone + Eq + Hash,
    V: Clone,
{
    let mut order = Vec::new();
    let mut by_key = IndexMap::new();
    for (key, value) in updates {
        if !by_key.contains_key(key) {
            order.push(key.clone());
        }
        by_key.insert(key.clone(), value.clone());
    }
    order
        .into_iter()
        .filter_map(|key| by_key.get(&key).cloned().map(|value| (key.clone(), value)))
        .collect()
}

/// Replace or delete nodes.
///
/// A `None` update deletes that id. Updated existing nodes are reinserted in
/// update order, exactly as the TypeScript object rebuild moves them; untouched
/// nodes keep their order and identity.
pub fn with_nodes(state: &LayoutState, updates: &[(NodeId, Option<LayoutNode>)]) -> LayoutState {
    let updates = ordered_updates(updates);
    let mut nodes = IndexMap::new();
    for (id, node) in &state.nodes {
        if !updates.iter().any(|(update_id, _)| update_id == id) {
            nodes.insert(id.clone(), node.clone());
        }
    }
    for (id, node) in updates {
        if let Some(node) = node {
            nodes.insert(id, node);
        }
    }
    LayoutState {
        nodes,
        ..state.clone()
    }
}

/// Replace or delete tab records; see [`with_nodes`].
pub fn with_tabs(state: &LayoutState, updates: &[(TabId, Option<TabRecord>)]) -> LayoutState {
    let updates = ordered_updates(updates);
    let mut tabs = IndexMap::new();
    for (id, tab) in &state.tabs {
        if !updates.iter().any(|(update_id, _)| update_id == id) {
            tabs.insert(id.clone(), tab.clone());
        }
    }
    for (id, tab) in updates {
        if let Some(tab) = tab {
            tabs.insert(id, tab);
        }
    }
    LayoutState {
        tabs,
        ..state.clone()
    }
}

/// Numeric input accepted by the list helpers.
///
/// Operation slots are `usize` in Rust, while the TypeScript helper contract is
/// a JavaScript `number`. Implementing both keeps ordinary integer calls
/// ergonomic and preserves the oracle's fractional, negative, infinite, and
/// `NaN` coercion behavior when a boundary supplies a floating-point index.
pub trait ListIndex {
    /// View this index as the JavaScript number the source helper received.
    fn as_js_number(self) -> f64;
}

impl ListIndex for usize {
    fn as_js_number(self) -> f64 {
        self as f64
    }
}

impl ListIndex for f64 {
    fn as_js_number(self) -> f64 {
        self
    }
}

fn js_min(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        f64::NAN
    } else if left < right {
        left
    } else {
        right
    }
}

fn js_max(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        f64::NAN
    } else if left > right {
        left
    } else {
        right
    }
}

/// Convert one explicit `Array.prototype.slice` bound exactly as JavaScript
/// does: `NaN` becomes zero, fractional values truncate toward zero, negative
/// values count back from the end, and the result is clamped to the list.
fn js_slice_bound(value: f64, len: usize) -> usize {
    let integer = if value.is_nan() { 0.0 } else { value.trunc() };
    let len = len as f64;
    let bounded = if integer < 0.0 {
        js_max(len + integer, 0.0)
    } else {
        js_min(integer, len)
    };
    bounded as usize
}

/// Insert a value into a list.
///
/// The slot is clamped with JavaScript `Math.max`/`Math.min` and then consumed
/// by `slice`, so fractional input truncates and `NaN` inserts at the start,
/// exactly as in the TypeScript helper.
pub fn insert_at<T: Clone, I: ListIndex>(items: &[T], index: I, value: T) -> Vec<T> {
    let index = index.as_js_number();
    let at = js_max(0.0, js_min(index, items.len() as f64));
    let at = js_slice_bound(at, items.len());
    let mut out = items[..at].to_vec();
    out.push(value);
    out.extend_from_slice(&items[at..]);
    out
}

/// Remove one entry from a list using the source helper's two-slice formula.
///
/// Inputs outside the valid integer range retain JavaScript's exact coercion
/// behavior; ordinary operation indices simply remove one element.
pub fn remove_at<T: Clone, I: ListIndex>(items: &[T], index: I) -> Vec<T> {
    let index = index.as_js_number();
    let end = js_slice_bound(index, items.len());
    let start = js_slice_bound(index + 1.0, items.len());
    let mut out = items[..end].to_vec();
    out.extend_from_slice(&items[start..]);
    out
}

/// Which tab a pane focuses after one leaves it: the previous neighbour when
/// one exists, otherwise the next, otherwise `None`.
pub fn neighbour_tab_id<I: ListIndex>(tabs: &[TabId], removed_index: I) -> Option<TabId> {
    let removed_index = removed_index.as_js_number();
    let remaining = remove_at(tabs, removed_index);
    if remaining.is_empty() {
        return None;
    }
    let focus_index = js_max(0.0, removed_index - 1.0);
    if !focus_index.is_finite() || focus_index.fract() != 0.0 || focus_index < 0.0 {
        return None;
    }
    remaining.get(focus_index as usize).cloned()
}

/// Copy a pane with a new tab list; the caller keeps `active_tab_id` consistent
/// with `tabs`.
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
    let mut node = get_node(state, &state.root_id)?.clone();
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
/// under it.
///
/// # Errors
/// When the docked tree contains a dangling id.
pub fn first_dock_pane_id(state: &LayoutState) -> LayoutResult<PaneId> {
    descend(state, |split| split.children.first())
}

/// The docked pane in the top-right corner: from the root, the last child of
/// every row split and the first child of every column split.
///
/// # Errors
/// When the docked tree contains a dangling id.
pub fn top_right_pane_id(state: &LayoutState) -> LayoutResult<PaneId> {
    descend(state, |split| match split.axis {
        SplitAxis::Row => split.children.last(),
        SplitAxis::Column => split.children.first(),
    })
}
