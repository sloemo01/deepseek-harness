//! Pure geometry and arithmetic behind the hover-card and capped-row primitives.
//!
//! The browser implementation reads CSS custom properties and DOM rectangles. GPUI
//! cannot observe either at projection time, so callers supply the same inputs as
//! plain values and these functions apply the original arithmetic exactly.

/// Preview opacity transition and retained lifetime during dismissal.
pub const PREVIEW_FADE_MS: u64 = 100;
/// Hover-card preview height cap (`PREVIEW_MAX_HEIGHT`).
pub const PREVIEW_MAX_HEIGHT: f32 = 420.0;
/// Horizontal inset inside the width anchor (`PREVIEW_INSET`).
pub const PREVIEW_INSET: f32 = 24.0;
/// Natural inline media-preview width (`INLINE_PREVIEW_WIDTH`).
pub const INLINE_PREVIEW_WIDTH: f32 = 300.0;
/// Visual gap retained between anchor and card.
pub const ANCHOR_GAP: f32 = 8.0;
/// Minimum distance to every viewport edge.
pub const VIEWPORT_MARGIN: f32 = 8.0;
/// Pointer grace across an anchor-to-popup gap.
pub const POINTER_GRACE_MS: u64 = 200;
/// Copy feedback lifetime.
pub const COPY_FEEDBACK_MS: u64 = 1000;

/// The head/tail split metrics for a capped list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadTailCap {
    /// Rows beyond the cap (`len - max_lines`); negative when nothing is hidden.
    pub hidden: isize,
    /// Whether the list is over the cap and not expanded.
    pub capped: bool,
    /// Head-slice row count: `ceil(max_lines / 2)`.
    pub head_lines: usize,
    /// Tail-slice row count: the remainder after the head.
    pub tail_lines: usize,
}

/// Compute the head/tail cap exactly as `head-tail-cap.ts` does.
pub fn head_tail_cap(total: usize, max_lines: usize, expanded: bool) -> HeadTailCap {
    let hidden = total as isize - max_lines as isize;
    let head_lines = max_lines.div_ceil(2);
    HeadTailCap {
        hidden,
        capped: hidden > 0 && !expanded,
        head_lines,
        tail_lines: max_lines - head_lines,
    }
}

/// A viewport-coordinate rectangle. Fields match `DOMRect` rather than GPUI's origin/size pair.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(self) -> f32 {
        self.right - self.left
    }

    pub fn height(self) -> f32 {
        self.bottom - self.top
    }
}

/// Window dimensions in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

/// Frame chrome inputs backing `--dsh-frame-top-clearance` and `data-fullscreen`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameInsets {
    /// Reserved custom-titlebar strip in a non-fullscreen window.
    pub top_clearance: f32,
    pub fullscreen: bool,
}

/// Resolve the top margin an overlay keeps from the viewport edge.
///
/// This is the DOM helper with its two environment reads (`--dsh-frame-top-clearance`
/// and `data-fullscreen`) made explicit. Missing/invalid CSS clearance maps to
/// `None` and therefore to `min`.
pub fn overlay_top_margin(
    min: f32,
    anchor: Option<Rect>,
    gap: f32,
    frame_clearance: Option<f32>,
    fullscreen: bool,
) -> f32 {
    let Some(clearance) = frame_clearance else {
        return min;
    };
    let cap = anchor
        .filter(|anchor| anchor.top >= 0.0)
        .map_or(f32::INFINITY, |anchor| anchor.bottom + gap);
    min.max((if fullscreen { 0.0 } else { clearance } + 20.0).min(cap))
}

/// Pointer-area bridge that keeps an inline card hoverable across its visual gap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bridge {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

/// Fixed-position box computed for a non-compact hover card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoverCardPosition {
    pub left: f32,
    pub top: f32,
    pub width: Option<f32>,
    pub max_width: Option<f32>,
    pub max_height: f32,
    pub bridge: Option<Bridge>,
}

