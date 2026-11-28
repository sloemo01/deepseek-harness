//! Behavior tests mirroring the TypeScript kit's pinned contracts: operation
//! apply/inverse round trips, undo across focus runs, planner intents, drag
//! geometry, and the float spring.

use super::*;

fn factory(id: TabId) -> TabRecord {
    TabRecord {
        kind: "pane".to_string(),
        content_id: format!("pane-{}", id.0),
        title: format!("Pane {}", id.0),
        id,
    }
}

fn controller() -> DockController<'static> {
    DockController::new(DockControllerOptions {
        make_initial_tab: Some(&factory),
        make_pane_tab: Some(&factory),
        mode: DockMode::Push,
    })
}

#[test]
fn initial_state_is_one_docked_pane_collapsed() {
    let controller = controller();
    let snapshot = controller.snapshot();
    assert!(!snapshot.state.expanded);
    assert_eq!(snapshot.state.floats.len(), 0);
    assert_eq!(dock_pane_ids(&snapshot.state).len(), 1);
    let root = get_pane_node(&snapshot.state, &snapshot.state.active_pane_id).unwrap();
    assert_eq!(root.tabs.len(), 1);
}

#[test]
fn open_content_deduplicates_by_kind_and_content_id() {
    let mut controller = controller();
    let input = OpenContentInput {
        content_id: "doc".to_string(),
        title: "Doc".to_string(),
        kind: "document".to_string(),
        pane_id: None,
        index: None,
        reveal_if_opened: None,
    };
    let first = controller.open_content(&input).unwrap();
    let second = controller.open_content(&input).unwrap();
    assert_eq!(first, second);
    let snapshot = controller.snapshot();
    let pane = get_pane_node(&snapshot.state, &snapshot.state.active_pane_id).unwrap();
    assert_eq!(pane.tabs.len(), 2); // initial tab plus the document
}

#[test]
fn split_and_merge_round_trip_through_undo() {
    let mut controller = controller();
    let before = controller.snapshot().state.clone();
    assert!(controller.split_pane(None).unwrap());
    assert_eq!(dock_pane_count(&controller.snapshot().state), 2);
    assert!(controller.undo().unwrap());
    assert_eq!(controller.snapshot().state, before);
    assert!(controller.redo().unwrap());
    assert_eq!(dock_pane_count(&controller.snapshot().state), 2);
}

#[test]
fn pane_budget_caps_at_four_docked_panes() {
    let mut controller = controller();
    assert!(controller.split_pane(None).unwrap());
    assert!(controller.split_pane(None).unwrap());
    assert!(controller.split_pane(None).unwrap());
    assert!(!controller.split_pane(None).unwrap());
    assert_eq!(dock_pane_count(&controller.snapshot().state), 4);
    assert!(!controller.snapshot().can_split);
}

#[test]
fn focus_run_collapses_into_one_undo_step() {
    let mut controller = controller();
    let initial_tab = controller.snapshot().state.active_pane_id.clone();
    let snapshot_binding_pane = controller.snapshot();
    let pane = get_pane_node(&snapshot_binding_pane.state, &initial_tab)
        .unwrap()
        .clone();
    let first = pane.tabs[0].clone();
    let input = OpenContentInput {
        content_id: "x".to_string(),
        title: "X".to_string(),
        kind: "document".to_string(),
        pane_id: None,
        index: None,
        reveal_if_opened: None,
    };
    let second = controller.open_content(&input).unwrap();
    // Two consecutive focus-only intents.
    controller.focus_tab(&first).unwrap();
    controller.focus_tab(&second).unwrap();
    let before_focus = controller.snapshot().state.clone();
    let _ = before_focus;
    // One undo swallows both focus moves plus lands on the pre-focus state.
    assert!(controller.undo().unwrap());
    let snapshot_binding_pane = controller.snapshot();
    let pane = get_pane_node(&snapshot_binding_pane.state, &initial_tab).unwrap();
    assert_eq!(pane.active_tab_id.as_ref(), Some(&second));
}

