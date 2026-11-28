//! The operation engine: one pure `apply_op` that returns the next state plus
//! the operations that undo it. No GPUI, no ambient state — replaying the same
//! operations over the same initial state always yields the same result,
//! because every id an operation creates travels inside the operation.
//!
//! Interaction limits (pane count, drag preview coalescing) are not enforced
//! here; they belong to the interaction layer (`constraints` and the UI).

use indexmap::IndexMap;

use super::tree::{
    LayoutResult, find_parent, find_tab_pane, first_dock_pane_id, float_index, float_rect,
    get_pane_node, get_split, get_tab, insert_at, layout_err, neighbour_tab_id, normalize_sizes,
    only_tab_id, pane_with_tabs, remove_at, replace_in_parent, with_nodes, with_tabs,
};
use crate::units::u128b::types::{
    ApplyResult, DockMode, FloatRect, LayoutNode, LayoutOp, LayoutState, NodeId, PaneAttachment,
    PaneHost, PaneId, PaneNode, SplitNode, TabId,
};

/// Capture the focus facts of `pane_ids` plus global focus, as the operation
/// that restores them.
fn focus_snapshot(state: &LayoutState, pane_ids: &[PaneId]) -> LayoutResult<LayoutOp> {
    let mut pane_active_tabs: IndexMap<PaneId, Option<TabId>> = IndexMap::new();
    for id in pane_ids {
        pane_active_tabs.insert(id.clone(), get_pane_node(state, id)?.active_tab_id.clone());
    }
    Ok(LayoutOp::RestoreFocus {
        active_pane_id: state.active_pane_id.clone(),
        floats: state.floats.clone(),
        pane_active_tabs,
    })
}

/// Move `pane_id` to the top of the floating z order.
fn raise(floats: &[PaneId], pane_id: &PaneId) -> Vec<PaneId> {
    let mut out: Vec<PaneId> = floats.iter().filter(|id| *id != pane_id).cloned().collect();
    out.push(pane_id.clone());
    out
}

/// Keep `active_pane_id` on a live pane after `state` lost the focused one.
fn reseat_focus(state: LayoutState, removed_pane_id: &PaneId) -> LayoutResult<LayoutState> {
    if &state.active_pane_id != removed_pane_id {
        return Ok(state);
    }
    let first = first_dock_pane_id(&state)?;
    Ok(LayoutState {
        active_pane_id: first,
        ..state
    })
}

/// A fresh empty docked pane.
fn empty_dock_pane(id: PaneId) -> PaneNode {
    PaneNode {
        id,
        host: PaneHost::Dock,
        tabs: Vec::new(),
        active_tab_id: None,
        rect: None,
    }
}

/// Reject an id that a creating operation expects to be free.
fn assert_free_node(state: &LayoutState, id: &NodeId) -> LayoutResult<()> {
    // TypeScript node ids are branded strings in one key space: a pane id and
    // a split id with the same string collide. Rust carries the kind in
    // `NodeId`, so creation checks the raw string rather than only the exact
    // enum key.
    if state
        .nodes
        .keys()
        .any(|existing| existing.as_str() == id.as_str())
    {
        return Err(layout_err!("layout: node {id} already exists"));
    }
    Ok(())
}

/// Reject a tab id that an opening operation expects to be free.
fn assert_free_tab(state: &LayoutState, id: &TabId) -> LayoutResult<()> {
    if state.tabs.contains_key(id) {
        return Err(layout_err!("layout: tab {id} already exists"));
    }
    Ok(())
}

