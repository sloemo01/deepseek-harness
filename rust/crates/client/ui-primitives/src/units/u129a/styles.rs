//! Native geometry and color contracts for the stylesheet-only parts of this unit.
//!
//! `Menu.module.css` and `JsonTree.module.css` do not exist as runtime CSS in the
//! native rewrite. These values are their executable representation: every size,
//! z-order, token binding, fallback order, and row metric needed by the Rust owners
//! of the corresponding components.

use dsh_ui_prelude::gpui::{BoxShadow, Rgba, point, px};

use super::geometry::{Rect, Viewport};

/// Shared menu geometry transcribed from `Menu.module.css`.
pub mod menu {
    use super::{Rect, Viewport};

    pub const CARD_PADDING: f32 = 4.0;
    pub const CARD_Z_INDEX: u32 = 100;
    pub const PORTAL_Z_INDEX: u32 = 1100;
    pub const SUBMENU_Z_INDEX: u32 = 1101;
    pub const VIEWPORT_MARGIN: f32 = 12.0;
    pub const ANCHOR_GAP: f32 = 4.0;
    pub const MIN_WIDTH: f32 = 144.0;
    pub const SEARCH_MIN_WIDTH: f32 = 216.0;
    pub const COMPACT_MIN_WIDTH: f32 = 156.0;
    pub const SUBMENU_MIN_WIDTH: f32 = 163.0;
    pub const MAX_WIDTH: f32 = 360.0;
    pub const ROW_HEIGHT: f32 = 34.0;
    pub const DENSE_ROW_HEIGHT: f32 = 30.0;
    pub const COMPACT_ROW_HEIGHT: f32 = 24.0;
    pub const ITEM_PADDING_X: f32 = 8.0;
    pub const ITEM_PADDING_Y: f32 = 6.0;
    pub const ITEM_GAP: f32 = 6.0;
    pub const ICON_SIZE: f32 = 14.0;
    pub const COMPACT_ICON_SIZE: f32 = 12.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const COMPACT_FONT_SIZE: f32 = 11.0;
    pub const COMPACT_LINE_HEIGHT: f32 = 17.0;
    pub const LABEL_FONT_SIZE: f32 = 11.0;
    pub const LABEL_LINE_HEIGHT: f32 = 15.0;
    pub const COMPACT_LABEL_FONT_SIZE: f32 = 10.0;
    pub const COMPACT_LABEL_LINE_HEIGHT: f32 = 15.0;
    pub const SHORTCUT_FONT_SIZE: f32 = 11.0;
    pub const SHORTCUT_LINE_HEIGHT: f32 = 16.0;
    pub const SEPARATOR_HEIGHT: f32 = 0.5;
    pub const SEPARATOR_MARGIN_Y: f32 = 3.0;
    pub const SEPARATOR_MARGIN_X: f32 = 8.0;
    pub const FOOTER_BORDER_WIDTH: f32 = 0.5;

