//! Lifecycle glyphs of change requests and outcome glyphs of their checks.
//!
//! The oracle draws 16×16 SVG strokes; this port keeps the exact vector
//! geometry platform-neutral (`shape_of`, `head_center`, `check_mark_radius`)
//! and renders it through GPUI canvas painters, so a future browser UI can draw
//! the same shapes without duplicating them.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, canvas, point, px};
use dsh_ui_prelude::{ActiveTheme, icon};

use super::status::ChangeRequestTone;
use crate::units::u044::types::{CheckState, ChecksRollup};

/// One stroke command of a glyph shape, in the 16×16 view box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
}

/// Stroked circles and paths of one lifecycle shape.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeGeometry {
    /// `(cx, cy, r)` of each stroked circle.
    pub circles: Vec<(f32, f32, f32)>,
    /// Independent subpaths.
    pub paths: Vec<Vec<PathCmd>>,
}

fn branch_ends(x: f32) -> Vec<(f32, f32, f32)> {
    vec![(x, 3.5, 1.6), (x, 12.5, 1.6), (12.0, 12.5, 1.6)]
}

/// The head branch line that bends back toward the base, shared by the open and
/// blocked shapes.
fn toward_base() -> Vec<Vec<PathCmd>> {
    vec![
        vec![
            PathCmd::MoveTo(12.0, 10.9),
            PathCmd::LineTo(12.0, 6.6),
            PathCmd::CubicTo(12.0, 5.5, 11.1, 4.6, 10.0, 4.6),
            PathCmd::LineTo(8.2, 4.6),
        ],
        vec![
            PathCmd::MoveTo(9.6, 3.0),
            PathCmd::LineTo(8.0, 4.6),
            PathCmd::LineTo(9.6, 6.2),
        ],
    ]
}

fn vertical(x: f32, from: f32, to: f32) -> Vec<PathCmd> {
    vec![PathCmd::MoveTo(x, from), PathCmd::LineTo(x, to)]
}

/// The shape of a change request in its lifecycle state: open, open with a
/// cross for one that needs its author, draft, merged, closed, or the open
/// shape for an unknown state.
pub fn shape_of(tone: ChangeRequestTone) -> ShapeGeometry {
    match tone {
        ChangeRequestTone::Open | ChangeRequestTone::Unknown => {
            let mut paths = vec![vertical(4.0, 5.1, 10.9)];
            paths.extend(toward_base());
            ShapeGeometry {
                circles: branch_ends(4.0),
                paths,
            }
        }
        ChangeRequestTone::Blocked => {
            let mut paths = vec![
                vec![
                    PathCmd::MoveTo(2.6, 2.1),
                    PathCmd::LineTo(5.4, 4.9),
                    PathCmd::MoveTo(5.4, 2.1),
                    PathCmd::LineTo(2.6, 4.9),
                ],
                vertical(4.0, 5.6, 10.9),
            ];
            paths.extend(toward_base());
            ShapeGeometry {
                circles: vec![(4.0, 12.5, 1.6), (12.0, 12.5, 1.6)],
                paths,
            }
        }
        ChangeRequestTone::Draft => ShapeGeometry {
            circles: branch_ends(4.0),
            paths: vec![vec![
                PathCmd::MoveTo(4.0, 5.1),
                PathCmd::LineTo(4.0, 10.9),
                PathCmd::MoveTo(12.0, 10.4),
                PathCmd::LineTo(12.0, 9.6),
                PathCmd::MoveTo(12.0, 7.9),
                PathCmd::LineTo(12.0, 7.1),
                PathCmd::MoveTo(12.0, 5.4),
                PathCmd::LineTo(12.0, 4.6),
            ]],
        },
        ChangeRequestTone::Merged => ShapeGeometry {
            circles: vec![(4.5, 3.5, 1.6), (4.5, 12.5, 1.6), (11.5, 8.0, 1.6)],
            paths: vec![vec![
                PathCmd::MoveTo(4.5, 5.1),
                PathCmd::LineTo(4.5, 10.9),
                PathCmd::MoveTo(4.5, 5.1),
                PathCmd::CubicTo(4.5, 7.0, 6.5, 8.0, 9.9, 8.0),
            ]],
        },
        ChangeRequestTone::Closed => ShapeGeometry {
            circles: branch_ends(4.0),
            paths: vec![vec![
                PathCmd::MoveTo(4.0, 5.1),
                PathCmd::LineTo(4.0, 10.9),
                PathCmd::MoveTo(12.0, 10.9),
                PathCmd::LineTo(12.0, 8.6),
                PathCmd::MoveTo(10.4, 3.2),
                PathCmd::LineTo(13.6, 6.4),
                PathCmd::MoveTo(13.6, 3.2),
                PathCmd::LineTo(10.4, 6.4),
            ]],
        },
    }
}