fn apply_split(
    state: &LayoutState,
    pane_id: &PaneId,
    axis: crate::units::u128b::types::SplitAxis,
    direction: crate::units::u128b::types::SplitDirection,
    new_pane_id: &PaneId,
    new_split_id: &crate::units::u128b::types::SplitId,
) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?;
    if pane.host != PaneHost::Dock {
        return Err(layout_err!("layout: split requires a docked pane"));
    }
    assert_free_node(state, &NodeId::Pane(new_pane_id.clone()))?;
    let new_pane = empty_dock_pane(new_pane_id.clone());
    let pane_node_id: NodeId = pane_id.clone().into();

    if let Some(parent) = find_parent(state, &pane_node_id) {
        if parent.axis == axis {
            let index = parent
                .children
                .iter()
                .position(|child| child == &pane_node_id)
                .unwrap_or(0);
            let at = if direction == crate::units::u128b::types::SplitDirection::After {
                index + 1
            } else {
                index
            };
            let children = insert_at(&parent.children, at, new_pane_id.clone().into());
            // The reference pane's share is halved between it and the new pane;
            // the two halves are equal, so the sizes align with `children`
            // whichever side it took.
            let mut sizes = Vec::with_capacity(parent.sizes.len() + 1);
            for (i, size) in parent.sizes.iter().enumerate() {
                if i == index {
                    sizes.push(size / 2.0);
                    sizes.push(size / 2.0);
                } else {
                    sizes.push(*size);
                }
            }
            let updated_parent = SplitNode {
                children,
                sizes: sizes.clone(),
                ..parent.clone()
            };
            let parent_id: NodeId = parent.id.clone().into();
            let inverse_resize = LayoutOp::Resize {
                split_id: parent.id.clone(),
                sizes: parent.sizes.clone(),
            };
            let next = with_nodes(
                state,
                &[
                    (new_pane_id.clone().into(), Some(LayoutNode::Pane(new_pane))),
                    (parent_id, Some(LayoutNode::Split(updated_parent))),
                ],
            );
            return Ok(ApplyResult {
                state: next,
                inverse: [
                    vec![LayoutOp::Merge {
                        pane_id: new_pane_id.clone(),
                    }],
                    vec![inverse_resize],
                ]
                .concat(),
            });
        }
    }

    assert_free_node(state, &NodeId::Split(new_split_id.clone()))?;
    // The reference pane's slot takes the new split; compute that swap before
    // the split node exists, or `find_parent` would find the split itself.
    let rehomed = replace_in_parent(state, &pane_node_id, new_split_id.clone().into())?;
    let children = if direction == crate::units::u128b::types::SplitDirection::After {
        vec![pane_node_id.clone(), new_pane_id.clone().into()]
    } else {
        vec![new_pane_id.clone().into(), pane_node_id.clone()]
    };
    let split = SplitNode {
        id: new_split_id.clone(),
        axis,
        children,
        sizes: vec![0.5, 0.5],
    };
    let next = with_nodes(
        &rehomed,
        &[
            (new_pane_id.clone().into(), Some(LayoutNode::Pane(new_pane))),
            (new_split_id.clone().into(), Some(LayoutNode::Split(split))),
        ],
    );
    Ok(ApplyResult {
        state: next,
        inverse: vec![LayoutOp::Merge {
            pane_id: new_pane_id.clone(),
        }],
    })
}

