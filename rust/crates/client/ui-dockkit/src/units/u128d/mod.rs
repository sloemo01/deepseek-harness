//! Migration unit `u128d`: pure dockkit layout-tree helpers.
//!
//! This is the behavior-faithful Rust port of
//! `packages/client/ui-dockkit/src/engine/tree.ts`. It is deliberately free of
//! GPUI and host UI types so the operation engine, controller, and any future
//! browser presentation can share the same state transformations.

pub mod tree;

pub use tree::{
    LayoutError, LayoutResult, ListIndex, assert_never, dock_pane_ids, entries_of, find_parent,
    find_tab_pane, first_dock_pane_id, float_index, float_rect, get_node, get_pane, get_pane_node,
    get_split, get_tab, insert_at, keys_of, neighbour_tab_id, normalize_sizes, only_tab_id,
    pane_with_tabs, remove_at, replace_in_parent, top_right_pane_id, with_nodes, with_tabs,
};

#[cfg(test)]
mod tests;
