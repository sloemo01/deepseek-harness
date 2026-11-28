//! Platform-neutral layout geometry: submenu placement, overlay top margins,
//! document zoom choices, bottom-anchored overlay fitting, and outside-pointer
//! hit tests.

/// Gap between the parent card and a side child card, matching `.submenu` in
/// Menu.module.css.
pub const SUBMENU_GAP: f32 = 4.0;
/// Layout-viewport inset shared with every portalled Menu card.
pub const SUBMENU_MARGIN: f32 = 12.0;

/// An axis-aligned rectangle in client/viewport coordinates (DOMRect-shaped).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClientRect {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

/// Report whether neither side of the parent card can hold the child card.
///
/// The native shell places the side card and flips it; this decision only
/// selects the page layout (`menu-submenu-position.ts`). True when the child
/// must replace the parent page.
pub fn submenu_needs_page(parent: ClientRect, width: f32, viewport_width: f32) -> bool {
    let right = parent.right + SUBMENU_GAP + width <= viewport_width - SUBMENU_MARGIN;
    let left = parent.left - SUBMENU_GAP - width >= SUBMENU_MARGIN;
    !right && !left
}

/// The desktop frame's reserved top strip clearance, as the shell publishes
/// it (`--dsh-frame-top-clearance`); `None` mirrors an unparsable/absent value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameClearance {
    pub clearance: Option<f32>,
    pub fullscreen: bool,
}

/// Resolve the top margin an overlay keeps from the viewport edge
/// (`overlay-top-margin.ts`).
///
/// * `min` — the overlay's own viewport margin in px, used as the floor.
/// * `anchor` — the overlay's anchor rect in viewport coordinates. While the
///   anchor's top edge is inside the viewport, the margin never exceeds
///   `anchor.bottom + gap`, so an overlay opened from a control inside the top
///   strip stays next to it.
/// * `gap` — the distance the overlay keeps below `anchor`.
///
/// Returns the frame clearance plus 20px (0 + 20px in fullscreen), capped by a
/// visible `anchor`, but never below `min`.
pub fn overlay_top_margin(
    min: f32,
    anchor: Option<ClientRect>,
    gap: f32,
    frame: FrameClearance,
) -> f32 {
    let clearance = match frame.clearance {
        Some(clearance) => clearance,
        None => return min,
    };
    let cap = match anchor {
        Some(anchor) if anchor.top >= 0.0 => anchor.bottom + gap,
        _ => f32::INFINITY,
    };
    min.max(((if frame.fullscreen { 0.0 } else { clearance }) + 20.0).min(cap))
}

/// Fixed scale limits, incremental step, and menu choices (`document-zoom.ts`).
pub mod document_zoom {
    pub const MINIMUM: f32 = 0.25;
    pub const MAXIMUM: f32 = 4.0;
    pub const STEP: f32 = 0.25;
    pub const PRESETS: [f32; 5] = [0.25, 0.5, 1.0, 1.5, 2.0];
}

/// Localized labels supplied by the document renderer (`DocumentZoomLabels`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentZoomLabels<F>
where
    F: Fn(u32) -> String,
{
    pub controls: String,
    pub menu: String,
    pub out: String,
    pub into: String,
    /// Render the current zoom as localized text, given the percent value.
    pub value: F,
}

/// Safe distance kept between a bottom-anchored overlay and the viewport top
/// edge (mirrors the Menu portal margin) — `MARGIN` in `useAnchoredMaxHeight`.
pub const ANCHORED_OVERLAY_MARGIN: f32 = 12.0;

/// Clamp a bottom-anchored overlay's max-height to the viewport, the pure
/// arithmetic of `useAnchoredMaxHeight`'s `fit`:
/// `min(cap, max(0, bottom_edge - overlay_top_margin(margin)))`.
///
/// * `cap` — design max-height in px (the clamp never exceeds it).
/// * `bottom_edge` — the element's bottom edge in viewport coordinates.
/// * `margin` — viewport top margin floor in px; callers under fixed chrome
///   raise it past their chrome's height.
pub fn anchored_max_height(cap: f32, bottom_edge: f32, margin: f32, frame: FrameClearance) -> f32 {
    let top = overlay_top_margin(margin, None, 0.0, frame);
    cap.min((bottom_edge - top).max(0.0))
}