fn apply_merge(state: &LayoutState, pane_id: &PaneId) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?.clone();
    if !pane.tabs.is_empty() {
        return Err(layout_err!("layout: merge requires an empty pane"));
    }
    let focus = focus_snapshot(state, &[])?;

    if pane.host == PaneHost::Float {
        let index = float_index(state, pane_id)?;
        let without_float = LayoutState {
            floats: remove_at(&state.floats, index),
            ..state.clone()
        };
        let dropped = with_nodes(&without_float, &[(pane_id.clone().into(), None)]);
        return Ok(ApplyResult {
            state: reseat_focus(dropped, pane_id)?,
            inverse: vec![
                LayoutOp::InsertPane {
                    pane,
                    tabs: Vec::new(),
                    attach: PaneAttachment::Float { index },
                },
                focus,
            ],
        });
    }

    let pane_node_id: NodeId = pane_id.clone().into();
    let parent = find_parent(state, &pane_node_id)
        .ok_or_else(|| layout_err!("layout: the docked root pane cannot be merged"))?
        .clone();
    let index = parent
        .children
        .iter()
        .position(|child| child == &pane_node_id)
        .unwrap_or(0);

    if parent.children.len() > 2 {
        let children = remove_at(&parent.children, index);
        let sizes = normalize_sizes(&remove_at(&parent.sizes, index))?;
        let updated_parent = SplitNode {
            children,
            sizes,
            ..parent.clone()
        };
        let dropped = with_nodes(
            state,
            &[
                (pane_id.clone().into(), None),
                (
                    parent.id.clone().into(),
                    Some(LayoutNode::Split(updated_parent)),
                ),
            ],
        );
        return Ok(ApplyResult {
            state: reseat_focus(dropped, pane_id)?,
            inverse: vec![
                LayoutOp::InsertPane {
                    pane,
                    tabs: Vec::new(),
                    attach: PaneAttachment::Child {
                        parent_id: parent.id.clone(),
                        index,
                        sizes: parent.sizes.clone(),
                    },
                },
                focus,
            ],
        });
    }

    let sibling_id = parent
        .children
        .get(1 - index)
        .cloned()
        .ok_or_else(|| layout_err!("layout: merge found a split without a sibling"))?;
    let collapsed = with_nodes(
        &replace_in_parent(state, &parent.id.clone().into(), sibling_id)?,
        &[
            (pane_id.clone().into(), None),
            (parent.id.clone().into(), None),
        ],
    );
    let wrap_children = parent.children.clone();
    Ok(ApplyResult {
        state: reseat_focus(collapsed, pane_id)?,
        inverse: vec![
            LayoutOp::InsertPane {
                pane,
                tabs: Vec::new(),
                attach: PaneAttachment::Wrap {
                    target_id: sibling_id_target(&state, &parent, index),
                    split: SplitNode {
                        children: wrap_children,
                        ..parent.clone()
                    },
                },
            },
            focus,
        ],
    })
}

/// The node the collapsed split's slot now holds: the sibling the parent was
/// replaced by.
fn sibling_id_target(state: &LayoutState, parent: &SplitNode, index: usize) -> NodeId {
    let _ = state;
    parent.children[1 - index].clone()
}

fn apply_open_tab(
    state: &LayoutState,
    pane_id: &PaneId,
    tab: &crate::units::u128b::types::TabRecord,
    index: usize,
) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?;
    if pane.host != PaneHost::Dock {
        return Err(layout_err!("layout: openTab requires a docked pane"));
    }
    assert_free_tab(state, &tab.id)?;
    let focus = focus_snapshot(state, &[pane.id.clone()])?;
    let pane = pane.clone();
    let seated_tabs = insert_at(&pane.tabs, index, tab.id.clone());
    let updated_pane = pane_with_tabs(&pane, seated_tabs, Some(tab.id.clone()));
    let with_tab = with_tabs(state, &[(tab.id.clone(), Some(tab.clone()))]);
    let seated = with_nodes(
        &with_tab,
        &[(pane.id.clone().into(), Some(LayoutNode::Pane(updated_pane)))],
    );
    Ok(ApplyResult {
        state: LayoutState {
            active_pane_id: pane.id.clone(),
            ..seated
        },
        inverse: vec![
            LayoutOp::CloseTab {
                tab_id: tab.id.clone(),
            },
            focus,
        ],
    })
}

fn apply_insert_tab(
    state: &LayoutState,
    pane_id: &PaneId,
    tab: &crate::units::u128b::types::TabRecord,
    index: usize,
) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?;
    if pane.host != PaneHost::Dock {
        return Err(layout_err!("layout: insertTab requires a docked pane"));
    }
    assert_free_tab(state, &tab.id)?;
    let focus = focus_snapshot(state, &[pane.id.clone()])?;
    let pane = pane.clone();
    let tabs = insert_at(&pane.tabs, index, tab.id.clone());
    let active = pane.active_tab_id.clone().or_else(|| Some(tab.id.clone()));
    let updated_pane = pane_with_tabs(&pane, tabs, active);
    let with_tab = with_tabs(state, &[(tab.id.clone(), Some(tab.clone()))]);
    let next = with_nodes(
        &with_tab,
        &[(pane.id.clone().into(), Some(LayoutNode::Pane(updated_pane)))],
    );
    Ok(ApplyResult {
        state: next,
        inverse: vec![
            LayoutOp::CloseTab {
                tab_id: tab.id.clone(),
            },
            focus,
        ],
    })
}