/// Place a `preview` hover card using the browser implementation's arithmetic.
///
/// `card_height` is the current laid-out height. `width_anchor` defaults to the
/// anchor in the TypeScript code and remains optional here for the same reason.
pub fn preview_position(
    anchor: Rect,
    width_anchor: Option<Rect>,
    card_height: f32,
    viewport: Viewport,
    frame_clearance: Option<f32>,
    fullscreen: bool,
) -> HoverCardPosition {
    let bounds = width_anchor.unwrap_or(anchor);
    let width = (bounds.width() - PREVIEW_INSET * 2.0)
        .min(viewport.width - VIEWPORT_MARGIN * 2.0)
        .max(0.0);
    let top_margin = overlay_top_margin(
        VIEWPORT_MARGIN,
        Some(anchor),
        ANCHOR_GAP,
        frame_clearance,
        fullscreen,
    );
    let below_top = top_margin.max(anchor.bottom + ANCHOR_GAP);
    let above = (anchor.top - ANCHOR_GAP - top_margin).max(0.0);
    let below = (viewport.height - below_top - VIEWPORT_MARGIN).max(0.0);
    let on_top = above >= PREVIEW_MAX_HEIGHT.min(below);
    let max_height = PREVIEW_MAX_HEIGHT.min(if on_top { above } else { below });
    HoverCardPosition {
        left: VIEWPORT_MARGIN
            .max((bounds.left + PREVIEW_INSET).min(viewport.width - width - VIEWPORT_MARGIN)),
        top: if on_top {
            top_margin.max(anchor.top - card_height.min(max_height) - ANCHOR_GAP)
        } else {
            below_top
        },
        width: Some(width),
        max_width: None,
        max_height,
        bridge: None,
    }
}

/// Place an inline media preview using the browser implementation's arithmetic.
pub fn inline_position(
    anchor: Rect,
    card_height: f32,
    card_scroll_height: f32,
    card_natural_width: f32,
    fit_content: bool,
    viewport: Viewport,
    frame_clearance: Option<f32>,
    fullscreen: bool,
) -> HoverCardPosition {
    let height = card_height.max(card_scroll_height);
    let max_width = INLINE_PREVIEW_WIDTH
        .min(viewport.width - VIEWPORT_MARGIN * 2.0)
        .max(0.0);
    let width = if fit_content {
        card_natural_width.min(max_width)
    } else {
        max_width
    };
    let top_margin = overlay_top_margin(
        VIEWPORT_MARGIN,
        Some(anchor),
        ANCHOR_GAP,
        frame_clearance,
        fullscreen,
    );
    let below_top = top_margin.max(anchor.bottom + ANCHOR_GAP);
    let above = (anchor.top - ANCHOR_GAP - top_margin).max(0.0);
    let below = (viewport.height - below_top - VIEWPORT_MARGIN).max(0.0);
    let on_top = height > below && above > below;
    let max_height = if on_top { above } else { below };
    let left = VIEWPORT_MARGIN.max(anchor.left.min(viewport.width - width - VIEWPORT_MARGIN));
    let top = if on_top {
        anchor.top - ANCHOR_GAP - height.min(max_height)
    } else {
        below_top
    };
    let bridge_top = if on_top {
        top + height.min(max_height)
    } else {
        anchor.bottom
    };
    let bridge_left = anchor.left.min(left);
    HoverCardPosition {
        left,
        top,
        width: (!fit_content).then_some(width),
        max_width: Some(max_width),
        max_height,
        bridge: Some(Bridge {
            left: bridge_left,
            top: bridge_top,
            width: anchor.right.max(left + width) - bridge_left,
            height: (if on_top { anchor.top } else { top } - bridge_top).max(0.0),
        }),
    }
}

/// A compact card position, approximating the CSS anchor-position fallback list.
///
/// CSS anchor positioning is a browser layout primitive with no GPUI equivalent.
/// This function evaluates the documented candidates in the same order: right of
/// the anchor, left of it, below, above, then pinned inside the viewport's lower
/// end corner. Coordinates are top-left based.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompactPosition {
    pub left: f32,
    pub top: f32,
    pub side: CompactSide,
}

/// Winning compact-card side/fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactSide {
    End,
    Start,
    EndLow,
    StartLow,
    Below,
    Above,
    Held,
}

