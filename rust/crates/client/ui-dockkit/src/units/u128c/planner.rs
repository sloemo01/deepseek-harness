//! Intent planning: each interaction, as a pure function from the current
//! state to the operations that carry it out.
//!
//! Planners mint the ids their operations create and enforce the interaction
//! limits, but they hold no state and apply nothing. That split is what lets
//! the same intent vocabulary serve two embeddings — a `DockController` that
//! keeps the state itself, and a host store that keeps it and only needs the
//! operations — without either one reimplementing `open_content`'s identity
//! lookup, `drop_tab`'s region resolution, or the floating cascade.
//!
//! A planner returning no operations means the intent changes nothing; the
//! caller records nothing and notifies nobody.

use super::constraints::{FLOAT_DEFAULT_SIZE, can_split, clamp_sizes, zone_split};
use super::initial::{Mint, TabFactory};
use super::operations::apply_op;
use super::tree::{
    LayoutResult, dock_pane_ids, find_tab_pane, first_dock_pane_id, get_node, get_pane_node,
    get_tab,
};
use crate::units::u128b::types::{
    DockMode, DockZone, FloatRect, LayoutOp, LayoutState, PaneHost, PaneId, PaneNode, SplitId,
    TabId, TabRecord,
};

/// Distance each newly floated panel steps down and right from the last.
const FLOAT_CASCADE_STEP: f64 = 24.0;

/// Where the first floating panel appears, in viewport pixels.
const FLOAT_ORIGIN: (f64, f64) = (160.0, 120.0);

/// Where a new tab should go and what it should say.
pub struct OpenContentInput {
    /// Consistency id: with `kind`, the identity opening twice focuses instead
    /// of adding to.
    pub content_id: String,
    /// The strip copy.
    pub title: String,
    /// The embedder's content family.
    pub kind: String,
    /// Target pane; defaults to the active docked pane.
    pub pane_id: Option<PaneId>,
    /// Strip slot in the target pane; defaults to its end.
    pub index: Option<usize>,
    /// Whether a tab already showing this (kind, content_id) is focused
    /// instead of a second one being opened. Defaults to `true`.
    pub reveal_if_opened: Option<bool>,
}

/// An intent that both acts and names the tab it settled on.
pub struct PlannedTab {
    /// The operations carrying the intent out.
    pub ops: Vec<LayoutOp>,
    /// The tab the intent focused or created.
    pub tab_id: TabId,
}

/// First tab in one pane carrying `content_id`, in strip order.
pub fn find_pane_content_tab(
    state: &LayoutState,
    pane_id: &PaneId,
    content_id: &str,
    kind: Option<&str>,
) -> LayoutResult<Option<TabId>> {
    for tab_id in &get_pane_node(state, pane_id)?.tabs {
        if let Some(tab) = state.tabs.get(tab_id) {
            if tab.content_id == content_id && kind.is_none_or(|kind| tab.kind == kind) {
                return Ok(Some(tab_id.clone()));
            }
        }
    }
    Ok(None)
}

