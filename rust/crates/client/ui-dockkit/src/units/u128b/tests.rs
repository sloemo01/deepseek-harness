//! Behavior tests for the contract/measurement/pointer layer, mirroring the
//! TypeScript package's DOM-side oracles where a native measured-node tree can
//! express them.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;

use super::*;
use crate::units::u128c::geometry::{HalvesFit, Rect};

fn rect(width: f64, height: f64) -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width,
        height,
    }
}

/// A pane node with the strip parts measurement reads; `width` is the pane's,
/// `fixed` the strip's non-chip non-fill width.
fn pane(id: &str, width: f64, fixed: f64) -> MeasureNode {
    let strip_width = width - 2.0;
    let chips = MeasureNode::new(rect(60.0, 34.0)).with_attr("dockkit-strip-tabs", id);
    let fill = MeasureNode::new(rect((strip_width - 60.0 - fixed).max(0.0), 34.0))
        .with_attr("dockkit-strip-fill", "");
    let strip = MeasureNode::new(rect(strip_width, 36.0))
        .with_attr("dockkit-strip", id)
        .with_child(chips)
        .with_child(fill);
    MeasureNode::new(rect(width, 600.0))
        .with_attr("dockkit-pane", id)
        .with_child(strip)
}

fn chip(style: MeasuredStyle) -> MeasureNode {
    MeasureNode {
        rect: rect(80.0, 28.0),
        style,
        attributes: IndexMap::from([("dockkit-tab".to_string(), "t".to_string())]),
        children: Vec::new(),
    }
}

fn root(children: Vec<MeasureNode>) -> MeasureNode {
    MeasureNode {
        rect: NO_RECT,
        style: MeasuredStyle::default(),
        attributes: IndexMap::new(),
        children,
    }
}

#[test]
fn pane_elements_are_document_ordered_and_unlaid_panes_fit() {
    let wide = pane("wide", 520.0, 104.0);
    let bare = MeasureNode::new(NO_RECT).with_attr("dockkit-pane", "bare");
    let root = root(vec![wide, bare]);
    let ids: Vec<String> = pane_elements(&root)
        .into_iter()
        .map(|(id, _)| id.to_string())
        .collect();
    assert_eq!(ids, vec!["wide", "bare"]);
    let fits = measure_pane_fits(&root, false);
    assert_eq!(
        fits.get(&PaneId::new("wide")),
        Some(&HalvesFit {
            row: true,
            column: true
        })
    );
    assert_eq!(
        fits.get(&PaneId::new("bare")),
        Some(&HalvesFit {
            row: true,
            column: true
        })
    );
}

#[test]
fn chip_minimum_reads_box_sizing_and_padding_like_the_dom_rule() {
    let narrow = pane("p", 308.0, 104.0);
    let root_without_chip = root(vec![narrow.clone()]);
    assert!(!measure_pane_fits(&root_without_chip, false)[&PaneId::new("p")].row);

    let style = MeasuredStyle {
        min_width: "44px".to_string(),
        padding_left: "4px".to_string(),
        padding_right: "4px".to_string(),
        box_sizing: "content-box".to_string(),
        ..MeasuredStyle::default()
    };
    let mut with_chip = narrow;
    let strip = &mut with_chip.children[0];
    let chips = &mut strip.children[0];
    chips.children.push(chip(style));
    let content_root = root(vec![with_chip.clone()]);
    assert!(!measure_pane_fits(&content_root, false)[&PaneId::new("p")].row);

    with_chip.children[0].children[0].children[0]
        .style
        .box_sizing = "border-box".to_string();
    let border_root = root(vec![with_chip.clone()]);
    assert!(measure_pane_fits(&border_root, false)[&PaneId::new("p")].row);

    with_chip.children[0].children[0].children[0]
        .style
        .min_width = "0px".to_string();
    let zero_root = root(vec![with_chip]);
    assert!(!measure_pane_fits(&zero_root, false)[&PaneId::new("p")].row);
}

#[test]
fn divider_thickness_is_read_only_from_a_laid_divider() {
    let measured = pane("p", 416.0, 104.0);
    let root_without_divider = root(vec![measured.clone()]);
    assert!(measure_pane_fits(&root_without_divider, false)[&PaneId::new("p")].row);

    let divider = MeasureNode::new(rect(8.0, 600.0)).with_attr("dockkit-divider", "s:0");
    let root_with_divider = root(vec![measured.clone(), divider]);
    assert!(!measure_pane_fits(&root_with_divider, false)[&PaneId::new("p")].row);

    let unlaid = MeasureNode::new(NO_RECT).with_attr("dockkit-divider", "s:0");
    let root_unlaid = root(vec![measured, unlaid]);
    assert!(measure_pane_fits(&root_unlaid, false)[&PaneId::new("p")].row);
}