    /// Row-height density selected by `denseList` / `compactList`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum Density {
        #[default]
        Regular,
        Dense,
        Compact,
    }

    impl Density {
        pub const fn row_height(self) -> f32 {
            match self {
                Self::Regular => ROW_HEIGHT,
                Self::Dense => DENSE_ROW_HEIGHT,
                Self::Compact => COMPACT_ROW_HEIGHT,
            }
        }

        pub const fn icon_size(self) -> f32 {
            match self {
                Self::Compact => COMPACT_ICON_SIZE,
                _ => ICON_SIZE,
            }
        }
    }

    /// Maximum height of a scrollable primary menu (`100dvh - bottom - top`).
    pub fn scrollable_max_height(viewport_height: f32, frame_overlay_top: f32) -> f32 {
        viewport_height - VIEWPORT_MARGIN - VIEWPORT_MARGIN.max(frame_overlay_top)
    }

    /// Maximum height of a context menu, whose top margin is always the plain 12px.
    pub fn context_scrollable_max_height(viewport_height: f32) -> f32 {
        viewport_height - VIEWPORT_MARGIN * 2.0
    }

    /// Height reserved by a visible-rows calculation (`--dsh-menu-visible-rows`).
    pub fn visible_rows_height(rows: f32, density: Density) -> f32 {
        rows * density.row_height()
    }

    /// Primary card width lower/upper bounds after the viewport's 24px total margin.
    pub fn width_bounds(viewport_width: f32, min_width: f32) -> (f32, f32) {
        (
            min_width.min(viewport_width - 24.0).max(0.0),
            MAX_WIDTH.min(viewport_width - 24.0).max(0.0),
        )
    }

    /// Primary anchor side (`data-anchor-side`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum AnchorSide {
        #[default]
        Bottom,
        Top,
        Right,
    }

    /// Horizontal trigger alignment (`data-anchor-align`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum AnchorAlign {
        #[default]
        Start,
        End,
    }

    /// Candidate placement in the same order as the CSS `position-try-fallbacks` list.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum PortalPlacement {
        Anchor,
        WideAnchor,
        OppositeAnchor,
        WideOppositeAnchor,
        Window,
        WideWindow,
        Left,
    }

    /// A resolved fixed-position menu rectangle.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct PortalRect {
        pub left: f32,
        pub top: f32,
        pub width: f32,
        pub max_height: f32,
        pub placement: PortalPlacement,
    }

    fn fits_horizontally(left: f32, width: f32, viewport_width: f32) -> bool {
        left >= VIEWPORT_MARGIN && left + width <= viewport_width - VIEWPORT_MARGIN
    }

    /// Resolve the browser fallback sequence for a portal menu.
    ///
    /// The CSS delegates collision selection to anchor positioning. This function
    /// evaluates the same candidates in the same order using their fixed geometry:
    /// anchor-width placement, wide placement, opposite vertical side, window-tall
    /// placement, then the fully window-wide fallback. `side == Right` uses the
    /// documented left-side fallback instead of vertical opposite candidates.
    pub fn place_portal(
        anchor: Rect,
        width: f32,
        height: f32,
        viewport: Viewport,
        frame_overlay_top: f32,
        contextual: bool,
        side: AnchorSide,
        align: AnchorAlign,
    ) -> PortalRect {
        let window_top = if contextual {
            VIEWPORT_MARGIN
        } else {
            VIEWPORT_MARGIN.max(frame_overlay_top)
        };
        let horizontal = |wide: bool| {
            if wide {
                let end_aligned = matches!(align, AnchorAlign::End) && side != AnchorSide::Right;
                if end_aligned {
                    VIEWPORT_MARGIN
                } else {
                    (viewport.width - width - VIEWPORT_MARGIN).max(VIEWPORT_MARGIN)
                }
            } else if matches!(align, AnchorAlign::End) && side != AnchorSide::Right {
                anchor.right - width
            } else {
                anchor.left
            }
        };
        let clamped_width = width.min(viewport.width - VIEWPORT_MARGIN * 2.0).max(0.0);
        let clamped_height = height
            .min(viewport.height - window_top - VIEWPORT_MARGIN)
            .max(0.0);
        let mut candidates: Vec<(PortalPlacement, f32, f32)> = Vec::new();
        match side {
            AnchorSide::Bottom => {
                candidates.push((
                    PortalPlacement::Anchor,
                    horizontal(false),
                    window_top.max(anchor.bottom + ANCHOR_GAP),
                ));
                candidates.push((
                    PortalPlacement::WideAnchor,
                    horizontal(true),
                    window_top.max(anchor.bottom + ANCHOR_GAP),
                ));
                candidates.push((
                    PortalPlacement::OppositeAnchor,
                    horizontal(false),
                    anchor.top - ANCHOR_GAP - clamped_height,
                ));
                candidates.push((
                    PortalPlacement::WideOppositeAnchor,
                    horizontal(true),
                    anchor.top - ANCHOR_GAP - clamped_height,
                ));
            }
            AnchorSide::Top => {
                candidates.push((
                    PortalPlacement::Anchor,
                    horizontal(false),
                    anchor.top - ANCHOR_GAP - clamped_height,
                ));
                candidates.push((
                    PortalPlacement::WideAnchor,
                    horizontal(true),
                    anchor.top - ANCHOR_GAP - clamped_height,
                ));
                candidates.push((
                    PortalPlacement::OppositeAnchor,
                    horizontal(false),
                    window_top.max(anchor.bottom + ANCHOR_GAP),
                ));
                candidates.push((
                    PortalPlacement::WideOppositeAnchor,
                    horizontal(true),
                    window_top.max(anchor.bottom + ANCHOR_GAP),
                ));
            }
            AnchorSide::Right => {
                candidates.push((
                    PortalPlacement::Anchor,
                    anchor.right + ANCHOR_GAP,
                    window_top.max(anchor.top),
                ));
                candidates.push((
                    PortalPlacement::Left,
                    anchor.left - ANCHOR_GAP - clamped_width,
                    window_top.max(anchor.top),
                ));
                candidates.push((
                    PortalPlacement::WideAnchor,
                    horizontal(true),
                    window_top.max(anchor.bottom + ANCHOR_GAP),
                ));
            }
        }
        candidates.push((PortalPlacement::Window, horizontal(false), window_top));
        candidates.push((PortalPlacement::WideWindow, horizontal(true), window_top));

        for (placement, left, top) in candidates {
            let left = left.max(VIEWPORT_MARGIN);
            if fits_horizontally(left, clamped_width, viewport.width)
                && (top >= window_top && top + clamped_height <= viewport.height - VIEWPORT_MARGIN
                    || matches!(
                        placement,
                        PortalPlacement::Window | PortalPlacement::WideWindow
                    ))
            {
                return PortalRect {
                    left,
                    top: top.max(window_top),
                    width: clamped_width,
                    max_height: (viewport.height - top.max(window_top) - VIEWPORT_MARGIN).max(0.0),
                    placement,
                };
            }
        }
        PortalRect {
            left: VIEWPORT_MARGIN,
            top: window_top,
            width: clamped_width,
            max_height: (viewport.height - window_top - VIEWPORT_MARGIN).max(0.0),
            placement: PortalPlacement::WideWindow,
        }
    }

    /// Side-vs-page layout selected by `useMenuSubmenu` for narrow viewports.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum SubmenuLayout {
        Side,
        Page,
    }

    /// Resolved child-menu geometry. `parent` is the parent card's unscrolled box.
    pub fn place_submenu(
        parent: Rect,
        row_offset: f32,
        width: f32,
        height: f32,
        viewport: Viewport,
        frame_overlay_top: f32,
        contextual: bool,
        layout: SubmenuLayout,
    ) -> PortalRect {
        let window_top = if contextual {
            VIEWPORT_MARGIN
        } else {
            VIEWPORT_MARGIN.max(frame_overlay_top)
        };
        match layout {
            SubmenuLayout::Side => {
                let mut left = parent.right + ANCHOR_GAP;
                if left + width > viewport.width - VIEWPORT_MARGIN
                    && parent.left - ANCHOR_GAP - width >= VIEWPORT_MARGIN
                {
                    left = parent.left - ANCHOR_GAP - width;
                }
                let natural_top = parent.top + row_offset;
                let low_top = viewport.height - VIEWPORT_MARGIN - height;
                let top = window_top.max(natural_top.min(low_top));
                PortalRect {
                    left: left.max(VIEWPORT_MARGIN),
                    top,
                    width: width.min(viewport.width - VIEWPORT_MARGIN * 2.0).max(0.0),
                    max_height: (viewport.height - window_top - VIEWPORT_MARGIN).max(0.0),
                    placement: PortalPlacement::Anchor,
                }
            }
            SubmenuLayout::Page => PortalRect {
                left: VIEWPORT_MARGIN.max(parent.left),
                top: window_top.max(parent.top),
                width: width
                    .max(parent.width())
                    .min(viewport.width - VIEWPORT_MARGIN * 2.0)
                    .max(0.0),
                max_height: (viewport.height - window_top.max(parent.top) - VIEWPORT_MARGIN)
                    .max(0.0),
                placement: PortalPlacement::Window,
            },
        }
    }
}