pub fn compact_position(
    anchor: Rect,
    card_width: f32,
    card_height: f32,
    viewport: Viewport,
) -> CompactPosition {
    let margin = VIEWPORT_MARGIN;
    let viewport_right = viewport.width - margin;
    let viewport_bottom = viewport.height - margin;
    let fits_horizontal = |left: f32| left >= margin && left + card_width <= viewport_right;
    let fits_vertical = |top: f32| top >= margin && top + card_height <= viewport_bottom;

    // Primary `inline-end span-block-end`: end edge, with the card's top at the anchor top.
    let end_left = anchor.right + ANCHOR_GAP;
    if fits_horizontal(end_left) && fits_vertical(anchor.top) {
        return CompactPosition {
            left: end_left,
            top: anchor.top,
            side: CompactSide::End,
        };
    }

    // `flip-inline`: start edge, retaining the same vertical alignment.
    let start_left = anchor.left - ANCHOR_GAP - card_width;
    if fits_horizontal(start_left) && fits_vertical(anchor.top) {
        return CompactPosition {
            left: start_left,
            top: anchor.top,
            side: CompactSide::Start,
        };
    }

    // `--dsh-hover-card-low` and its inline flip: remain beside the anchor but align
    // the card's bottom with the viewport margin rather than the anchor top.
    let low_top = viewport_bottom - card_height;
    if low_top >= margin {
        if fits_horizontal(end_left) {
            return CompactPosition {
                left: end_left,
                top: low_top,
                side: CompactSide::EndLow,
            };
        }
        if fits_horizontal(start_left) {
            return CompactPosition {
                left: start_left,
                top: low_top,
                side: CompactSide::StartLow,
            };
        }
    }

    // `--dsh-hover-card-below`, then `--dsh-hover-card-above`: use the anchor's start
    // edge and do not cover the anchor. These candidates are attempted only when both
    // dimensions fit the inset viewport.
    if fits_horizontal(anchor.left) {
        let below_top = anchor.bottom + ANCHOR_GAP;
        if fits_vertical(below_top) {
            return CompactPosition {
                left: anchor.left,
                top: below_top,
                side: CompactSide::Below,
            };
        }
        let above_top = anchor.top - ANCHOR_GAP - card_height;
        if fits_vertical(above_top) {
            return CompactPosition {
                left: anchor.left,
                top: above_top,
                side: CompactSide::Above,
            };
        }
    }

    // `--dsh-hover-card-held`: hold the viewport's bottom and end margins. Values are
    // floored at the opposite margin for windows smaller than the card.
    CompactPosition {
        left: (viewport_right - card_width).max(margin),
        top: (viewport_bottom - card_height).max(margin),
        side: CompactSide::Held,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_tail_cap_matches_web_arithmetic() {
        assert_eq!(
            head_tail_cap(20, 16, false),
            HeadTailCap {
                hidden: 4,
                capped: true,
                head_lines: 8,
                tail_lines: 8,
            }
        );
        assert_eq!(
            head_tail_cap(20, 15, true),
            HeadTailCap {
                hidden: 5,
                capped: false,
                head_lines: 8,
                tail_lines: 7,
            }
        );
    }

    #[test]
    fn overlay_margin_is_capped_by_visible_anchor_but_not_below_floor() {
        let anchor = Rect::new(0.0, 2.0, 20.0, 12.0);
        assert_eq!(
            overlay_top_margin(8.0, Some(anchor), 8.0, Some(40.0), false),
            20.0
        );
        assert_eq!(
            overlay_top_margin(28.0, Some(anchor), 8.0, Some(40.0), false),
            28.0
        );
        assert_eq!(overlay_top_margin(8.0, None, 8.0, Some(40.0), false), 60.0);
        assert_eq!(overlay_top_margin(8.0, None, 8.0, Some(40.0), true), 20.0);
        assert_eq!(overlay_top_margin(8.0, None, 8.0, None, false), 8.0);
    }

    #[test]
    fn inline_position_uses_above_only_when_strictly_better() {
        let viewport = Viewport {
            width: 500.0,
            height: 300.0,
        };
        let anchor = Rect::new(100.0, 150.0, 150.0, 160.0);
        let pos = inline_position(
            anchor,
            100.0,
            120.0,
            180.0,
            false,
            viewport,
            Some(0.0),
            false,
        );
        assert_eq!(pos.top, 168.0);
        assert_eq!(pos.width, Some(300.0));
        assert_eq!(pos.max_width, Some(300.0));
        assert_eq!(pos.bridge.unwrap().top, 160.0);
    }

    #[test]
    fn compact_fallback_order_prefers_end_start_below_above_held() {
        let viewport = Viewport {
            width: 400.0,
            height: 300.0,
        };
        assert_eq!(
            compact_position(Rect::new(10.0, 20.0, 100.0, 40.0), 100.0, 80.0, viewport).side,
            CompactSide::End
        );
        assert_eq!(
            compact_position(Rect::new(300.0, 20.0, 390.0, 40.0), 100.0, 80.0, viewport).side,
            CompactSide::Start
        );
        let low = compact_position(Rect::new(10.0, 230.0, 100.0, 250.0), 100.0, 100.0, viewport);
        assert_eq!(low.side, CompactSide::EndLow);
        assert_eq!(low.top, 192.0);
        assert_eq!(
            compact_position(
                Rect::new(300.0, 230.0, 390.0, 250.0),
                100.0,
                100.0,
                viewport
            )
            .side,
            CompactSide::StartLow
        );
        assert_eq!(
            compact_position(Rect::new(141.0, 30.0, 150.0, 50.0), 244.0, 100.0, viewport).side,
            CompactSide::Below
        );
        assert_eq!(
            compact_position(
                Rect::new(141.0, 200.0, 150.0, 220.0),
                244.0,
                100.0,
                viewport
            )
            .side,
            CompactSide::Above
        );
    }
}