/// Outside-pointer hit test of `useDismissOnOutsidePointer`: a pointerdown at
/// `point` closes the popover unless it lands inside the root or the portaled
/// surface. Containment uses closed rectangle edges, matching DOM `contains`.
pub fn pointer_inside(rect: ClientRect, x: f32, y: f32) -> bool {
    x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom
}

/// Whether the pointerdown dismisses the surface: outside both rectangles.
pub fn dismisses_on_outside_pointer(
    root: Option<ClientRect>,
    portal: Option<ClientRect>,
    x: f32,
    y: f32,
) -> bool {
    let inside_root = root.is_some_and(|rect| pointer_inside(rect, x, y));
    let inside_portal = portal.is_some_and(|rect| pointer_inside(rect, x, y));
    !inside_root && !inside_portal
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: FrameClearance = FrameClearance {
        clearance: Some(28.0),
        fullscreen: false,
    };

    #[test]
    fn submenu_pages_only_when_neither_side_fits() {
        let parent = ClientRect {
            left: 100.0,
            right: 300.0,
            top: 0.0,
            bottom: 100.0,
        };
        // Right fits: 300+4+200 <= 800-12.
        assert!(!submenu_needs_page(parent, 200.0, 800.0));
        // Neither fits in a narrow viewport.
        assert!(submenu_needs_page(parent, 700.0, 800.0));
        // Only the left fits.
        let edge = ClientRect {
            left: 320.0,
            right: 620.0,
            ..parent
        };
        assert!(!submenu_needs_page(edge, 300.0, 800.0));
    }

    #[test]
    fn overlay_margin_uses_clearance_plus_20_floored_at_min() {
        assert_eq!(overlay_top_margin(12.0, None, 0.0, FRAME), 48.0);
        assert_eq!(overlay_top_margin(60.0, None, 0.0, FRAME), 60.0);
        // Fullscreen drops the clearance.
        assert_eq!(
            overlay_top_margin(
                12.0,
                None,
                0.0,
                FrameClearance {
                    clearance: Some(28.0),
                    fullscreen: true
                }
            ),
            20.0
        );
        // Absent clearance keeps the floor.
        assert_eq!(
            overlay_top_margin(
                12.0,
                None,
                0.0,
                FrameClearance {
                    clearance: None,
                    fullscreen: false
                }
            ),
            12.0
        );
    }

    #[test]
    fn overlay_margin_caps_at_a_visible_anchor_bottom_plus_gap() {
        let anchor = ClientRect {
            left: 0.0,
            right: 10.0,
            top: 4.0,
            bottom: 30.0,
        };
        assert_eq!(overlay_top_margin(12.0, Some(anchor), 4.0, FRAME), 34.0);
        // An anchor above the viewport does not cap.
        let hidden = ClientRect {
            top: -20.0,
            ..anchor
        };
        assert_eq!(overlay_top_margin(12.0, Some(hidden), 4.0, FRAME), 48.0);
    }

    #[test]
    fn anchored_max_height_clamps_to_the_remaining_viewport_space() {
        assert_eq!(anchored_max_height(300.0, 400.0, 12.0, FRAME), 300.0);
        assert_eq!(anchored_max_height(300.0, 200.0, 12.0, FRAME), 152.0);
        assert_eq!(anchored_max_height(300.0, 20.0, 12.0, FRAME), 0.0);
    }

    #[test]
    fn outside_pointer_dismissal_respects_root_and_portal() {
        let root = ClientRect {
            left: 0.0,
            right: 100.0,
            top: 0.0,
            bottom: 100.0,
        };
        let portal = ClientRect {
            left: 200.0,
            right: 300.0,
            top: 200.0,
            bottom: 300.0,
        };
        assert!(!dismisses_on_outside_pointer(
            Some(root),
            Some(portal),
            50.0,
            50.0
        ));
        assert!(!dismisses_on_outside_pointer(
            Some(root),
            Some(portal),
            250.0,
            250.0
        ));
        assert!(dismisses_on_outside_pointer(
            Some(root),
            Some(portal),
            150.0,
            150.0
        ));
        assert!(dismisses_on_outside_pointer(Some(root), None, 250.0, 250.0));
    }
}
