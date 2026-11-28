//! Behavior tests for the `engine/tree.ts` port, including the exact failure
//! text pinned by the TypeScript kit's apply tests.

use indexmap::IndexMap;

use super::*;
use crate::units::u128a::types::{
    DockMode, LayoutNode, LayoutState, NodeId, NodeMap, PaneHost, PaneId, PaneNode, SplitAxis,
    SplitId, SplitNode, TabId, TabMap, TabRecord,
};

fn pane_id(id: &str) -> PaneId {
    PaneId::new(id)
}

fn pane_node_id(id: &str) -> NodeId {
    NodeId::Pane(pane_id(id))
}

fn split_node_id(id: &str) -> NodeId {
    NodeId::Split(SplitId::new(id))
}

fn tab_id(id: &str) -> TabId {
    TabId::new(id)
}

fn tab(id: &str) -> TabRecord {
    TabRecord {
        id: tab_id(id),
        kind: "document".to_string(),
        content_id: format!("content-{id}"),
        title: format!("Tab {id}"),
    }
}

fn dock_pane(id: &str, tabs: &[&str]) -> PaneNode {
    PaneNode {
        id: pane_id(id),
        host: PaneHost::Dock,
        tabs: tabs.iter().map(|id| tab_id(id)).collect(),
        active_tab_id: tabs.first().map(|id| tab_id(id)),
        rect: None,
    }
}

fn split(id: &str, axis: SplitAxis, children: Vec<NodeId>) -> SplitNode {
    let len = children.len();
    SplitNode {
        id: SplitId::new(id),
        axis,
        children,
        sizes: vec![1.0 / len as f64; len],
    }
}

fn fixture() -> LayoutState {
    let p1 = dock_pane("p1", &["t1"]);
    let p2 = dock_pane("p2", &["t2"]);
    let p3 = dock_pane("p3", &["t3"]);
    let column = split(
        "column",
        SplitAxis::Column,
        vec![pane_node_id("p3"), pane_node_id("p2")],
    );
    let root = split(
        "root",
        SplitAxis::Row,
        vec![pane_node_id("p1"), split_node_id("column")],
    );

    let mut nodes: NodeMap = IndexMap::new();
    nodes.insert(split_node_id("root"), LayoutNode::Split(root));
    nodes.insert(pane_node_id("p1"), LayoutNode::Pane(p1));
    nodes.insert(split_node_id("column"), LayoutNode::Split(column));
    nodes.insert(pane_node_id("p3"), LayoutNode::Pane(p3));
    nodes.insert(pane_node_id("p2"), LayoutNode::Pane(p2));

    let mut tabs: TabMap = IndexMap::new();
    for id in ["t1", "t2", "t3"] {
        let record = tab(id);
        tabs.insert(record.id.clone(), record);
    }

    LayoutState {
        nodes,
        tabs,
        root_id: split_node_id("root"),
        floats: Vec::new(),
        active_pane_id: pane_id("p1"),
        expanded: true,
        mode: DockMode::Push,
    }
}

#[test]
fn readers_fail_with_the_exact_typescript_messages() {
    let state = fixture();
    let missing = pane_node_id("nope");

    assert_eq!(
        get_node(&state, &missing).unwrap_err().to_string(),
        "layout: unknown node nope"
    );
    assert_eq!(
        get_pane(&state, &state.root_id).unwrap_err().to_string(),
        "layout: root is not a pane"
    );
    assert_eq!(
        get_split(&state, &pane_node_id("p1"))
            .unwrap_err()
            .to_string(),
        "layout: p1 is not a split"
    );
    assert_eq!(
        get_tab(&state, &tab_id("nope")).unwrap_err().to_string(),
        "layout: unknown tab nope"
    );
    assert_eq!(
        find_tab_pane(&state, &tab_id("nope"))
            .unwrap_err()
            .to_string(),
        "layout: tab nope has no pane"
    );
    assert_eq!(
        replace_in_parent(&state, &missing, pane_node_id("p1"))
            .unwrap_err()
            .to_string(),
        "layout: nope is neither rooted nor parented"
    );
}

