//! Shared connected-timeline glyph as native vector painting.

use dsh_ui_prelude::gpui::{self, AnyElement, App, Bounds, Pixels, Window, canvas, point, px};
use dsh_ui_prelude::{ActiveTheme, IntoElement, Styled};

/// Exact path geometry of the TypeScript `TimelineIcon` viewBox (`0 0 16 16`).
pub fn paint_timeline_icon(bounds: Bounds<Pixels>, color: gpui::Hsla, window: &mut Window) {
    let scale = bounds.size.width / px(16.0);
    let at = |x: f32, y: f32| bounds.origin + point(px(x) * scale, px(y) * scale);
    let stroke = px(1.0) * scale;
    let mut lines = gpui::PathBuilder::stroke(stroke);
    // M3.5 4.75v2 M3.5 9.25v2 M7 3.5h6 M7 8h4 M7 12.5h6
    for (x1, y1, x2, y2) in [
        (3.5, 4.75, 3.5, 6.75),
        (3.5, 9.25, 3.5, 11.25),
        (7.0, 3.5, 13.0, 3.5),
        (7.0, 8.0, 11.0, 8.0),
        (7.0, 12.5, 13.0, 12.5),
    ] {
        lines.move_to(at(x1, y1));
        lines.line_to(at(x2, y2));
    }
    if let Ok(lines) = lines.build() {
        window.paint_path(lines, color);
    }

    // Three stroked circles r=1.25 at x=3.5 and y=3.5/8/12.5.
    for y in [3.5_f32, 8.0, 12.5] {
        let center = at(3.5, y);
        let radius = px(1.25) * scale;
        let mut circle = gpui::PathBuilder::stroke(stroke);
        circle.move_to(center + point(radius, px(0.0)));
        circle.arc_to(
            point(radius, radius),
            px(0.0),
            false,
            true,
            center - point(radius, px(0.0)),
        );
        circle.arc_to(
            point(radius, radius),
            px(0.0),
            false,
            true,
            center + point(radius, px(0.0)),
        );
        circle.close();
        if let Ok(circle) = circle.build() {
            window.paint_path(circle, color);
        }
    }
}

/// Render the shared connected-timeline glyph. Its owner supplies the accessible label.
pub fn render_timeline_icon(size: f32, cx: &App) -> AnyElement {
    let color: gpui::Hsla = cx.theme().palette.alias_label_secondary.into();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| paint_timeline_icon(bounds, color, window),
    )
    .size(px(size))
    .flex_none()
    .into_any_element()
}
