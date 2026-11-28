//! Pure geometry for the drag interaction: point tests, dock-zone resolution
//! against a real element rectangle, and tab-strip insertion slots. Kept free
//! of GPUI types so the drop rules can be asserted headlessly; the component
//! layer measures rectangles and calls in.

use super::constraints::{DOCK_EDGE_FRACTION, zone_at};
use crate::units::u128b::types::{DockZone, FloatRect, PaneId};

/// A measured rectangle in viewport coordinates.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Where a drag would land if released now.
#[derive(Clone, PartialEq, Debug)]
pub enum DropTarget {
    /// Into a tab strip at an explicit slot: a reorder or a cross-pane move.
    Strip {
        /// The strip's pane.
        pane_id: PaneId,
        /// The insertion slot.
        index: usize,
    },
    /// Onto a pane body: the centre moves the tab in, an edge splits the pane.
    Zone {
        /// The pane under the pointer.
        pane_id: PaneId,
        /// The dock region.
        zone: DockZone,
    },
}

/// Whether a point is inside a rectangle, edges included.
pub fn contains_point(rect: &Rect, x: f64, y: f64) -> bool {
    x >= rect.x && x <= rect.x + rect.width && y >= rect.y && y <= rect.y + rect.height
}

/// Dock region a point falls in, relative to one pane's rectangle.
pub fn zone_in_rect(rect: &Rect, x: f64, y: f64, edge: Option<f64>) -> DockZone {
    if !(rect.width > 0.0) || !(rect.height > 0.0) {
        return DockZone::Center;
    }
    zone_at(
        (x - rect.x) / rect.width,
        (y - rect.y) / rect.height,
        edge.or(Some(DOCK_EDGE_FRACTION)),
    )
}

/// Slot a tab would take in a strip, by comparing the pointer with each tab's
/// midpoint; from 0 to `tab_rects.len()`.
pub fn insertion_index(tab_rects: &[Rect], x: f64) -> usize {
    let mut index = 0;
    for rect in tab_rects {
        if x < rect.x + rect.width / 2.0 {
            break;
        }
        index += 1;
    }
    index
}

/// What one pane's strip measured, for the room rule.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PaneMeasure {
    /// The pane's box, borders included.
    pub pane: Rect,
    /// The strip's box, inside the borders; its height is what a vertical half
    /// must carry.
    pub strip: Rect,
    /// Width of the chip box, the strip's one shrinking part.
    pub chips_width: f64,
    /// Width of the fill: free space, not a control.
    pub fill_width: f64,
    /// Footprint of the rendered split control (its width plus the strip's
    /// gap) for embedders that hide blocked split controls: a half too narrow
    /// to split hides its own control, so the rule leaves the footprint out of
    /// the fixed part. Leaving it out is also what keeps the reading stable —
    /// the control hiding sheds the same footprint from the strip, and a
    /// reading that counted it would flip with the control's visibility and
    /// re-render forever. `None` or 0 keeps the control in the fixed part, for
    /// embedders that render a blocked control disabled.
    pub split_control_width: Option<f64>,
}

/// Pixel minimums the room rule holds each half to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SplitMinimums {
    /// The divider a split puts between the halves.
    pub divider: f64,
    /// One chip at its minimum: the smallest strip that still names a tab.
    pub chip: f64,
    /// The smallest body under a strip: one secondary text line inside 12px of
    /// the body's own insets.
    pub body: f64,
}

/// The minimums where no computed style can be read, mirroring
/// `dockkit.module.css`: `.splitRow > .divider` takes no layout width (its
/// hairline is painted over the seam); `.tab` is 80px of content plus
/// 10px + 10px of padding (content-box), 100px; 12px above and below one 13px
/// secondary line at 1.6 line-height — the inset a body draws for itself, as
/// `.empty` does — is 45px, held to 48px.
pub const SPLIT_MINIMUMS: SplitMinimums = SplitMinimums {
    divider: 0.0,
    chip: 100.0,
    body: 48.0,
};

/// Whether a pane's two halves after an equal split would each still work.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HalvesFit {
    /// A row split: each half holds the strip's fixed controls and one minimum
    /// chip.
    pub row: bool,
    /// A column split: each half holds the strip and a minimum body.
    pub column: bool,
}

/// The room rule. After an equal split each half must hold what cannot
/// shrink: horizontally the strip's fixed part — its width minus the chip box,
/// the fill, and `split_control_width`, which is the padding, the gaps, and
/// every control a half would still draw — plus one chip at its minimum;
/// vertically the strip plus a minimum body. The borders are what the pane's
/// box exceeds the strip's by. An unmeasured pane (no layout) fits: the rule
/// only blocks on a positive reading.
pub fn halves_fit(measure: &PaneMeasure, minimums: Option<SplitMinimums>) -> HalvesFit {
    let minimums = minimums.unwrap_or(SPLIT_MINIMUMS);
    let pane = measure.pane;
    let strip = measure.strip;
    if !(pane.width > 0.0) || !(pane.height > 0.0) || !(strip.width > 0.0) {
        return HalvesFit {
            row: true,
            column: true,
        };
    }
    let borders = (pane.width - strip.width).max(0.0);
    let fixed = (strip.width
        - measure.chips_width
        - measure.fill_width
        - measure.split_control_width.unwrap_or(0.0))
    .max(0.0);
    let half_width = (pane.width - minimums.divider) / 2.0 - borders;
    let half_height = (pane.height - minimums.divider) / 2.0 - borders;
    HalvesFit {
        row: half_width >= fixed + minimums.chip,
        column: half_height >= strip.height + minimums.body,
    }
}

/// How far a pointer must travel before a press becomes a drag, in pixels.
pub const DRAG_THRESHOLD: f64 = 4.0;