#[test]
fn close_tab_focuses_the_previous_neighbour() {
    let mut controller = controller();
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    let mut ids = Vec::new();
    for name in ["a", "b"] {
        ids.push(
            controller
                .open_content(&OpenContentInput {
                    content_id: format!("content-{name}"),
                    title: format!("Tab {name}"),
                    kind: "test".to_string(),
                    pane_id: None,
                    index: None,
                    reveal_if_opened: None,
                })
                .unwrap(),
        );
    }
    let snapshot_binding_pane = controller.snapshot();
    let pane = get_pane_node(&snapshot_binding_pane.state, &pane_id)
        .unwrap()
        .clone();
    assert_eq!(pane.active_tab_id.as_ref(), Some(&ids[1]));
    controller.close_tab(&ids[1]).unwrap();
    let snapshot_binding_pane = controller.snapshot();
    let pane = get_pane_node(&snapshot_binding_pane.state, &pane_id).unwrap();
    assert_eq!(pane.active_tab_id.as_ref(), Some(&ids[0]));
}

#[test]
fn float_and_unfloat_round_trip() {
    let mut controller = controller();
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    let snapshot_binding_tab_id = controller.snapshot();
    let tab_id = get_pane_node(&snapshot_binding_tab_id.state, &pane_id)
        .unwrap()
        .tabs[0]
        .clone();
    let float_pane = controller.float_tab(&tab_id, None).unwrap();
    let snapshot = controller.snapshot();
    assert_eq!(snapshot.state.floats, vec![float_pane.clone()]);
    assert_eq!(snapshot.state.active_pane_id, float_pane.clone());
    controller.unfloat_pane(&float_pane, None).unwrap();
    let snapshot = controller.snapshot();
    assert!(snapshot.state.floats.is_empty());
    let pane = get_pane_node(&snapshot.state, &pane_id).unwrap();
    assert!(pane.tabs.contains(&tab_id));
}

#[test]
fn float_cascade_steps_each_panel_down_and_right() {
    let state_ops = {
        let mut controller = controller();
        let pane_id = controller.snapshot().state.active_pane_id.clone();
        let snapshot_binding_first_tab = controller.snapshot();
        let first_tab = get_pane_node(&snapshot_binding_first_tab.state, &pane_id)
            .unwrap()
            .tabs[0]
            .clone();
        // Seat a second tab so the docked pane keeps one when the first floats.
        let extra = controller
            .open_content(&OpenContentInput {
                content_id: "extra".to_string(),
                title: "Extra".to_string(),
                kind: "document".to_string(),
                pane_id: None,
                index: None,
                reveal_if_opened: None,
            })
            .unwrap();
        let first_pane = controller.float_tab(&first_tab, None).unwrap();
        let second_pane = controller.float_tab(&extra, None).unwrap();
        let snapshot = controller.snapshot();
        let first = float_rect(get_pane_node(&snapshot.state, &first_pane).unwrap()).unwrap();
        let second = float_rect(get_pane_node(&snapshot.state, &second_pane).unwrap()).unwrap();
        (first, second)
    };
    assert!((state_ops.1.x - state_ops.0.x - 24.0).abs() < 1e-9);
    assert!((state_ops.1.y - state_ops.0.y - 24.0).abs() < 1e-9);
}

#[test]
fn zone_resolution_matches_the_ts_edge_rule() {
    assert_eq!(zone_at(0.1, 0.5, None), DockZone::Left);
    assert_eq!(zone_at(0.9, 0.5, None), DockZone::Right);
    assert_eq!(zone_at(0.5, 0.1, None), DockZone::Top);
    assert_eq!(zone_at(0.5, 0.9, None), DockZone::Bottom);
    assert_eq!(zone_at(0.5, 0.5, None), DockZone::Center);
    // The closest edge wins inside the band.
    assert_eq!(zone_at(0.1, 0.15, None), DockZone::Left);
    assert_eq!(
        zone_split(DockZone::Left),
        Some((SplitAxis::Row, SplitDirection::Before))
    );
    assert_eq!(
        zone_split(DockZone::Bottom),
        Some((SplitAxis::Column, SplitDirection::After))
    );
    assert_eq!(zone_split(DockZone::Center), None);
}