#[test]
fn float_readers_return_rect_z_index_and_only_tab() {
    let mut state = fixture();
    let rect = crate::units::u128a::types::FloatRect {
        x: 10.0,
        y: 20.0,
        width: 300.0,
        height: 200.0,
    };
    let floating = PaneNode {
        id: pane_id("float"),
        host: PaneHost::Float,
        tabs: vec![tab_id("tf")],
        active_tab_id: Some(tab_id("tf")),
        rect: Some(rect),
    };
    state.floats.push(pane_id("float"));
    state
        .nodes
        .insert(pane_node_id("float"), LayoutNode::Pane(floating.clone()));
    state.tabs.insert(tab_id("tf"), tab("tf"));

    assert_eq!(float_rect(&floating).unwrap(), rect);
    assert_eq!(float_index(&state, &pane_id("float")).unwrap(), 0);
    assert_eq!(only_tab_id(&floating).unwrap(), tab_id("tf"));

    let docked = get_pane_node(&state, &pane_id("p1")).unwrap();
    assert_eq!(
        float_rect(docked).unwrap_err().to_string(),
        "layout: p1 is not floating"
    );
    assert_eq!(
        float_index(&state, &pane_id("p1")).unwrap_err().to_string(),
        "layout: floating pane p1 is not in the z order"
    );

    let two = PaneNode {
        tabs: vec![tab_id("tf"), tab_id("other")],
        ..floating
    };
    assert_eq!(
        only_tab_id(&two).unwrap_err().to_string(),
        "layout: float does not hold exactly one tab"
    );
}

#[test]
fn dock_order_first_and_top_right_follow_the_split_axes() {
    let state = fixture();
    assert_eq!(
        dock_pane_ids(&state).unwrap(),
        vec![pane_id("p1"), pane_id("p3"), pane_id("p2")]
    );
    assert_eq!(first_dock_pane_id(&state).unwrap(), pane_id("p1"));
    assert_eq!(top_right_pane_id(&state).unwrap(), pane_id("p3"));
    assert!(find_parent(&state, &state.root_id).is_none());
    assert_eq!(
        find_parent(&state, &pane_node_id("p3")).unwrap().id,
        SplitId::new("column")
    );
}

#[test]
fn dangling_tree_children_fail_instead_of_being_skipped() {
    let state = fixture();
    let corrupt = with_nodes(&state, &[(pane_node_id("p3"), None)]);
    assert_eq!(
        dock_pane_ids(&corrupt).unwrap_err().to_string(),
        "layout: unknown node p3"
    );
    assert_eq!(
        top_right_pane_id(&corrupt).unwrap_err().to_string(),
        "layout: unknown node p3"
    );
    // The first-pane walk stops at the first leaf, just like the TypeScript
    // recursive-descent helper, so it never reaches the dangling sibling.
    assert_eq!(first_dock_pane_id(&corrupt).unwrap(), pane_id("p1"));
}

#[test]
fn normalize_sizes_copies_exact_fractions_and_scales_weights() {
    let exact = [0.25, 0.75];
    assert_eq!(normalize_sizes(&exact).unwrap(), exact);
    assert_eq!(normalize_sizes(&[1.0, 3.0]).unwrap(), vec![0.25, 0.75]);
    assert_eq!(
        normalize_sizes(&[0.0, 0.0]).unwrap_err().to_string(),
        "layout: sizes must sum above zero"
    );
    assert!(normalize_sizes(&[0.0, -1.0]).is_err());
}

#[test]
fn entries_and_keys_preserve_insertion_order_and_key_types() {
    let state = fixture();
    let keys = keys_of(&state.nodes);
    assert_eq!(
        keys,
        vec![
            split_node_id("root"),
            pane_node_id("p1"),
            split_node_id("column"),
            pane_node_id("p3"),
            pane_node_id("p2"),
        ]
    );
    let entries = entries_of(&state.nodes);
    assert_eq!(entries.len(), 5);
    assert_eq!(entries[0].0, split_node_id("root"));
    assert!(matches!(entries[0].1, LayoutNode::Split(_)));
}