/// First tab carrying `content_id`, searched docked panes first, in visual
/// order.
pub fn find_content_tab(
    state: &LayoutState,
    content_id: &str,
    kind: Option<&str>,
) -> LayoutResult<Option<TabId>> {
    for pane_id in dock_pane_ids(state)
        .into_iter()
        .chain(state.floats.iter().cloned())
    {
        if let Some(found) = find_pane_content_tab(state, &pane_id, content_id, kind)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The pane a new tab lands in: the active pane when docked, else the first
/// docked pane.
pub fn active_dock_pane_id(state: &LayoutState) -> LayoutResult<PaneId> {
    let active = get_pane_node(state, &state.active_pane_id.clone())?;
    if active.host == PaneHost::Dock {
        Ok(active.id.clone())
    } else {
        first_dock_pane_id(state)
    }
}

/// Send a tab into a docked pane, choosing the operation its current host
/// needs.
fn tab_into(source: &PaneNode, tab_id: &TabId, to_pane_id: &PaneId, index: usize) -> LayoutOp {
    if source.host == PaneHost::Float {
        LayoutOp::Unfloat {
            pane_id: source.id.clone(),
            to_pane_id: to_pane_id.clone(),
            index,
        }
    } else {
        LayoutOp::MoveTab {
            tab_id: tab_id.clone(),
            to_pane_id: to_pane_id.clone(),
            index,
        }
    }
}

/// Expand or collapse the docked area. No operations when the value is already
/// current.
pub fn plan_set_expanded(state: &LayoutState, expanded: bool) -> Vec<LayoutOp> {
    if state.expanded == expanded {
        Vec::new()
    } else {
        vec![LayoutOp::SetExpanded { expanded }]
    }
}

/// Switch the presentation. No operations when the value is already current.
pub fn plan_set_mode(state: &LayoutState, mode: DockMode) -> Vec<LayoutOp> {
    if state.mode == mode {
        Vec::new()
    } else {
        vec![LayoutOp::SetMode { mode }]
    }
}

/// Split a pane to its right and seed the new pane. No operations when the
/// pane budget is spent.
pub fn plan_split_pane(
    state: &LayoutState,
    mint: &mut impl Mint,
    pane_id: Option<&PaneId>,
    make_pane_tab: Option<TabFactory<'_>>,
) -> LayoutResult<Vec<LayoutOp>> {
    if !can_split(state) {
        return Ok(Vec::new());
    }
    let target = match pane_id {
        Some(id) => id.clone(),
        None => active_dock_pane_id(state)?,
    };
    if get_pane_node(state, &target)?.host != PaneHost::Dock {
        return Ok(Vec::new());
    }
    let new_pane_id = mint.pane();
    let mut ops: Vec<LayoutOp> = vec![LayoutOp::Split {
        pane_id: target,
        axis: crate::units::u128b::types::SplitAxis::Row,
        direction: crate::units::u128b::types::SplitDirection::After,
        new_pane_id: new_pane_id.clone(),
        new_split_id: mint.split(),
    }];
    // Seeding is its own operation inside the same intent: the record keeps
    // the two apart, one step back undoes both — and the factory decides
    // whether there is anything to seat.
    if let Some(factory) = make_pane_tab {
        let seed = factory(mint.tab());
        ops.push(LayoutOp::OpenTab {
            pane_id: new_pane_id,
            tab: seed,
            index: 0,
        });
    }
    Ok(ops)
}

/// Seat the embedder's seeded tab at the end of a docked pane's strip.
pub fn plan_add_tab(
    state: &LayoutState,
    mint: &mut impl Mint,
    pane_id: &PaneId,
    make_tab: Option<TabFactory<'_>>,
) -> LayoutResult<Vec<LayoutOp>> {
    let Some(factory) = make_tab else {
        return Ok(Vec::new());
    };
    let pane = get_pane_node(state, pane_id)?;
    if pane.host != PaneHost::Dock {
        return Ok(Vec::new());
    }
    Ok(vec![LayoutOp::OpenTab {
        pane_id: pane_id.clone(),
        tab: factory(mint.tab()),
        index: pane.tabs.len(),
    }])
}

/// Open content, or focus the tab already showing it.
pub fn plan_open_content(
    state: &LayoutState,
    mint: &mut impl Mint,
    input: &OpenContentInput,
) -> LayoutResult<PlannedTab> {
    let existing = if input.reveal_if_opened == Some(false) {
        None
    } else {
        find_content_tab(state, &input.content_id, Some(&input.kind))?
    };
    if let Some(existing) = existing {
        return Ok(PlannedTab {
            ops: vec![LayoutOp::FocusTab {
                tab_id: existing.clone(),
            }],
            tab_id: existing,
        });
    }
    let pane_id = match &input.pane_id {
        Some(id) => id.clone(),
        None => active_dock_pane_id(state)?,
    };
    let tab = TabRecord {
        id: mint.tab(),
        kind: input.kind.clone(),
        content_id: input.content_id.clone(),
        title: input.title.clone(),
    };
    let index = match input.index {
        Some(index) => index,
        None => get_pane_node(state, &pane_id)?.tabs.len(),
    };
    Ok(PlannedTab {
        ops: vec![LayoutOp::OpenTab {
            pane_id,
            tab: tab.clone(),
            index,
        }],
        tab_id: tab.id,
    })
}

/// Open a second, independent tab on the same content, beside the original.
pub fn plan_duplicate_tab(
    state: &LayoutState,
    mint: &mut impl Mint,
    tab_id: &TabId,
) -> LayoutResult<PlannedTab> {
    let source = get_tab(state, tab_id)?.clone();
    let pane = find_tab_pane(state, tab_id)?.clone();
    let host = if pane.host == PaneHost::Dock {
        pane.id.clone()
    } else {
        active_dock_pane_id(state)?
    };
    let index = if pane.host == PaneHost::Dock {
        pane.tabs.iter().position(|id| id == tab_id).unwrap_or(0) + 1
    } else {
        get_pane_node(state, &host)?.tabs.len()
    };
    let tab = TabRecord {
        id: mint.tab(),
        ..source
    };
    Ok(PlannedTab {
        ops: vec![LayoutOp::OpenTab {
            pane_id: host,
            tab: tab.clone(),
            index,
        }],
        tab_id: tab.id,
    })
}

/// Put a tab at an explicit strip slot: a reorder inside its own pane,
/// otherwise a move, or a return when it currently floats.
///
/// `index` is the caret slot in the destination strip, counted over the chips
/// as drawn — the dragged chip included when the destination is its own pane,
/// so the slot just before or just after it is where it already sits.
pub fn plan_place_tab(
    state: &LayoutState,
    tab_id: &TabId,
    to_pane_id: &PaneId,
    index: usize,
) -> LayoutResult<Vec<LayoutOp>> {
    let source = find_tab_pane(state, tab_id)?.clone();
    if get_pane_node(state, to_pane_id)?.host != PaneHost::Dock {
        return Ok(Vec::new());
    }
    if source.id == *to_pane_id {
        // `ReorderTab` indexes the strip without the tab: a caret past the
        // chip counts one slot the chip itself vacates.
        let from = source.tabs.iter().position(|id| id == tab_id).unwrap_or(0);
        let to = if index > from { index - 1 } else { index };
        if to == from {
            return Ok(Vec::new());
        }
        return Ok(vec![LayoutOp::ReorderTab {
            tab_id: tab_id.clone(),
            index: to,
        }]);
    }
    Ok(vec![tab_into(&source, tab_id, to_pane_id, index)])
}

/// Resolve a tab release on a pane body: the centre moves the tab in, an edge
/// splits the pane and seats the tab in the new half. A pane's only tab
/// released on that pane's centre changes nothing; released on its edge it
/// splits, and the factory's tab backfills the pane the drag would otherwise
/// empty — without a factory that release also changes nothing, since the
/// split would empty the pane and seat the tab beside where it already was.
pub fn plan_drop_tab(
    state: &LayoutState,
    mint: &mut impl Mint,
    tab_id: &TabId,
    target_pane_id: &PaneId,
    zone: DockZone,
    make_tab: Option<TabFactory<'_>>,
) -> LayoutResult<Vec<LayoutOp>> {
    let source = find_tab_pane(state, tab_id)?.clone();
    let target = get_pane_node(state, target_pane_id)?.clone();
    if target.host != PaneHost::Dock {
        return Ok(Vec::new());
    }
    let Some((axis, direction)) = zone_split(zone) else {
        if source.id == *target_pane_id {
            return Ok(Vec::new());
        }
        return Ok(vec![tab_into(
            &source,
            tab_id,
            target_pane_id,
            target.tabs.len(),
        )]);
    };

    let vacates = source.id == *target_pane_id && source.tabs.len() == 1;
    if vacates && make_tab.is_none() {
        return Ok(Vec::new());
    }
    if !can_split(state) {
        return Ok(Vec::new());
    }
    let new_pane_id = mint.pane();
    let mut ops: Vec<LayoutOp> = vec![LayoutOp::Split {
        pane_id: target_pane_id.clone(),
        axis,
        direction,
        new_pane_id: new_pane_id.clone(),
        new_split_id: mint.split(),
    }];
    // The backfill seats before the move so the moved tab ends focused, as any
    // other drop leaves it.
    if vacates {
        if let Some(factory) = make_tab {
            ops.push(LayoutOp::OpenTab {
                pane_id: target_pane_id.clone(),
                tab: factory(mint.tab()),
                index: source.tabs.len(),
            });
        }
    }
    ops.push(tab_into(&source, tab_id, &new_pane_id, 0));
    Ok(ops)
}

/// Take a tab out into a floating panel; the rectangle defaults to a cascade
/// from the last panel.
pub fn plan_float_tab(
    state: &LayoutState,
    mint: &mut impl Mint,
    tab_id: &TabId,
    rect: Option<FloatRect>,
) -> (Vec<LayoutOp>, PaneId) {
    let step = state.floats.len() as f64 * FLOAT_CASCADE_STEP;
    let new_pane_id = mint.float();
    let rect = rect.unwrap_or(FloatRect {
        x: FLOAT_ORIGIN.0 + step,
        y: FLOAT_ORIGIN.1 + step,
        width: FLOAT_DEFAULT_SIZE.0,
        height: FLOAT_DEFAULT_SIZE.1,
    });
    (
        vec![LayoutOp::Float {
            tab_id: tab_id.clone(),
            new_pane_id: new_pane_id.clone(),
            rect,
        }],
        new_pane_id,
    )
}

/// Send a floating panel's tab back into the docked tree.
pub fn plan_unfloat_pane(
    state: &LayoutState,
    pane_id: &PaneId,
    to_pane_id: Option<&PaneId>,
) -> LayoutResult<Vec<LayoutOp>> {
    let destination = match to_pane_id {
        Some(id) => id.clone(),
        None => active_dock_pane_id(state)?,
    };
    let index = get_pane_node(state, &destination)?.tabs.len();
    Ok(vec![LayoutOp::Unfloat {
        pane_id: pane_id.clone(),
        to_pane_id: destination,
        index,
    }])
}

/// Record the net sizes of a divider drag, clamped to the pane minimum.
pub fn plan_resize_split(split_id: &SplitId, sizes: &[f64], minimum: Option<f64>) -> Vec<LayoutOp> {
    vec![LayoutOp::Resize {
        split_id: split_id.clone(),
        sizes: clamp_sizes(sizes, minimum),
    }]
}

/// Keep the docked area populated after an intent: drop every docked pane the
/// intent left empty, and when the surviving root pane is itself empty, seed
/// it.
///
/// A pane empties when its last tab is closed, moved out, or floated; each
/// such pane is merged away, innermost first, until none remains. The root
/// pane cannot be merged, so it is reseeded instead — with the factory's tab,
/// or left empty when the embedder supplies none. The returned operations
/// continue the intent they follow, so a caller records both as one entry.
pub fn plan_settle(
    state: &LayoutState,
    mint: &mut impl Mint,
    make_tab: Option<TabFactory<'_>>,
) -> LayoutResult<Vec<LayoutOp>> {
    let mut ops: Vec<LayoutOp> = Vec::new();
    let mut current = state.clone();
    loop {
        let mut emptied = None;
        for id in dock_pane_ids(&current) {
            if crate::units::u128b::types::NodeId::Pane(id.clone()) != current.root_id
                && get_pane_node(&current, &id)?.tabs.is_empty()
            {
                emptied = Some(id);
                break;
            }
        }
        let Some(emptied) = emptied else { break };
        let merge = LayoutOp::Merge { pane_id: emptied };
        ops.push(merge.clone());
        current = apply_op(&current, &merge)?.state;
    }
    if let Some(factory) = make_tab {
        if let crate::units::u128b::types::LayoutNode::Pane(root) =
            get_node(&current, &current.root_id.clone())?
        {
            if root.tabs.is_empty() {
                ops.push(LayoutOp::OpenTab {
                    pane_id: root.id.clone(),
                    tab: factory(mint.tab()),
                    index: 0,
                });
            }
        }
    }
    Ok(ops)
}