/// Center of each shape's head branch end, which a checks mark covers.
pub fn head_center(tone: ChangeRequestTone) -> (f32, f32) {
    match tone {
        ChangeRequestTone::Merged => (11.5, 8.0),
        _ => (12.0, 12.5),
    }
}

/// Radius of the filled checks mark: concentric with the stroked end and larger
/// than its outer edge, so it covers that end completely.
pub const CHECK_MARK_RADIUS: f32 = 2.3;

/// Stroke width of the lifecycle glyph in the 16×16 view box.
pub const GLYPH_STROKE_WIDTH: f32 = 1.3;

fn tone_color(tone: ChangeRequestTone, tinted: bool, cx: &App) -> gpui::Hsla {
    let p = cx.theme().palette;
    if !tinted {
        return p.alias_label_primary.into();
    }
    match tone {
        ChangeRequestTone::Open => p.alias_state_success_primary.into(),
        ChangeRequestTone::Blocked | ChangeRequestTone::Closed => {
            p.alias_state_error_primary.into()
        }
        ChangeRequestTone::Merged => p.alias_label_primary_bluish.into(),
        ChangeRequestTone::Draft | ChangeRequestTone::Unknown => p.alias_label_tertiary.into(),
    }
}

fn checks_color(checks: ChecksRollup, cx: &App) -> gpui::Hsla {
    let p = cx.theme().palette;
    match checks {
        ChecksRollup::Success => p.alias_state_success_primary,
        ChecksRollup::Failure => p.alias_state_error_primary,
        _ => p.alias_label_tertiary,
    }
    .into()
}

fn paint_circle(
    builder: &mut gpui::PathBuilder,
    center: gpui::Point<gpui::Pixels>,
    radius: gpui::Pixels,
) {
    builder.move_to(center + point(radius, px(0.0)));
    builder.arc_to(
        point(radius, radius),
        px(0.0),
        false,
        true,
        center - point(radius, px(0.0)),
    );
    builder.arc_to(
        point(radius, radius),
        px(0.0),
        false,
        true,
        center + point(radius, px(0.0)),
    );
    builder.close();
}

/// Draw a change request in its lifecycle shape. `checks` draws the combined
/// outcome as a filled head branch end in its state color; omit it for the
/// plain end. `size` is width and height in pixels, 15 by default in the oracle.
pub fn change_request_glyph(
    tone: ChangeRequestTone,
    tinted: bool,
    checks: Option<ChecksRollup>,
    size: f32,
    cx: &App,
) -> impl IntoElement {
    let color = tone_color(tone, tinted, cx);
    let mark = checks.map(|checks| checks_color(checks, cx));
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = bounds.size.width / px(16.0);
            let at = |x: f32, y: f32| bounds.origin + point(px(x) * scale, px(y) * scale);
            let stroke = px(GLYPH_STROKE_WIDTH) * scale;
            let geometry = shape_of(tone);
            let mut lines = gpui::PathBuilder::stroke(stroke);
            for path in &geometry.paths {
                for cmd in path {
                    match *cmd {
                        PathCmd::MoveTo(x, y) => lines.move_to(at(x, y)),
                        PathCmd::LineTo(x, y) => lines.line_to(at(x, y)),
                        PathCmd::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                            lines.cubic_bezier_to(at(x, y), at(c1x, c1y), at(c2x, c2y));
                        }
                    }
                }
            }
            if let Ok(path) = lines.build() {
                window.paint_path(path, color);
            }
            for &(x, y, r) in &geometry.circles {
                let mut circle = gpui::PathBuilder::stroke(stroke);
                paint_circle(&mut circle, at(x, y), px(r) * scale);
                if let Ok(path) = circle.build() {
                    window.paint_path(path, color);
                }
            }
            if let Some(mark) = mark {
                let (x, y) = head_center(tone);
                let mut fill = gpui::PathBuilder::fill();
                paint_circle(&mut fill, at(x, y), px(CHECK_MARK_RADIUS) * scale);
                if let Ok(path) = fill.build() {
                    window.paint_path(path, mark);
                }
            }
        },
    )
    .flex_none()
    .size(px(size))
}