#[test]
fn clamp_sizes_holds_the_floor_exactly() {
    let clamped = clamp_sizes(&[0.02, 0.5, 0.48], None);
    let total: f64 = clamped.iter().sum();
    assert!((total - 1.0).abs() < 1e-9);
    assert!(
        clamped
            .iter()
            .all(|share| *share >= MIN_PANE_FRACTION - 1e-12)
    );
    assert!((clamped[0] - MIN_PANE_FRACTION).abs() < 1e-9);
}

#[test]
fn divider_sizes_shifts_only_the_two_neighbours() {
    let sizes = divider_sizes(&[0.25, 0.25, 0.5], 0, 0.1);
    assert_eq!(sizes, vec![0.35, 0.15, 0.5]);
}

#[test]
fn resisted_rect_round_trips_through_unresisted() {
    let bounds = FloatBounds {
        top: 32.0,
        width: 1200.0,
        height: 800.0,
    };
    let desired = FloatRect {
        x: -200.0,
        y: 100.0,
        width: 380.0,
        height: 300.0,
    };
    let drawn = resisted_rect(&desired, &bounds);
    // The panel draws past the edge, but within FLOAT_RESISTANCE of it.
    assert!(drawn.x < 0.0);
    assert!(drawn.x > -FLOAT_RESISTANCE);
    let start = unresisted_rect(&drawn, &bounds);
    let redrawn = resisted_rect(&start, &bounds);
    assert!((redrawn.x - drawn.x).abs() < 1.0);
}

#[test]
fn legal_float_rect_caps_oversized_panels() {
    let bounds = FloatBounds {
        top: 32.0,
        width: 500.0,
        height: 400.0,
    };
    let rect = FloatRect {
        x: 100.0,
        y: 100.0,
        width: 900.0,
        height: 900.0,
    };
    let legal = legal_float_rect(&rect, &bounds);
    assert!(legal.width <= bounds.width);
    assert!(legal.height <= bounds.height - bounds.top);
    assert!(legal.x >= 0.0 && legal.x + legal.width <= bounds.width + 1e-9);
    assert!(legal.y >= bounds.top && legal.y + legal.height <= bounds.height + 1e-9);
}

#[test]
fn spring_settles_at_its_target() {
    let mut axis = SpringAxis {
        position: -80.0,
        velocity: 0.0,
    };
    for _ in 0..240 {
        axis = step_spring(&axis, 0.0, 1.0 / 120.0);
    }
    assert!(spring_settled(&axis, 0.0));
}

#[test]
fn launch_velocity_keeps_the_return_in_reach() {
    let velocity = launch_velocity(-100.0, 0.0, SPRING_MAX_VELOCITY, FLOAT_RESISTANCE);
    let mut axis = SpringAxis {
        position: -100.0,
        velocity,
    };
    let mut farthest = 0.0_f64;
    for _ in 0..480 {
        axis = step_spring(&axis, 0.0, 1.0 / 240.0);
        farthest = farthest.max(axis.position.abs());
    }
    assert!(farthest <= FLOAT_RESISTANCE + 1e-6);
}

#[test]
fn replay_reproduces_recorded_ids() {
    let mut controller = controller();
    controller.split_pane(None).unwrap();
    let input = OpenContentInput {
        content_id: "replay".to_string(),
        title: "Replay".to_string(),
        kind: "document".to_string(),
        pane_id: None,
        index: None,
        reveal_if_opened: None,
    };
    controller.open_content(&input).unwrap();
    let recorded = controller.ops();
    let end = controller.snapshot().state.clone();

    // Replaying the same operations from the same initial state reproduces the
    // exact tree — the recorded-ids contract.
    let mut minter = IdMinter::default();
    let initial = create_initial_state(&mut minter, Some(&factory), DockMode::Push);
    let replayed = replay(&initial, &recorded).unwrap();
    assert_eq!(replayed, end);
}