#[test]
fn fit_of_defaults_to_fit_and_same_fits_compares_key_sets() {
    let blocked = HalvesFit {
        row: false,
        column: true,
    };
    let fits = IndexMap::from([(PaneId::new("p"), blocked)]);
    assert_eq!(fit_of(&fits, &PaneId::new("p")), blocked);
    assert_eq!(fit_of(&fits, &PaneId::new("q")), UNMEASURED);

    let same = IndexMap::from([(PaneId::new("p"), blocked)]);
    let different_key = IndexMap::from([(PaneId::new("q"), blocked)]);
    let different_fit = IndexMap::from([(
        PaneId::new("p"),
        HalvesFit {
            row: true,
            column: true,
        },
    )]);
    assert!(same_fits(&fits, &same));
    assert!(!same_fits(&fits, &different_key));
    assert!(!same_fits(&fits, &different_fit));
}

#[test]
fn px_uses_javascript_parse_float_prefix_semantics() {
    assert_eq!(px("10px"), 10.0);
    assert_eq!(px("  -2.5px"), -2.5);
    assert_eq!(px(".5rem"), 0.5);
    assert_eq!(px("1e2px"), 100.0);
    assert_eq!(px("1e"), 1.0);
    assert_eq!(px("abc"), 0.0);
    assert_eq!(px(""), 0.0);
}

#[derive(Clone, Default)]
struct Target {
    captures: Rc<RefCell<Vec<PointerId>>>,
    marker: Rc<RefCell<Option<PointerId>>>,
}

impl PointerCaptureTarget for Target {
    fn capture_pointer(&mut self, pointer_id: PointerId) {
        self.captures.borrow_mut().push(pointer_id);
    }

    fn dockkit_pointer(&self) -> Option<PointerId> {
        *self.marker.borrow()
    }

    fn set_dockkit_pointer(&mut self, pointer_id: Option<PointerId>) {
        *self.marker.borrow_mut() = pointer_id;
    }
}

#[test]
fn gesture_owner_filters_pointer_ids_and_resets_before_up() {
    let events: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
    let reset_events = Rc::clone(&events);
    let mut owner = GestureOwner::new(move || reset_events.borrow_mut().push("reset"));
    let target_state = Target::default();
    let captures = Rc::clone(&target_state.captures);
    let marker = Rc::clone(&target_state.marker);
    let target: SharedCaptureTarget = Rc::new(RefCell::new(target_state));
    let move_events = Rc::clone(&events);
    let up_events = Rc::clone(&events);
    owner.begin(
        Rc::clone(&target),
        7,
        GestureFollowers::new(
            move |_| move_events.borrow_mut().push("move"),
            move |_| up_events.borrow_mut().push("up"),
        ),
    );

    assert!(!owner.pointer_move(&PointerEventData::at(2, 10.0, 10.0)));
    assert!(owner.pointer_move(&PointerEventData::at(7, 20.0, 10.0)));
    assert!(!owner.pointer_up(&PointerEventData::at(2, 20.0, 10.0)));
    assert!(owner.pointer_up(&PointerEventData::at(7, 20.0, 10.0)));
    assert_eq!(*events.borrow(), vec!["move", "reset", "up"]);
    assert!(!owner.is_active());
    assert_eq!(*captures.borrow(), vec![7]);
    assert_eq!(*marker.borrow(), None);
}

#[test]
fn a_new_press_supersedes_and_stop_does_not_reset() {
    let resets = Rc::new(RefCell::new(0usize));
    let reset_count = Rc::clone(&resets);
    let mut owner = GestureOwner::new(move || *reset_count.borrow_mut() += 1);
    let target_one: SharedCaptureTarget = Rc::new(RefCell::new(Target::default()));
    let target_two: SharedCaptureTarget = Rc::new(RefCell::new(Target::default()));
    let followers = GestureFollowers::new(|_| {}, |_| {});
    owner.begin(target_one, 1, followers.clone());
    owner.begin(target_two, 2, followers);
    assert_eq!(*resets.borrow(), 1);
    assert_eq!(owner.active_pointer(), Some(2));
    assert!(owner.stop());
    assert_eq!(*resets.borrow(), 1);
}

#[test]
fn labels_answer_every_drop_zone() {
    let zones = DropZoneLabels {
        center: "Move here".to_string(),
        top: "Split above".to_string(),
        right: "Split right".to_string(),
        bottom: "Split below".to_string(),
        left: "Split left".to_string(),
    };
    assert_eq!(zones.get(DockZone::Center), "Move here");
    assert_eq!(zones.get(DockZone::Top), "Split above");
    assert_eq!(zones.get(DockZone::Right), "Split right");
    assert_eq!(zones.get(DockZone::Bottom), "Split below");
    assert_eq!(zones.get(DockZone::Left), "Split left");
}

#[test]
fn stylesheet_constants_match_the_source_sheet_metrics() {
    use super::stylesheet::*;
    assert_eq!(DOCKKIT_MODULE_CSS.len(), 24_312);
    assert!(DOCKKIT_MODULE_CSS.contains(".tabStrip"));
    assert!(DOCKKIT_MODULE_CSS.contains("height: 28px;"));
    assert!(DOCKKIT_MODULE_CSS.contains("width: 40%;"));
    assert_eq!(STRIP_ROW_HEIGHT, 38.0);
    assert_eq!(TAB_MINIMUM_FOOTPRINT, 100.0);
    assert_eq!(MENU_LAYER, FLOAT_LAYER + 10.0);
    assert_eq!(DROP_EDGE_REGION_FRACTION, 0.40);
}