/// Colors bound by `JsonTree.module.css` to design-platform aliases.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JsonTreeColors {
    pub property: Rgba,
    pub string: Rgba,
    pub number: Rgba,
    pub keyword: Rgba,
    pub punctuation: Rgba,
    pub icon: Rgba,
    pub hover: Rgba,
    pub label_primary: Rgba,
    pub label_secondary: Rgba,
    pub label_tertiary: Rgba,
    pub business_primary: Rgba,
    pub error_primary: Rgba,
    pub background: Rgba,
}

impl JsonTreeColors {
    pub fn from_palette(p: &dsh_ui_prelude::theme::Palette) -> Self {
        Self {
            property: p.alias_json_tree_property,
            string: p.alias_json_tree_string,
            number: p.alias_json_tree_number,
            keyword: p.alias_json_tree_keyword,
            punctuation: p.alias_json_tree_punctuation,
            icon: p.alias_json_tree_icon,
            hover: p.alias_json_tree_hover,
            label_primary: p.alias_label_primary,
            label_secondary: p.alias_label_secondary,
            label_tertiary: p.alias_label_tertiary,
            business_primary: p.alias_state_business_primary,
            error_primary: p.alias_state_error_primary,
            background: p.alias_bg_layer_1,
        }
    }
}

/// Exact row metrics from `JsonTree.module.css`.
pub mod json_tree {
    pub const FONT_SIZE: f32 = 12.0;
    pub const LINE_HEIGHT: f32 = 16.0;
    pub const CONTAINER_PADDING_TOP: f32 = 6.0;
    pub const CONTAINER_PADDING_X: f32 = 8.0;
    pub const CONTAINER_PADDING_BOTTOM: f32 = 8.0;
    pub const EXPANDED_TOP_LEVEL_PADDING_LEFT: f32 = 14.0;
    pub const ROW_INDENT: f32 = 10.0;
    pub const LABEL_GAP: f32 = 3.0;
    pub const COPY_SLOT_WIDTH: f32 = 20.0;
    pub const COPY_SLOT_HEIGHT: f32 = 16.0;
    pub const COPY_TOUCH_PADDING_RIGHT: f32 = 24.0;
    pub const ACTION_SIZE_WIDTH: f32 = 20.0;
    pub const ACTION_SIZE_HEIGHT: f32 = 16.0;
    pub const EXPANDER_WIDTH: f32 = 8.0;
    pub const EXPANDER_HEIGHT: f32 = 16.0;
    pub const EXPANDER_TRIANGLE_HALF_HEIGHT: f32 = 4.0;
    pub const EXPANDER_TRIANGLE_WIDTH: f32 = 6.0;
    pub const EXPANDER_SCALE: f32 = 0.75;
    pub const STRING_TOGGLE_SLOT_RIGHT_PAD_WITH_COPY: f32 = 24.0;