fn apply_close_tab(state: &LayoutState, tab_id: &TabId) -> LayoutResult<ApplyResult> {
    let tab = get_tab(state, tab_id)?.clone();
    let pane = find_tab_pane(state, tab_id)?.clone();
    let index = pane.tabs.iter().position(|id| id == tab_id).unwrap_or(0);
    let focus = focus_snapshot(state, &[pane.id.clone()])?;

    if pane.host == PaneHost::Float {
        let zindex = float_index(state, &pane.id)?;
        let without_float = LayoutState {
            floats: remove_at(&state.floats, zindex),
            ..state.clone()
        };
        let dropped_nodes = with_nodes(&without_float, &[(pane.id.clone().into(), None)]);
        let dropped = with_tabs(&dropped_nodes, &[(tab_id.clone(), None)]);
        return Ok(ApplyResult {
            state: reseat_focus(dropped, &pane.id)?,
            inverse: vec![
                LayoutOp::InsertPane {
                    pane: pane.clone(),
                    tabs: vec![tab],
                    attach: PaneAttachment::Float { index: zindex },
                },
                focus,
            ],
        });
    }

    let active_tab_id = if pane.active_tab_id.as_ref() == Some(tab_id) {
        neighbour_tab_id(&pane.tabs, index)
    } else {
        pane.active_tab_id.clone()
    };
    let updated_pane = pane_with_tabs(&pane, remove_at(&pane.tabs, index), active_tab_id);
    let updated = with_nodes(
        state,
        &[(pane.id.clone().into(), Some(LayoutNode::Pane(updated_pane)))],
    );
    let next = with_tabs(&updated, &[(tab_id.clone(), None)]);
    Ok(ApplyResult {
        state: next,
        inverse: vec![
            LayoutOp::InsertTab {
                pane_id: pane.id.clone(),
                tab,
                index,
            },
            focus,
        ],
    })
}

fn apply_insert_pane(
    state: &LayoutState,
    pane: &PaneNode,
    tabs: &[crate::units::u128b::types::TabRecord],
    attach: &PaneAttachment,
) -> LayoutResult<ApplyResult> {
    assert_free_node(state, &pane.id.clone().into())?;
    if pane.tabs.len() != tabs.len() {
        return Err(layout_err!(
            "layout: insertPane tab records do not match the pane"
        ));
    }
    if pane.host == PaneHost::Dock && !tabs.is_empty() {
        return Err(layout_err!(
            "layout: insertPane returns a docked pane empty"
        ));
    }
    let mut tab_updates: Vec<(TabId, Option<crate::units::u128b::types::TabRecord>)> = Vec::new();
    for tab in tabs {
        assert_free_tab(state, &tab.id)?;
        tab_updates.push((tab.id.clone(), Some(tab.clone())));
    }
    let restored_tab = tabs.first();
    let mut inverse: Vec<LayoutOp> = match restored_tab {
        None => vec![LayoutOp::Merge {
            pane_id: pane.id.clone(),
        }],
        Some(tab) => vec![
            LayoutOp::CloseTab {
                tab_id: tab.id.clone(),
            },
            focus_snapshot(state, &[])?,
        ],
    };

    match attach {
        PaneAttachment::Child {
            parent_id,
            index,
            sizes,
        } => {
            let parent = get_split(state, &parent_id.clone().into())?.clone();
            let children = insert_at(&parent.children, *index, pane.id.clone().into());
            if sizes.len() != children.len() {
                return Err(layout_err!(
                    "layout: insertPane sizes do not match the split"
                ));
            }
            inverse.push(LayoutOp::Resize {
                split_id: parent.id.clone(),
                sizes: parent.sizes.clone(),
            });
            let updated_parent = SplitNode {
                children,
                sizes: sizes.clone(),
                ..parent.clone()
            };
            let with_tab_records = with_tabs(state, &tab_updates);
            let next = with_nodes(
                &with_tab_records,
                &[
                    (pane.id.clone().into(), Some(LayoutNode::Pane(pane.clone()))),
                    (
                        parent.id.clone().into(),
                        Some(LayoutNode::Split(updated_parent)),
                    ),
                ],
            );
            Ok(ApplyResult {
                state: next,
                inverse,
            })
        }
        PaneAttachment::Wrap { target_id, split } => {
            if !split.children.contains(&pane.id.clone().into()) {
                return Err(layout_err!(
                    "layout: insertPane wrap split does not list the pane"
                ));
            }
            let rehomed = replace_in_parent(state, target_id, split.id.clone().into())?;
            let with_tab_records = with_tabs(&rehomed, &tab_updates);
            let next = with_nodes(
                &with_tab_records,
                &[
                    (pane.id.clone().into(), Some(LayoutNode::Pane(pane.clone()))),
                    (
                        split.id.clone().into(),
                        Some(LayoutNode::Split(split.clone())),
                    ),
                ],
            );
            Ok(ApplyResult {
                state: next,
                inverse,
            })
        }
        PaneAttachment::Float { index } => {
            if pane.host != PaneHost::Float {
                return Err(layout_err!(
                    "layout: float attachment requires a floating pane"
                ));
            }
            let floats = insert_at(&state.floats, *index, pane.id.clone());
            let floated = LayoutState {
                floats,
                ..state.clone()
            };
            let with_tab_records = with_tabs(&floated, &tab_updates);
            let next = with_nodes(
                &with_tab_records,
                &[(pane.id.clone().into(), Some(LayoutNode::Pane(pane.clone())))],
            );
            Ok(ApplyResult {
                state: next,
                inverse,
            })
        }
    }
}