#[test]
fn undo_after_new_intent_drops_the_redo_branch() {
    let mut controller = controller();
    controller.split_pane(None).unwrap();
    assert!(controller.undo().unwrap());
    assert!(controller.snapshot().can_redo);
    let input = OpenContentInput {
        content_id: "branch".to_string(),
        title: "Branch".to_string(),
        kind: "document".to_string(),
        pane_id: None,
        index: None,
        reveal_if_opened: None,
    };
    controller.open_content(&input).unwrap();
    assert!(!controller.snapshot().can_redo);
    assert!(!controller.redo().unwrap());
}

#[test]
fn merge_errors_on_a_non_empty_pane() {
    let controller = controller();
    let state = controller.snapshot().state.clone();
    let pane_id = state.active_pane_id.clone();
    let result = apply_op(&state, &LayoutOp::Merge { pane_id });
    assert!(result.is_err());
}

#[test]
fn resize_rejects_non_positive_shares() {
    let mut controller = controller();
    controller.split_pane(None).unwrap();
    let state = controller.snapshot().state.clone();
    let split_id = state
        .nodes
        .values()
        .find_map(|node| match node {
            LayoutNode::Split(split) => Some(split.id.clone()),
            _ => None,
        })
        .unwrap();
    let result = apply_op(
        &state,
        &LayoutOp::Resize {
            split_id,
            sizes: vec![0.0, 1.0],
        },
    );
    assert!(result.is_err());
}

