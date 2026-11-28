//! Window drag-region composition rule, ported from the browser shell contract.
//!
//! Regions are evaluated in document/composition order: the last box containing a
//! point decides whether that point drags the window. Coordinates are viewport CSS
//! pixels in the source contract and native logical pixels in the GPUI adaptation;
//! both are the unscaled coordinate space in which the boxes are collected.

use dsh_ui_prelude::serde::{Deserialize, Serialize};

/// The attribute a chrome row puts on the element that owns its window drag.
pub const DRAG_MARK: &str = "data-window-drag";

/// The attribute the shell pulses to force a drag-rectangle recollection.
pub const RECALL_MARK: &str = "data-window-drag-recall";

/// Attribute for a viewport or subtree that explicitly subtracts its box.
pub const DRAG_EXCLUDE_MARK: &str = "data-window-drag-exclude";

/// Attribute for a scope whose interactive controls subtract their own boxes.
pub const DRAG_CONTROLS_MARK: &str = "data-window-drag-controls";

/// Selector used to enumerate marked chrome rows.
pub const ROW_SELECTOR: &str = "[data-window-drag]";

/// Interactive elements subtract themselves inside marked drag rows or controls scopes.
pub const INTERACTIVE_SELECTOR: &str = "button, a, input, select, textarea, summary, [contenteditable='true'], [tabindex], [role='dialog'], [role='alertdialog'], [role='menu'], [role='listbox'], [role='tooltip'], [role='button'], [role='link'], [role='tab'], [role='menuitem'], [role='menuitemcheckbox'], [role='menuitemradio'], [role='option'], [role='checkbox'], [role='radio'], [role='switch'], [role='slider'], [role='combobox'], [role='textbox']";

/// One collected app-region box, in composition order.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_ui_prelude::serde")]
pub struct RegionRect {
    /// Left edge in viewport pixels.
    pub x: f64,
    /// Top edge in viewport pixels.
    pub y: f64,
    /// Box width in pixels.
    pub width: f64,
    /// Box height in pixels.
    pub height: f64,
    /// Whether this box declares drag (`true`) or no-drag (`false`).
    pub draggable: bool,
}

impl RegionRect {
    pub fn new(x: f64, y: f64, width: f64, height: f64, draggable: bool) -> Self {
        Self {
            x,
            y,
            width,
            height,
            draggable,
        }
    }
}

/// Whether a box contains a viewport point. Edges are half-open.
pub fn contains_point(rect: &RegionRect, x: f64, y: f64) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

/// Decide whether the window would drag when pressed at a point.
pub fn is_draggable_at(regions: &[RegionRect], x: f64, y: f64) -> bool {
    let mut draggable = false;
    for region in regions {
        if contains_point(region, x, y) {
            draggable = region.draggable;
        }
    }
    draggable
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_at(x: f64, y: f64, width: f64, height: f64, draggable: bool) -> RegionRect {
        RegionRect::new(x, y, width, height, draggable)
    }

    #[test]
    fn composition_uses_half_open_edges_and_document_order() {
        let band = [box_at(0., 0., 100., 52., true)];
        assert!(is_draggable_at(&band, 0., 0.));
        assert!(is_draggable_at(&band, 99., 51.));
        assert!(!is_draggable_at(&band, 100., 51.));
        assert!(!is_draggable_at(&band, 99., 52.));
        assert!(!is_draggable_at(&band, 50., 80.));
        assert!(!is_draggable_at(&[], 50., 20.));

        let wide = box_at(0., 0., 100., 52., true);
        let small = box_at(20., 10., 28., 28., false);
        assert!(!is_draggable_at(&[wide, small], 34., 24.));
        assert!(is_draggable_at(&[small, wide], 34., 24.));
        assert!(is_draggable_at(&[wide, small], 4., 24.));
        assert!(is_draggable_at(
            &[wide, small, box_at(20., 10., 28., 28., true)],
            34.,
            24.
        ));
        assert!(!contains_point(&box_at(0., 0., 10., 10., true), 10., 5.));
        assert!(contains_point(
            &box_at(0., 0., 10., 10., true),
            9.999,
            9.999
        ));
    }

    #[test]
    fn the_interactive_selector_is_the_flat_css_contract() {
        for part in [
            "button",
            "a",
            "[role='tab']",
            "[tabindex]",
            "[contenteditable='true']",
        ] {
            assert!(INTERACTIVE_SELECTOR.split(", ").any(|item| item == part));
        }
        assert!(!INTERACTIVE_SELECTOR.contains(":is("));
    }
}