fn apply_move_tab(
    state: &LayoutState,
    tab_id: &TabId,
    to_pane_id: &PaneId,
    index: usize,
) -> LayoutResult<ApplyResult> {
    let from = find_tab_pane(state, tab_id)?.clone();
    if from.host != PaneHost::Dock {
        return Err(layout_err!(
            "layout: moveTab source must be docked; use unfloat"
        ));
    }
    let to = get_pane_node(state, to_pane_id)?.clone();
    if to.host != PaneHost::Dock {
        return Err(layout_err!("layout: moveTab target must be docked"));
    }
    if to.id == from.id {
        return Err(layout_err!(
            "layout: moveTab across one pane; use reorderTab"
        ));
    }
    let from_index = from.tabs.iter().position(|id| id == tab_id).unwrap_or(0);
    let focus = focus_snapshot(state, &[from.id.clone(), to.id.clone()])?;
    let active_tab_id = if from.active_tab_id.as_ref() == Some(tab_id) {
        neighbour_tab_id(&from.tabs, from_index)
    } else {
        from.active_tab_id.clone()
    };
    let from_updated = pane_with_tabs(&from, remove_at(&from.tabs, from_index), active_tab_id);
    let to_updated = pane_with_tabs(
        &to,
        insert_at(&to.tabs, index, tab_id.clone()),
        Some(tab_id.clone()),
    );
    let moved = with_nodes(
        state,
        &[
            (from.id.clone().into(), Some(LayoutNode::Pane(from_updated))),
            (to.id.clone().into(), Some(LayoutNode::Pane(to_updated))),
        ],
    );
    Ok(ApplyResult {
        state: LayoutState {
            active_pane_id: to.id.clone(),
            ..moved
        },
        inverse: vec![
            LayoutOp::MoveTab {
                tab_id: tab_id.clone(),
                to_pane_id: from.id.clone(),
                index: from_index,
            },
            focus,
        ],
    })
}

fn apply_reorder_tab(
    state: &LayoutState,
    tab_id: &TabId,
    index: usize,
) -> LayoutResult<ApplyResult> {
    let pane = find_tab_pane(state, tab_id)?.clone();
    let from = pane.tabs.iter().position(|id| id == tab_id).unwrap_or(0);
    let tabs = insert_at(&remove_at(&pane.tabs, from), index, tab_id.clone());
    let updated = PaneNode {
        tabs,
        ..pane.clone()
    };
    let next = with_nodes(
        state,
        &[(pane.id.clone().into(), Some(LayoutNode::Pane(updated)))],
    );
    Ok(ApplyResult {
        state: next,
        inverse: vec![LayoutOp::ReorderTab {
            tab_id: tab_id.clone(),
            index: from,
        }],
    })
}

