//! Migration unit `u128c`: the dockkit layout engine.
//!
//! Native Rust port of `packages/client/ui-dockkit`'s engine modules except
//! `tree.ts`: the pure operation engine ([`operations`]), interaction limits
//! ([`constraints`]), drag geometry ([`geometry`]), the float-return spring
//! ([`spring`]), linear operation history ([`sequence`]), initial state and id
//! minting ([`initial`]), intent planning ([`planner`]), and the stateful
//! surface embedding ([`controller`]). The canonical contract model lives in
//! `u128b::types` and is re-exported here.
//!
//! [`tree`] is a documented cross-lane implementation facade: `tree.ts` is
//! assigned to unit `u128d`, which is still a placeholder in this worktree,
//! while the engine cannot compile or be behavior-tested without those exact
//! helpers. It is therefore kept private to this unit's module tree and should
//! be deduplicated by the integrator when `u128d` lands.
//!
//! Every rule is a behavior-faithful port: replaying a recorded operation
//! sequence reproduces the exact same tree, undo applies the inverses captured
//! at record time, and focus-only runs collapse into one undo step — the
//! contracts the TypeScript kit's tests pin.

pub mod constraints;
pub mod controller;
pub mod geometry;
pub mod initial;
pub mod operations;
pub mod planner;
pub mod sequence;
pub mod spring;
pub mod tree;

pub use crate::units::u128b::types::{
    ApplyResult, DockMode, DockZone, FloatRect, LayoutNode, LayoutOp, LayoutState, NodeId, NodeMap,
    PaneAttachment, PaneHost, PaneId, PaneNode, SplitAxis, SplitDirection, SplitId, SplitNode,
    TabId, TabMap, TabRecord,
};
pub use constraints::{
    DOCK_EDGE_FRACTION, DOCK_ZONES, FLOAT_DEFAULT_SIZE, FLOAT_MIN_SIZE, MAX_DOCK_PANES,
    MIN_PANE_FRACTION, can_split, clamp_sizes, dock_pane_count, zone_at, zone_split,
};
pub use controller::{DockController, DockControllerOptions, DockSnapshot};
pub use geometry::{
    DRAG_THRESHOLD, DropTarget, FLOAT_RESISTANCE, FloatBounds, HalvesFit, PaneMeasure, Rect,
    SPLIT_MINIMUMS, Size, SplitMinimums, bounded_resize, contains_point, divider_sizes,
    float_rect_at, halves_fit, insertion_index, legal_float_rect, moved_rect, passed_threshold,
    resisted_rect, resized_rect, unresisted_rect, zone_in_rect,
};
pub use initial::{IdMinter, Mint, TabFactory, create_initial_state};
pub use operations::{apply_op, replay};
pub use planner::{
    OpenContentInput, PlannedTab, active_dock_pane_id, find_content_tab, find_pane_content_tab,
    plan_add_tab, plan_drop_tab, plan_duplicate_tab, plan_float_tab, plan_open_content,
    plan_place_tab, plan_resize_split, plan_set_expanded, plan_set_mode, plan_settle,
    plan_split_pane, plan_unfloat_pane,
};
pub use sequence::{
    EMPTY_HISTORY, History, HistoryEntry, HistoryStep, Sequencer, can_step_back, can_step_forward,
    is_focus_op, record, recorded_ops, step_back, step_forward,
};
pub use spring::{
    SPRING_DEADLINE_MS, SPRING_MAX_FRAME_MS, SPRING_MAX_VELOCITY, SPRING_STALL_MS, SpringAxis,
    launch_velocity, spring_settled, step_spring,
};
pub use tree::{
    LayoutError, LayoutResult, dock_pane_ids, find_parent, find_tab_pane, first_dock_pane_id,
    float_index, float_rect, get_node, get_pane, get_pane_node, get_split, get_tab, insert_at,
    neighbour_tab_id, normalize_sizes, only_tab_id, pane_with_tabs, remove_at, replace_in_parent,
    top_right_pane_id, with_nodes, with_tabs,
};

#[cfg(test)]
mod tests;