/// Draw the decorative outcome of one check beside its text, each inside the
/// same ring: a check for success, a cross for failure, a half fill while it
/// runs, and a dash for neutral, skipped, and cancelled checks. The ring has
/// the radius and width of the success icon's, so mixed outcomes read as one set.
pub fn check_glyph(state: CheckState, size: f32, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let color: gpui::Hsla = match state {
        CheckState::Success => p.alias_state_success_primary,
        CheckState::Failure => p.alias_state_error_primary,
        CheckState::Pending => p.alias_state_warn_primary,
        _ => p.alias_label_tertiary,
    }
    .into();
    if state == CheckState::Success {
        return icon("check-circle-fill")
            .size(size)
            .color(p.alias_state_success_primary)
            .into_any_element();
    }
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = bounds.size.width / px(16.0);
            let at = |x: f32, y: f32| bounds.origin + point(px(x) * scale, px(y) * scale);
            let center = at(8.0, 8.0);
            let mut ring = gpui::PathBuilder::stroke(px(1.3) * scale);
            paint_circle(&mut ring, center, px(7.25) * scale);
            if let Ok(path) = ring.build() {
                window.paint_path(path, color);
            }
            match state {
                CheckState::Failure => {
                    let mut cross = gpui::PathBuilder::stroke(px(1.5) * scale);
                    cross.move_to(at(5.9, 5.9));
                    cross.line_to(at(10.1, 10.1));
                    cross.move_to(at(10.1, 5.9));
                    cross.line_to(at(5.9, 10.1));
                    if let Ok(path) = cross.build() {
                        window.paint_path(path, color);
                    }
                }
                CheckState::Pending => {
                    // Half fill of the inner disk, the `M8 2.8A5.2 5.2 0 0 1 8 13.2Z` wedge.
                    let inner = px(5.2) * scale;
                    let mut half = gpui::PathBuilder::fill();
                    half.move_to(center - point(px(0.0), inner));
                    half.arc_to(
                        point(inner, inner),
                        px(0.0),
                        false,
                        true,
                        center + point(px(0.0), inner),
                    );
                    half.close();
                    if let Ok(path) = half.build() {
                        window.paint_path(path, color);
                    }
                }
                _ => {
                    let mut dash = gpui::PathBuilder::stroke(px(1.5) * scale);
                    dash.move_to(at(5.5, 8.0));
                    dash.line_to(at(10.5, 8.0));
                    if let Ok(path) = dash.build() {
                        window.paint_path(path, color);
                    }
                }
            }
        },
    )
    .flex_none()
    .size(px(size))
    .into_any_element()
}

/// The `data-forge-check` attribute value of one check outcome.
pub fn check_state_name(state: CheckState) -> &'static str {
    match state {
        CheckState::Pending => "pending",
        CheckState::Success => "success",
        CheckState::Failure => "failure",
        CheckState::Neutral => "neutral",
        CheckState::Skipped => "skipped",
        CheckState::Cancelled => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_unknown_share_shape() {
        assert_eq!(
            shape_of(ChangeRequestTone::Open),
            shape_of(ChangeRequestTone::Unknown)
        );
    }

    #[test]
    fn blocked_replaces_top_end_with_cross() {
        let blocked = shape_of(ChangeRequestTone::Blocked);
        assert!(
            !blocked
                .circles
                .iter()
                .any(|&(x, y, _)| x == 4.0 && y == 3.5)
        );
        assert!(blocked.paths[0].contains(&PathCmd::MoveTo(2.6, 2.1)));
        // The vertical line starts lower, below the cross.
        assert!(
            blocked
                .paths
                .iter()
                .flatten()
                .any(|cmd| *cmd == PathCmd::MoveTo(4.0, 5.6))
        );
    }

    #[test]
    fn draft_dashes_head_branch() {
        let draft = shape_of(ChangeRequestTone::Draft);
        let flat: Vec<PathCmd> = draft.paths.into_iter().flatten().collect();
        for (from, to) in [(10.4, 9.6), (7.9, 7.1), (5.4, 4.6)] {
            assert!(flat.contains(&PathCmd::MoveTo(12.0, from)));
            assert!(flat.contains(&PathCmd::LineTo(12.0, to)));
        }
    }

    #[test]
    fn merged_curves_into_base() {
        let merged = shape_of(ChangeRequestTone::Merged);
        assert!(merged.paths.iter().flatten().any(|cmd| matches!(
            cmd,
            PathCmd::CubicTo(4.5, 7.0, 6.5, 8.0, x, 8.0) if (*x - 9.9).abs() < f32::EPSILON
        )));
        assert_eq!(head_center(ChangeRequestTone::Merged), (11.5, 8.0));
        assert_eq!(head_center(ChangeRequestTone::Open), (12.0, 12.5));
    }

    #[test]
    fn closed_crosses_head_branch() {
        let closed = shape_of(ChangeRequestTone::Closed);
        let flat: Vec<PathCmd> = closed.paths.into_iter().flatten().collect();
        assert!(flat.contains(&PathCmd::MoveTo(10.4, 3.2)));
        assert!(flat.contains(&PathCmd::LineTo(13.6, 6.4)));
    }
}