fn apply_focus_tab(state: &LayoutState, tab_id: &TabId) -> LayoutResult<ApplyResult> {
    let pane = find_tab_pane(state, tab_id)?.clone();
    let focus = focus_snapshot(state, &[pane.id.clone()])?;
    let updated = PaneNode {
        active_tab_id: Some(tab_id.clone()),
        ..pane.clone()
    };
    let focused = with_nodes(
        state,
        &[(pane.id.clone().into(), Some(LayoutNode::Pane(updated)))],
    );
    let floats = if pane.host == PaneHost::Float {
        raise(&focused.floats, &pane.id)
    } else {
        focused.floats.clone()
    };
    Ok(ApplyResult {
        state: LayoutState {
            active_pane_id: pane.id.clone(),
            floats,
            ..focused
        },
        inverse: vec![focus],
    })
}

fn apply_focus_pane(state: &LayoutState, pane_id: &PaneId) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?.clone();
    let focus = focus_snapshot(state, &[])?;
    let floats = if pane.host == PaneHost::Float {
        raise(&state.floats, &pane.id)
    } else {
        state.floats.clone()
    };
    Ok(ApplyResult {
        state: LayoutState {
            active_pane_id: pane.id.clone(),
            floats,
            ..state.clone()
        },
        inverse: vec![focus],
    })
}

fn apply_resize(
    state: &LayoutState,
    split_id: &crate::units::u128b::types::SplitId,
    sizes: &[f64],
) -> LayoutResult<ApplyResult> {
    let split = get_split(state, &split_id.clone().into())?.clone();
    if sizes.len() != split.children.len() {
        return Err(layout_err!("layout: resize sizes do not match the split"));
    }
    if sizes.iter().any(|size| !(*size > 0.0)) {
        return Err(layout_err!("layout: resize sizes must all be above zero"));
    }
    let normalized = normalize_sizes(sizes)?;
    let updated = SplitNode {
        sizes: normalized,
        ..split.clone()
    };
    let next = with_nodes(
        state,
        &[(split.id.clone().into(), Some(LayoutNode::Split(updated)))],
    );
    Ok(ApplyResult {
        state: next,
        inverse: vec![LayoutOp::Resize {
            split_id: split.id.clone(),
            sizes: split.sizes.clone(),
        }],
    })
}

fn apply_float(
    state: &LayoutState,
    tab_id: &TabId,
    new_pane_id: &PaneId,
    rect: FloatRect,
) -> LayoutResult<ApplyResult> {
    get_tab(state, tab_id)?;
    let from = find_tab_pane(state, tab_id)?.clone();
    if from.host != PaneHost::Dock {
        return Err(layout_err!("layout: float requires a docked tab"));
    }
    assert_free_node(state, &new_pane_id.clone().into())?;
    let index = from.tabs.iter().position(|id| id == tab_id).unwrap_or(0);
    let focus = focus_snapshot(state, &[from.id.clone()])?;
    let active_tab_id = if from.active_tab_id.as_ref() == Some(tab_id) {
        neighbour_tab_id(&from.tabs, index)
    } else {
        from.active_tab_id.clone()
    };
    let from_updated = pane_with_tabs(&from, remove_at(&from.tabs, index), active_tab_id);
    let float_pane = PaneNode {
        id: new_pane_id.clone(),
        host: PaneHost::Float,
        tabs: vec![tab_id.clone()],
        active_tab_id: Some(tab_id.clone()),
        rect: Some(rect),
    };
    let floated = with_nodes(
        state,
        &[
            (from.id.clone().into(), Some(LayoutNode::Pane(from_updated))),
            (
                new_pane_id.clone().into(),
                Some(LayoutNode::Pane(float_pane)),
            ),
        ],
    );
    let mut floats = floated.floats.clone();
    floats.push(new_pane_id.clone());
    Ok(ApplyResult {
        state: LayoutState {
            floats,
            active_pane_id: new_pane_id.clone(),
            ..floated
        },
        inverse: vec![
            LayoutOp::Unfloat {
                pane_id: new_pane_id.clone(),
                to_pane_id: from.id.clone(),
                index,
            },
            focus,
        ],
    })
}