#[test]
fn drop_tab_on_edge_splits_and_seats_the_tab_in_the_new_half() {
    let mut controller = controller();
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    let tab_id = {
        let snap = controller.snapshot();
        get_pane_node(&snap.state, &pane_id).unwrap().tabs[0].clone()
    };
    // Seed a second tab so the pane is not vacated.
    controller
        .open_content(&OpenContentInput {
            content_id: "second".to_string(),
            title: "Second".to_string(),
            kind: "test".to_string(),
            pane_id: None,
            index: None,
            reveal_if_opened: None,
        })
        .unwrap();
    assert!(
        controller
            .drop_tab(&tab_id, &pane_id, DockZone::Right)
            .unwrap()
    );
    let snapshot = controller.snapshot();
    assert_eq!(dock_pane_count(&snapshot.state), 2);
    // The dragged tab now lives in a different pane than the second tab.
    let panes_with_tab: Vec<_> = snapshot
        .state
        .nodes
        .values()
        .filter_map(|node| match node {
            LayoutNode::Pane(pane) if pane.tabs.contains(&tab_id) => Some(pane.id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(panes_with_tab.len(), 1);
    assert_ne!(panes_with_tab[0], pane_id);
}

#[test]
fn drop_tab_center_on_own_pane_changes_nothing() {
    let mut controller = controller();
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    let tab_id = {
        let snap = controller.snapshot();
        get_pane_node(&snap.state, &pane_id).unwrap().tabs[0].clone()
    };
    assert!(
        !controller
            .drop_tab(&tab_id, &pane_id, DockZone::Center)
            .unwrap()
    );
}

#[test]
fn reorder_within_a_pane_accounts_for_the_vacated_slot() {
    let mut controller = controller();
    let mut ids = Vec::new();
    for name in ["x", "y"] {
        ids.push(
            controller
                .open_content(&OpenContentInput {
                    content_id: format!("c-{name}"),
                    title: name.to_string(),
                    kind: "test".to_string(),
                    pane_id: None,
                    index: None,
                    reveal_if_opened: None,
                })
                .unwrap(),
        );
    }
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    // Caret slot 0 places the last-opened tab at the strip's start.
    assert!(controller.place_tab(&ids[1], &pane_id, 0).unwrap());
    let snap = controller.snapshot();
    let pane = get_pane_node(&snap.state, &pane_id).unwrap();
    assert_eq!(pane.tabs[0], ids[1]);
    // Placing a tab where it already sits is a no-op.
    assert!(!controller.place_tab(&ids[1], &pane_id, 1).unwrap());
}

#[test]
fn merge_of_emptied_pane_collapses_two_child_split() {
    let mut controller = controller();
    controller.split_pane(None).unwrap();
    let snapshot_before = controller.snapshot().state.clone();
    assert_eq!(dock_pane_count(&snapshot_before), 2);
    // Undo fully restores the one-pane tree including split node removal.
    assert!(controller.undo().unwrap());
    let snapshot = controller.snapshot();
    assert_eq!(dock_pane_count(&snapshot.state), 1);
    assert!(
        snapshot
            .state
            .nodes
            .values()
            .all(|node| !matches!(node, LayoutNode::Split(_)))
    );
}

#[test]
fn focus_pane_raises_floating_z_order() {
    let mut controller = controller();
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    let first_tab = {
        let snap = controller.snapshot();
        get_pane_node(&snap.state, &pane_id).unwrap().tabs[0].clone()
    };
    let second = controller
        .open_content(&OpenContentInput {
            content_id: "floater-2".to_string(),
            title: "F2".to_string(),
            kind: "test".to_string(),
            pane_id: None,
            index: None,
            reveal_if_opened: None,
        })
        .unwrap();
    let first_float = controller.float_tab(&first_tab, None).unwrap();
    let second_float = controller.float_tab(&second, None).unwrap();
    assert_eq!(
        controller.snapshot().state.floats,
        vec![first_float.clone(), second_float.clone()]
    );
    controller.focus_pane(&first_float).unwrap();
    assert_eq!(
        controller.snapshot().state.floats,
        vec![second_float, first_float.clone()]
    );
    assert_eq!(controller.snapshot().state.active_pane_id, first_float);
}

#[test]
fn move_and_resize_float_record_inverse_focus_and_rect() {
    let mut controller = controller();
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    let tab_id = {
        let snap = controller.snapshot();
        get_pane_node(&snap.state, &pane_id).unwrap().tabs[0].clone()
    };
    controller
        .open_content(&OpenContentInput {
            content_id: "stayer".to_string(),
            title: "S".to_string(),
            kind: "test".to_string(),
            pane_id: None,
            index: None,
            reveal_if_opened: None,
        })
        .unwrap();
    let float_pane = controller.float_tab(&tab_id, None).unwrap();
    let original = {
        let snap = controller.snapshot();
        float_rect(get_pane_node(&snap.state, &float_pane).unwrap()).unwrap()
    };
    controller.move_float(&float_pane, 400.0, 300.0).unwrap();
    {
        let snap = controller.snapshot();
        let moved = float_rect(get_pane_node(&snap.state, &float_pane).unwrap()).unwrap();
        assert_eq!((moved.x, moved.y), (400.0, 300.0));
    }
    assert!(controller.undo().unwrap());
    let snap = controller.snapshot();
    let restored = float_rect(get_pane_node(&snap.state, &float_pane).unwrap()).unwrap();
    assert_eq!(restored.x, original.x);
    assert_eq!(restored.y, original.y);
}

#[test]
fn clamp_sizes_handles_zero_and_negative_input() {
    let clamped = clamp_sizes(&[0.0, -1.0, 2.0], None);
    let total: f64 = clamped.iter().sum();
    assert!((total - 1.0).abs() < 1e-9);
    assert!(clamped[2] > clamped[0]);
    assert!(clamped[2] > clamped[1]);
    // Degenerate all-zero input distributes evenly.
    let even = clamp_sizes(&[0.0, 0.0], None);
    assert!((even[0] - 0.5).abs() < 1e-9);
}

#[test]
fn insertion_index_compares_tab_midpoints() {
    let tabs = vec![
        Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 30.0,
        },
        Rect {
            x: 100.0,
            y: 0.0,
            width: 100.0,
            height: 30.0,
        },
    ];
    assert_eq!(insertion_index(&tabs, 10.0), 0);
    assert_eq!(insertion_index(&tabs, 60.0), 1);
    assert_eq!(insertion_index(&tabs, 160.0), 2);
}

#[test]
fn empty_history_and_focus_op_classification_match_the_public_sequence_contract() {
    assert!(!can_step_back(&EMPTY_HISTORY));
    assert!(!can_step_forward(&EMPTY_HISTORY));
    assert!(is_focus_op(&LayoutOp::FocusPane {
        pane_id: PaneId::new("pane1")
    }));
    assert!(is_focus_op(&LayoutOp::RestoreFocus {
        active_pane_id: PaneId::new("pane1"),
        floats: Vec::new(),
        pane_active_tabs: indexmap::IndexMap::new(),
    }));
    assert!(!is_focus_op(&LayoutOp::SetExpanded { expanded: true }));
}

#[test]
fn settle_merges_empty_leaf_panes_and_reseeds_an_empty_root() {
    let mut minter = IdMinter::default();
    let state = create_initial_state(&mut minter, Some(&factory), DockMode::Push);
    let split_ops = plan_split_pane(&state, &mut minter, None, None).unwrap();
    let mut split_state = state.clone();
    for op in &split_ops {
        split_state = apply_op(&split_state, op).unwrap().state;
    }
    assert_eq!(dock_pane_count(&split_state), 2);
    let settle = plan_settle(&split_state, &mut minter, Some(&factory)).unwrap();
    assert_eq!(settle.len(), 1);
    assert!(matches!(settle[0], LayoutOp::Merge { .. }));
    let mut settled = split_state;
    for op in &settle {
        settled = apply_op(&settled, op).unwrap().state;
    }
    assert_eq!(dock_pane_count(&settled), 1);

    let mut empty_minter = IdMinter::default();
    let empty = create_initial_state(&mut empty_minter, None, DockMode::Push);
    let reseed = plan_settle(&empty, &mut empty_minter, Some(&factory)).unwrap();
    assert_eq!(reseed.len(), 1);
    assert!(matches!(reseed[0], LayoutOp::OpenTab { .. }));
}

struct DelegatingMint(IdMinter);

impl Mint for DelegatingMint {
    fn tab(&mut self) -> TabId {
        self.0.tab()
    }

    fn pane(&mut self) -> PaneId {
        self.0.pane()
    }

    fn float(&mut self) -> PaneId {
        self.0.float()
    }

    fn split(&mut self) -> SplitId {
        self.0.split()
    }
}

#[test]
fn planners_accept_any_mint_implementation() {
    let mut minter = IdMinter::default();
    let state = create_initial_state(&mut minter, Some(&factory), DockMode::Push);
    let pane_id = state.active_pane_id.clone();
    let mut custom = DelegatingMint(IdMinter::new(100));
    let ops = plan_add_tab(&state, &mut custom, &pane_id, Some(&factory)).unwrap();
    let LayoutOp::OpenTab { tab, .. } = &ops[0] else {
        panic!("plan_add_tab must open its seeded tab")
    };
    assert_eq!(tab.id.0, "tab101");
}

#[test]
fn controller_satisfies_the_dock_intents_contract() {
    use crate::units::u128b::adapter::DockIntents;

    let mut controller = controller();
    let pane_id = controller.snapshot().state.active_pane_id.clone();
    let tab_id = {
        let snap = controller.snapshot();
        get_pane_node(&snap.state, &pane_id).unwrap().tabs[0].clone()
    };
    DockIntents::focus_tab(&mut controller, &tab_id).unwrap();
    DockIntents::focus_pane(&mut controller, &pane_id).unwrap();
    DockIntents::split_pane(&mut controller, &pane_id).unwrap();
    assert_eq!(dock_pane_count(&controller.snapshot().state), 2);
}