#[test]
fn with_nodes_replaces_deletes_and_reorders_exactly_like_the_record_rebuild() {
    let state = fixture();
    let replacement_root = split("root", SplitAxis::Row, vec![pane_node_id("p1")]);
    let added = dock_pane("added", &[]);
    let next = with_nodes(
        &state,
        &[
            (pane_node_id("p2"), None),
            (pane_node_id("added"), Some(LayoutNode::Pane(added))),
            (
                split_node_id("root"),
                Some(LayoutNode::Split(replacement_root)),
            ),
        ],
    );

    assert!(!next.nodes.contains_key(&pane_node_id("p2")));
    assert!(next.nodes.contains_key(&pane_node_id("added")));
    assert_eq!(
        keys_of(&next.nodes),
        vec![
            pane_node_id("p1"),
            split_node_id("column"),
            pane_node_id("p3"),
            pane_node_id("added"),
            split_node_id("root"),
        ]
    );
}

#[test]
fn with_tabs_replaces_deletes_and_preserves_untouched_records() {
    let state = fixture();
    let added = tab("t4");
    let next = with_tabs(&state, &[(tab_id("t2"), None), (tab_id("t4"), Some(added))]);
    assert_eq!(
        keys_of(&next.tabs),
        vec![tab_id("t1"), tab_id("t3"), tab_id("t4")]
    );
    assert_eq!(get_tab(&next, &tab_id("t1")).unwrap(), &tab("t1"));
    assert!(get_tab(&next, &tab_id("t2")).is_err());
}

#[test]
fn list_helpers_insert_remove_and_pick_the_close_neighbor() {
    assert_eq!(insert_at(&[1, 2], 0, 9), vec![9, 1, 2]);
    assert_eq!(insert_at(&[1, 2], 99, 9), vec![1, 2, 9]);
    assert_eq!(insert_at(&[1, 2], 1.7, 9), vec![1, 9, 2]);
    assert_eq!(insert_at(&[1, 2], -1.0, 9), vec![9, 1, 2]);
    assert_eq!(insert_at(&[1, 2], f64::NAN, 9), vec![9, 1, 2]);
    assert_eq!(remove_at(&[1, 2, 3], 1), vec![1, 3]);
    assert_eq!(remove_at(&[1, 2, 3], 99), vec![1, 2, 3]);
    assert_eq!(remove_at(&[1, 2, 3], 1.7), vec![1, 3]);
    assert_eq!(remove_at(&[1, 2, 3], -1.0), vec![1, 2, 1, 2, 3]);
    assert_eq!(remove_at(&[1, 2, 3], f64::NAN), vec![1, 2, 3]);

    let tabs = vec![tab_id("a"), tab_id("b"), tab_id("c")];
    assert_eq!(neighbour_tab_id(&tabs, 1), Some(tab_id("a")));
    assert_eq!(neighbour_tab_id(&tabs, 0), Some(tab_id("b")));
    assert_eq!(neighbour_tab_id(&tabs, 2), Some(tab_id("b")));
    assert_eq!(neighbour_tab_id(&tabs, -1.0), Some(tab_id("a")));
    assert_eq!(neighbour_tab_id(&tabs, 1.7), None);
    assert_eq!(neighbour_tab_id(&tabs, f64::NAN), None);
    assert_eq!(neighbour_tab_id(&[tab_id("a")], 0), None);
}

#[test]
fn pane_with_tabs_copies_the_pane_and_replaces_only_strip_facts() {
    let pane = dock_pane("p", &["a"]);
    let copied = pane_with_tabs(&pane, vec![tab_id("b")], Some(tab_id("b")));
    assert_eq!(copied.id, pane.id);
    assert_eq!(copied.host, pane.host);
    assert_eq!(copied.tabs, vec![tab_id("b")]);
    assert_eq!(copied.active_tab_id, Some(tab_id("b")));
}

#[test]
fn replace_in_parent_rewrites_child_slots_or_the_root() {
    let state = fixture();
    let next = replace_in_parent(&state, &pane_node_id("p3"), pane_node_id("new")).unwrap();
    let column = get_split(&next, &split_node_id("column")).unwrap();
    assert_eq!(
        column.children,
        vec![pane_node_id("new"), pane_node_id("p2")]
    );

    let rerooted = replace_in_parent(&state, &state.root_id, pane_node_id("p1")).unwrap();
    assert_eq!(rerooted.root_id, pane_node_id("p1"));
}

#[test]
#[should_panic(expected = "layout: thing: unhandled \"nope\"")]
fn assert_never_names_the_unhandled_value_as_json() {
    assert_never("nope", "layout: thing");
}