fn apply_unfloat(
    state: &LayoutState,
    pane_id: &PaneId,
    to_pane_id: &PaneId,
    index: usize,
) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?.clone();
    let rect = float_rect(&pane)?;
    let tab_id = only_tab_id(&pane)?;
    let to = get_pane_node(state, to_pane_id)?.clone();
    if to.host != PaneHost::Dock {
        return Err(layout_err!("layout: unfloat target must be docked"));
    }
    let focus = focus_snapshot(state, &[to.id.clone()])?;
    let zindex = float_index(state, pane_id)?;
    let without_float = LayoutState {
        floats: remove_at(&state.floats, zindex),
        ..state.clone()
    };
    let to_updated = pane_with_tabs(
        &to,
        insert_at(&to.tabs, index, tab_id.clone()),
        Some(tab_id.clone()),
    );
    let docked = with_nodes(
        &without_float,
        &[
            (pane_id.clone().into(), None),
            (to.id.clone().into(), Some(LayoutNode::Pane(to_updated))),
        ],
    );
    Ok(ApplyResult {
        state: LayoutState {
            active_pane_id: to.id.clone(),
            ..docked
        },
        inverse: vec![
            LayoutOp::Float {
                tab_id,
                new_pane_id: pane_id.clone(),
                rect,
            },
            focus,
        ],
    })
}

/// Give a floating pane a new rectangle, focus it, and raise it: the one
/// operation a drag of it records.
fn reshape_float(state: &LayoutState, pane: &PaneNode, rect: FloatRect) -> LayoutState {
    let updated = PaneNode {
        rect: Some(rect),
        ..pane.clone()
    };
    let reshaped = with_nodes(
        state,
        &[(pane.id.clone().into(), Some(LayoutNode::Pane(updated)))],
    );
    LayoutState {
        active_pane_id: pane.id.clone(),
        floats: raise(&reshaped.floats, &pane.id),
        ..reshaped
    }
}

fn apply_move_float(
    state: &LayoutState,
    pane_id: &PaneId,
    x: f64,
    y: f64,
) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?.clone();
    let rect = float_rect(&pane)?;
    let next = reshape_float(state, &pane, FloatRect { x, y, ..rect });
    Ok(ApplyResult {
        state: next,
        inverse: vec![
            LayoutOp::MoveFloat {
                pane_id: pane_id.clone(),
                x: rect.x,
                y: rect.y,
            },
            focus_snapshot(state, &[])?,
        ],
    })
}

fn apply_resize_float(
    state: &LayoutState,
    pane_id: &PaneId,
    rect: FloatRect,
) -> LayoutResult<ApplyResult> {
    let pane = get_pane_node(state, pane_id)?.clone();
    let before = float_rect(&pane)?;
    if !(rect.width > 0.0) || !(rect.height > 0.0) {
        return Err(layout_err!("layout: float size must be above zero"));
    }
    let next = reshape_float(state, &pane, rect);
    Ok(ApplyResult {
        state: next,
        inverse: vec![
            LayoutOp::ResizeFloat {
                pane_id: pane_id.clone(),
                rect: before,
            },
            focus_snapshot(state, &[])?,
        ],
    })
}