    /// Maximum pixel height occupied by a collapsed long string.
    pub fn collapsed_string_height(collapsed_lines: usize) -> f32 {
        collapsed_lines as f32 * LINE_HEIGHT
    }

    /// The leading negative text-indent trick from `.stringText`.
    pub fn string_text_hanging_indent() -> f32 {
        12.0
    }
}

/// `--dsw-shadow-lv3`: `0 0 1px .2`, `0 0 4px .02`, `0 12px 32px .08`.
pub fn shadow_lv3() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.2,
            }
            .into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
        },
        BoxShadow {
            color: Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.02,
            }
            .into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(4.0),
            spread_radius: px(0.0),
        },
        BoxShadow {
            color: Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.08,
            }
            .into(),
            offset: point(px(0.0), px(12.0)),
            blur_radius: px(32.0),
            spread_radius: px(0.0),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::menu::*;
    use super::*;

    #[test]
    fn menu_metrics_match_stylesheet() {
        assert_eq!(Density::Regular.row_height(), 34.0);
        assert_eq!(Density::Dense.row_height(), 30.0);
        assert_eq!(Density::Compact.row_height(), 24.0);
        assert_eq!(visible_rows_height(7.0, Density::Dense), 210.0);
        assert_eq!(scrollable_max_height(800.0, 52.0), 736.0);
        assert_eq!(context_scrollable_max_height(800.0), 776.0);
        assert_eq!(width_bounds(390.0, MIN_WIDTH), (144.0, 360.0));
    }

    #[test]
    fn portal_prefers_anchor_below_then_flips_above() {
        let viewport = Viewport {
            width: 500.0,
            height: 400.0,
        };
        let below = place_portal(
            Rect::new(100.0, 100.0, 200.0, 130.0),
            180.0,
            100.0,
            viewport,
            52.0,
            false,
            AnchorSide::Bottom,
            AnchorAlign::Start,
        );
        assert_eq!(below.left, 100.0);
        assert_eq!(below.top, 134.0);
        assert_eq!(below.placement, PortalPlacement::Anchor);

        let flipped = place_portal(
            Rect::new(100.0, 340.0, 200.0, 370.0),
            180.0,
            100.0,
            viewport,
            52.0,
            false,
            AnchorSide::Bottom,
            AnchorAlign::Start,
        );
        assert!(flipped.top < 340.0);
        assert!(matches!(
            flipped.placement,
            PortalPlacement::OppositeAnchor
                | PortalPlacement::WideOppositeAnchor
                | PortalPlacement::Window
                | PortalPlacement::WideWindow
        ));
    }

    #[test]
    fn submenu_side_uses_row_offset_and_height_cap() {
        let rect = place_submenu(
            Rect::new(100.0, 100.0, 260.0, 300.0),
            68.0,
            163.0,
            180.0,
            Viewport {
                width: 600.0,
                height: 300.0,
            },
            52.0,
            false,
            SubmenuLayout::Side,
        );
        assert_eq!(rect.left, 264.0);
        assert_eq!(rect.top, 108.0);
    }

    #[test]
    fn json_tree_metrics_match_stylesheet() {
        assert_eq!(json_tree::collapsed_string_height(4), 64.0);
        assert_eq!(json_tree::EXPANDER_WIDTH, 8.0);
        assert_eq!(json_tree::COPY_SLOT_WIDTH, 20.0);
    }
}
