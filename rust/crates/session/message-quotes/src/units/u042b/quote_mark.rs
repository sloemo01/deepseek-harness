//! The quote-mark glyph of `ui-primitives/src/QuotePreview.tsx`, painted natively.
//!
//! The oracle glyph is an inline 16×16 SVG whose two filled comma shapes are
//! the same contour translated 4.69531px apart, inside a group translated by
//! (6.8, 2.4). It is not part of the shared `dsh-ui-prelude` icon artwork
//! table (which this unit may not edit), so it is painted here with GPUI
//! paths. Cubic Bézier segments are flattened into fine polylines; at the
//! glyph's 16px box the deviation is far below one device pixel.

use dsh_ui_prelude::gpui::{
    App, Hsla, IntoElement, Path, Pixels, Point, RenderOnce, Styled, Window, canvas, point, px,
};

/// Flattening subdivision per cubic Bézier segment.
const CURVE_STEPS: usize = 12;

/// One straight or cubic segment of the comma contour, in the oracle's
/// untranslated path coordinates.
#[derive(Clone, Copy)]
enum Seg {
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
}

/// The comma contour: `M2.8125 0.583008L3.2002 1.16602C…Z` of the oracle.
/// `H`/`V` commands are already expanded to lines.
const COMMA: &[(f32, f32, &[Seg])] = &[(
    2.8125,
    0.583008,
    &[
        Seg::Line(3.2002, 1.16602),
        Seg::Cubic(2.43912, 1.6713, 1.88491, 2.41238, 1.60547, 3.25684),
        Seg::Line(2.98926, 3.25684), // H2.98926
        Seg::Line(2.98926, 6.70605), // V6.70605
        Seg::Line(0.0, 6.70605),     // H0
        Seg::Line(0.0, 4.52148),     // V4.52148
        Seg::Cubic(0.0000197, 2.70313, 0.9109, 1.00575, 2.42578, 0.0),
        // Z closes back to the contour start.
    ],
)];

/// Oracle group translation applied to every contour.
const GROUP_OFFSET: (f32, f32) = (6.8, 2.4);
/// X distance between the two comma copies (`7.50781 − 2.8125`).
const SECOND_COPY_DX: f32 = 4.69531;
/// The glyph's viewBox edge (`width={16} height={16}`).
pub const QUOTE_MARK_BOX: f32 = 16.0;

fn cubic(p0: f32, c1: f32, c2: f32, p1: f32, t: f32) -> f32 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * c1 + 3.0 * u * t * t * c2 + t * t * t * p1
}

/// Append one flattened copy of the comma contour, translated by `offset` in
/// oracle coordinates, scaled by `scale` and positioned at `origin` in px.
fn paint_comma(path: &mut Path<Pixels>, copy_dx: f32, origin: Point<Pixels>, scale: f32) {
    let place = |x: f32, y: f32| -> Point<Pixels> {
        point(
            origin.x + px((x + copy_dx + GROUP_OFFSET.0) * scale),
            origin.y + px((y + GROUP_OFFSET.1) * scale),
        )
    };
    for &(start_x, start_y, segs) in COMMA {
        path.move_to(place(start_x, start_y));
        let mut current = (start_x, start_y);
        for seg in segs {
            match *seg {
                Seg::Line(x, y) => {
                    path.line_to(place(x, y));
                    current = (x, y);
                }
                Seg::Cubic(c1x, c1y, c2x, c2y, x, y) => {
                    for step in 1..=CURVE_STEPS {
                        let t = step as f32 / CURVE_STEPS as f32;
                        let px_ = cubic(current.0, c1x, c2x, x, t);
                        let py_ = cubic(current.1, c1y, c2y, y, t);
                        path.line_to(place(px_, py_));
                    }
                    current = (x, y);
                }
            }
        }
        path.line_to(place(start_x, start_y));
    }
}

/// The 16×16 quote-mark glyph painted in `currentColor` (oracle `fill="currentColor"`).
#[derive(IntoElement)]
pub struct QuoteMark {
    size: f32,
    color: Option<Hsla>,
}

impl QuoteMark {
    pub fn new() -> Self {
        Self {
            size: QUOTE_MARK_BOX,
            color: None,
        }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }
}

impl Default for QuoteMark {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderOnce for QuoteMark {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let color: Hsla = self
            .color
            .unwrap_or_else(|| window.text_style().color.into());
        let edge = self.size;
        canvas(
            move |_bounds, _window, _cx| {},
            move |bounds, _prepaint, window, _cx| {
                let scale = edge / QUOTE_MARK_BOX;
                let mut path = Path::new(bounds.origin);
                paint_comma(&mut path, 0.0, bounds.origin, scale);
                paint_comma(&mut path, SECOND_COPY_DX, bounds.origin, scale);
                window.paint_path(path, color);
            },
        )
        .w(px(edge))
        .h(px(edge))
        .flex_none()
    }
}

/// Total width the glyph artwork occupies in the oracle box; exposed for tests.
#[cfg(test)]
pub fn artwork_extent() -> (f32, f32) {
    (
        GROUP_OFFSET.0 + SECOND_COPY_DX + 2.98926,
        GROUP_OFFSET.1 + 6.70605,
    )
}

/// Sanity-check helper for the flattened contour: oracle x/y extents in box units.
#[cfg(test)]
pub fn flattened_extents() -> ((f32, f32), (f32, f32)) {
    let mut min = (f32::MAX, f32::MAX);
    let mut max = (f32::MIN, f32::MIN);
    let mut visit = |x: f32, y: f32| {
        min.0 = min.0.min(x);
        min.1 = min.1.min(y);
        max.0 = max.0.max(x);
        max.1 = max.1.max(y);
    };
    for copy in [0.0, SECOND_COPY_DX] {
        for &(sx, sy, segs) in COMMA {
            visit(sx + copy + GROUP_OFFSET.0, sy + GROUP_OFFSET.1);
            let mut current = (sx, sy);
            for seg in segs {
                match *seg {
                    Seg::Line(x, y) => {
                        visit(x + copy + GROUP_OFFSET.0, y + GROUP_OFFSET.1);
                        current = (x, y);
                    }
                    Seg::Cubic(c1x, c1y, c2x, c2y, x, y) => {
                        for step in 1..=CURVE_STEPS {
                            let t = step as f32 / CURVE_STEPS as f32;
                            visit(
                                cubic(current.0, c1x, c2x, x, t) + copy + GROUP_OFFSET.0,
                                cubic(current.1, c1y, c2y, y, t) + GROUP_OFFSET.1,
                            );
                        }
                        current = (x, y);
                    }
                }
            }
        }
    }
    (min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_stays_inside_the_16px_box() {
        let (min, max) = flattened_extents();
        assert!(min.0 >= 0.0 && min.1 >= 0.0, "min {min:?}");
        assert!(max.0 <= 16.0 && max.1 <= 16.0, "max {max:?}");
        // The oracle artwork sits in the upper-right of the box.
        assert!(min.0 > 6.0, "left edge {min:?}");
        assert!(max.1 < 10.0, "bottom edge {max:?}");
    }

    #[test]
    fn extents_match_the_oracle_geometry() {
        let (w, h) = artwork_extent();
        assert!((w - 14.485).abs() < 0.001, "width extent {w}");
        assert!((h - 9.106).abs() < 0.001, "height extent {h}");
    }
}