fn apply_restore_focus(
    state: &LayoutState,
    active_pane_id: &PaneId,
    floats: &[PaneId],
    pane_active_tabs: &IndexMap<PaneId, Option<TabId>>,
) -> LayoutResult<ApplyResult> {
    let inverse = focus_snapshot(state, &pane_active_tabs.keys().cloned().collect::<Vec<_>>())?;
    for pane_id in floats {
        let pane = get_pane_node(state, pane_id)?;
        if pane.host != PaneHost::Float {
            return Err(layout_err!(
                "layout: restoreFocus lists docked pane {pane_id} as floating"
            ));
        }
    }
    let mut next = state.clone();
    for (pane_id, active_tab_id) in pane_active_tabs {
        let pane = get_pane_node(&next, pane_id)?.clone();
        let updated = PaneNode {
            active_tab_id: active_tab_id.clone(),
            ..pane
        };
        next = with_nodes(
            &next,
            &[(pane_id.clone().into(), Some(LayoutNode::Pane(updated)))],
        );
    }
    get_pane_node(&next, active_pane_id)?;
    Ok(ApplyResult {
        state: LayoutState {
            active_pane_id: active_pane_id.clone(),
            floats: floats.to_vec(),
            ..next
        },
        inverse: vec![inverse],
    })
}

/// Apply one operation.
///
/// # Errors
/// When the operation addresses missing nodes or breaks a model rule.
pub fn apply_op(state: &LayoutState, op: &LayoutOp) -> LayoutResult<ApplyResult> {
    match op {
        LayoutOp::Split {
            pane_id,
            axis,
            direction,
            new_pane_id,
            new_split_id,
        } => apply_split(state, pane_id, *axis, *direction, new_pane_id, new_split_id),
        LayoutOp::Merge { pane_id } => apply_merge(state, pane_id),
        LayoutOp::OpenTab {
            pane_id,
            tab,
            index,
        } => apply_open_tab(state, pane_id, tab, *index),
        LayoutOp::InsertTab {
            pane_id,
            tab,
            index,
        } => apply_insert_tab(state, pane_id, tab, *index),
        LayoutOp::CloseTab { tab_id } => apply_close_tab(state, tab_id),
        LayoutOp::InsertPane { pane, tabs, attach } => apply_insert_pane(state, pane, tabs, attach),
        LayoutOp::MoveTab {
            tab_id,
            to_pane_id,
            index,
        } => apply_move_tab(state, tab_id, to_pane_id, *index),
        LayoutOp::ReorderTab { tab_id, index } => apply_reorder_tab(state, tab_id, *index),
        LayoutOp::FocusTab { tab_id } => apply_focus_tab(state, tab_id),
        LayoutOp::FocusPane { pane_id } => apply_focus_pane(state, pane_id),
        LayoutOp::Resize { split_id, sizes } => apply_resize(state, split_id, sizes),
        LayoutOp::Float {
            tab_id,
            new_pane_id,
            rect,
        } => apply_float(state, tab_id, new_pane_id, *rect),
        LayoutOp::Unfloat {
            pane_id,
            to_pane_id,
            index,
        } => apply_unfloat(state, pane_id, to_pane_id, *index),
        LayoutOp::MoveFloat { pane_id, x, y } => apply_move_float(state, pane_id, *x, *y),
        LayoutOp::ResizeFloat { pane_id, rect } => apply_resize_float(state, pane_id, *rect),
        LayoutOp::SetExpanded { expanded } => Ok(ApplyResult {
            state: LayoutState {
                expanded: *expanded,
                ..state.clone()
            },
            inverse: vec![LayoutOp::SetExpanded {
                expanded: state.expanded,
            }],
        }),
        LayoutOp::SetMode { mode } => {
            let inverse_mode: DockMode = state.mode;
            Ok(ApplyResult {
                state: LayoutState {
                    mode: *mode,
                    ..state.clone()
                },
                inverse: vec![LayoutOp::SetMode { mode: inverse_mode }],
            })
        }
        LayoutOp::RestoreFocus {
            active_pane_id,
            floats,
            pane_active_tabs,
        } => apply_restore_focus(state, active_pane_id, floats, pane_active_tabs),
    }
}

/// Replay a recorded sequence from `state`.
pub fn replay(state: &LayoutState, ops: &[LayoutOp]) -> LayoutResult<LayoutState> {
    let mut current = state.clone();
    for op in ops {
        current = apply_op(&current, op)?.state;
    }
    Ok(current)
}