/// Whether either axis moved at least `DRAG_THRESHOLD`.
pub fn passed_threshold(start_x: f64, start_y: f64, x: f64, y: f64) -> bool {
    (x - start_x).abs() >= DRAG_THRESHOLD || (y - start_y).abs() >= DRAG_THRESHOLD
}

/// Split fractions after a divider drag; the two neighbours absorb the whole
/// change.
pub fn divider_sizes(sizes: &[f64], index: usize, delta: f64) -> Vec<f64> {
    let before = sizes.get(index).copied();
    let after = sizes.get(index + 1).copied();
    let (Some(before), Some(after)) = (before, after) else {
        return sizes.to_vec();
    };
    let mut next = sizes.to_vec();
    next[index] = before + delta;
    next[index + 1] = after - delta;
    next
}

/// A width/height pair used as a floating-panel bound.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Size {
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// A floating panel's rectangle after a drag; the size is unchanged.
pub fn moved_rect(rect: &FloatRect, dx: f64, dy: f64) -> FloatRect {
    FloatRect {
        x: rect.x + dx,
        y: rect.y + dy,
        ..*rect
    }
}

/// A floating panel's rectangle after a bottom-right resize; the origin is
/// unchanged.
pub fn resized_rect(rect: &FloatRect, dx: f64, dy: f64, min: Size) -> FloatRect {
    FloatRect {
        width: (rect.width + dx).max(min.width),
        height: (rect.height + dy).max(min.height),
        ..*rect
    }
}

/// The viewport region floating panels stay inside: `[0, width]` horizontally
/// and `[top, height]` vertically, where `top` keeps the header clear of
/// window chrome.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FloatBounds {
    /// Top inset clearing the window chrome.
    pub top: f64,
    /// Viewport width.
    pub width: f64,
    /// Viewport height.
    pub height: f64,
}

/// How far past an edge the resistance lets a dragged panel travel, at most,
/// in pixels.
pub const FLOAT_RESISTANCE: f64 = 120.0;

/// One axis clamped into `[min, max]`; an empty span pins it at `min`.
fn clamp_axis(value: f64, min: f64, max: f64) -> f64 {
    min.max(value.min(max))
}

/// The nearest rectangle that lies inside the bounds, per axis. A panel larger
/// than the bounds on an axis takes the bounds' size on it, so its header
/// controls and resize corner stay reachable.
pub fn legal_float_rect(rect: &FloatRect, bounds: &FloatBounds) -> FloatRect {
    let width = rect.width.min(bounds.width);
    let height = rect.height.min(bounds.height - bounds.top);
    FloatRect {
        x: clamp_axis(rect.x, 0.0, bounds.width - width),
        y: clamp_axis(rect.y, bounds.top, bounds.height - height),
        width,
        height,
    }
}

/// Displacement past an edge for a pointer overflow: slope 1 at the edge,
/// approaching `FLOAT_RESISTANCE`.
fn resist(overflow: f64) -> f64 {
    overflow.signum() * FLOAT_RESISTANCE * overflow.abs() / (FLOAT_RESISTANCE + overflow.abs())
}

/// Where a dragged panel draws when the pointer has taken it past an edge: the
/// legal rectangle plus a resisted share of the overflow on each axis; equal
/// to `desired` while it is legal.
pub fn resisted_rect(desired: &FloatRect, bounds: &FloatBounds) -> FloatRect {
    let legal = legal_float_rect(desired, bounds);
    FloatRect {
        x: legal.x + resist(desired.x - legal.x),
        y: legal.y + resist(desired.y - legal.y),
        ..legal
    }
}

/// The largest displacement `unresisted_rect` inverts; `resist` only
/// approaches `FLOAT_RESISTANCE`.
const MAX_INVERTIBLE: f64 = FLOAT_RESISTANCE * 0.99;

/// Pointer overflow that `resist` maps to a displacement, the displacement
/// capped at `MAX_INVERTIBLE`. A panel drawn further out than that is picked
/// up at the cap, which moves it inward by less than 1.2 px.
fn unresist(displacement: f64) -> f64 {
    let shown = displacement.abs().min(MAX_INVERTIBLE);
    displacement.signum() * FLOAT_RESISTANCE * shown / (FLOAT_RESISTANCE - shown)
}

/// The rectangle a drag must start from so that zero pointer travel draws
/// `drawn`, the inverse of `resisted_rect`: a press on a panel still outside
/// the bounds picks it up where it is.
pub fn unresisted_rect(drawn: &FloatRect, bounds: &FloatBounds) -> FloatRect {
    let legal = legal_float_rect(drawn, bounds);
    FloatRect {
        x: legal.x + unresist(drawn.x - legal.x),
        y: legal.y + unresist(drawn.y - legal.y),
        ..legal
    }
}

/// A resized rectangle whose bottom-right corner stays inside the bounds,
/// never below the minimum size.
pub fn bounded_resize(rect: &FloatRect, bounds: &FloatBounds, min: Size) -> FloatRect {
    FloatRect {
        width: (rect.width).min(bounds.width - rect.x).max(min.width),
        height: (rect.height).min(bounds.height - rect.y).max(min.height),
        ..*rect
    }
}

/// How far the new panel's origin sits above and left of the drop point.
const GRAB_OFFSET: (f64, f64) = (60.0, 14.0);

/// Where a panel should appear when a tab is dropped outside the docked area:
/// a rectangle whose header sits under the drop point.
pub fn float_rect_at(x: f64, y: f64, size: Size) -> FloatRect {
    FloatRect {
        x: (x - GRAB_OFFSET.0).max(0.0),
        y: (y - GRAB_OFFSET.1).max(0.0),
        width: size.width,
        height: size.height,
    }
}
