//! Fixed-palette plugin artwork for the plugin management surfaces, ported
//! glyph for glyph from `ui-primitives/src/plugin-artwork.tsx`.
//!
//! Unlike the icon set these glyphs carry their own brand colors and
//! gradients instead of riding the theme; all draw on a 36×36 viewBox and
//! scale to the requested edge. The glyphs paint through GPUI's canvas path
//! pipeline; SVG `linearGradient` vectors convert to the CSS gradient angle
//! GPUI's [`linear_gradient`] background understands.
//!
//! Deviation: the search glyph's ring is a conic gradient in the oracle,
//! emulated there through a clipped HTML div because SVG has no conic
//! gradient. GPUI has no conic fill either, so the ring paints as a linear
//! gradient across the same two stops; the shape and colors are exact.

use dsh_ui_prelude::gpui::{Background, Hsla, PathBuilder, Pixels, point, prelude::*, px, rgb};
use dsh_ui_prelude::gpui::{linear_color_stop, linear_gradient};

/// A hex color of the fixed artwork palette.
fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// CSS gradient angle for an SVG `x1/y1/x2/y2` gradient vector.
///
/// CSS angle 0 points to the top and rotates clockwise; the SVG vector runs
/// from (x1, y1) to (x2, y2) in screen coordinates (y down).
fn gradient_angle(x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let degrees = dx.atan2(-dy).to_degrees();
    degrees.rem_euclid(360.0)
}

fn gradient(x1: f32, y1: f32, x2: f32, y2: f32, from: u32, to: u32, opacity: f32) -> Background {
    linear_gradient(
        gradient_angle(x1, y1, x2, y2),
        linear_color_stop(hex(from).opacity(opacity), 0.0),
        linear_color_stop(hex(to).opacity(opacity), 1.0),
    )
}

/// One filled or stroked shape of a glyph, in viewBox coordinates.
enum Shape {
    Fill {
        d: &'static str,
        background: Background,
    },
    Stroke {
        d: &'static str,
        color: Hsla,
        width: f32,
    },
}

fn terminal_shapes() -> Vec<Shape> {
    vec![
        Shape::Stroke {
            d: "M10 11L16.606 17.606C16.6841 17.6841 16.6841 17.8107 16.606 17.8888L10 24.4948",
            color: hex(0x679EFE),
            width: 3.5,
        },
        Shape::Stroke {
            d: "M20.1211 24.4946H26.8685",
            color: hex(0x679EFE),
            width: 3.5,
        },
    ]
}

fn loop_shapes() -> Vec<Shape> {
    vec![
        Shape::Fill {
            d: "M18.0486 28.4901C12.0858 28.4901 7.25195 23.6562 7.25195 17.6934C13.2148 17.6934 18.0486 22.5272 18.0486 28.4901Z",
            background: hex(0xA797FC).into(),
        },
        Shape::Fill {
            d: "M18.0486 6.89667C12.0858 6.89667 7.25195 11.7305 7.25195 17.6934C13.2148 17.6934 18.0486 12.8595 18.0486 6.89667Z",
            background: gradient(16.7911, 16.1655, 8.98192, 8.74289, 0xA23AE7, 0xE2E2E2, 1.0),
        },
        Shape::Fill {
            d: "M18.0485 28.4901C24.0114 28.4901 28.8452 23.6562 28.8452 17.6934C22.8824 17.6934 18.0485 22.5272 18.0485 28.4901Z",
            background: hex(0x4561EE).into(),
        },
        Shape::Fill {
            d: "M18.0485 6.89667C24.0114 6.89667 28.8452 11.7305 28.8452 17.6934C22.8824 17.6934 18.0485 12.8595 18.0485 6.89667Z",
            background: hex(0x658EFF).into(),
        },
    ]
}

fn subagent_shapes() -> Vec<Shape> {
    vec![
        Shape::Fill {
            d: "M16.9893 15.1877H25.2258A2 2 0 0 1 27.2258 17.1877V25.4243A2 2 0 0 1 25.2258 27.4243H16.9893A2 2 0 0 1 14.9893 25.4243V17.1877A2 2 0 0 1 16.9893 15.1877Z",
            background: gradient(21.1075, 15.1877, 21.1075, 27.4243, 0x45E7A4, 0x05909D, 0.8),
        },
        Shape::Fill {
            d: "M10.87109 9.0697H19.1076A2 2 0 0 1 21.1076 11.0697V19.3063A2 2 0 0 1 19.1076 21.3063H10.87109A2 2 0 0 1 8.87109 19.3063V11.0697A2 2 0 0 1 10.87109 9.0697Z",
            background: gradient(14.9894, 9.0697, 14.9894, 21.3063, 0x69B9FF, 0x324DE2, 0.8),
        },
    ]
}

fn search_shapes() -> Vec<Shape> {
    vec![
        Shape::Stroke {
            d: "M26.5362 26.9865L22.3813 22.8317",
            color: hex(0x658EFF),
            width: 3.0,
        },
        // The oracle ring is a conic gradient inside this clip path; GPUI has
        // no conic fill, so the ring keeps the exact shape with a linear
        // gradient across the same stops (see module docs).
        Shape::Fill {
            d: "M21.9717 16.2159H19.9717C19.9717 18.5386 18.0888 20.4215 15.7661 20.4215V22.4215V24.4215C20.2979 24.4215 23.9717 20.7478 23.9717 16.2159H21.9717ZM15.7661 22.4215V20.4215C13.4434 20.4215 11.5605 18.5386 11.5605 16.2159H9.56055H7.56055C7.56055 20.7478 11.2343 24.4215 15.7661 24.4215V22.4215ZM9.56055 16.2159H11.5605C11.5605 13.8933 13.4434 12.0104 15.7661 12.0104V10.0104V8.01038C11.2343 8.01038 7.56055 11.6841 7.56055 16.2159H9.56055ZM15.7661 10.0104V12.0104C18.0888 12.0104 19.9717 13.8933 19.9717 16.2159H21.9717H23.9717C23.9717 11.6841 20.2979 8.01038 15.7661 8.01038V10.0104Z",
            background: gradient(7.56055, 16.2159, 23.9717, 16.2159, 0x41E1AC, 0x658EFF, 1.0),
        },
    ]
}

fn default_shapes() -> Vec<Shape> {
    vec![Shape::Fill {
        d: "M24.6294 8.63696C26.2862 8.63705 27.6294 9.98016 27.6294 11.637V12.7825C27.6292 14.4391 26.2861 15.7824 24.6294 15.7825H23.4839C22.6519 15.7825 21.5454 16.3459 21.5454 17.1778V18.1573C21.5454 18.7757 22.216 19.1966 22.8345 19.1965H24.6294C26.2861 19.1965 27.6292 20.5398 27.6294 22.1965V23.9924C27.6292 25.6491 26.2861 26.9924 24.6294 26.9924H22.8345C21.1778 26.9924 19.8347 25.649 19.8345 23.9924V22.1965C19.8345 21.7148 19.4957 21.2327 19.014 21.2327H16.4792C15.7975 21.2327 15.3374 22.0061 15.3374 22.6877V23.8333C15.3373 25.49 13.9942 26.8333 12.3374 26.8333H11.1919C9.53509 26.8333 8.19198 25.49 8.19189 23.8333V22.6877C8.19189 21.0309 9.53504 19.6877 11.1919 19.6877H12.3374C13.1964 19.6877 14.3999 19.0959 14.3999 18.2369V16.0185C14.3999 14.9518 15.2646 14.0872 16.3312 14.0872H19.435C20.0596 14.0872 20.484 13.4071 20.4839 12.7825V11.637C20.4839 9.98011 21.827 8.63696 23.4839 8.63696H24.6294ZM13.4116 11.2468C13.4116 12.6882 12.2431 13.8567 10.8018 13.8567C9.36037 13.8567 8.19189 12.6882 8.19189 11.2468C8.19189 9.80544 9.36037 8.63696 10.8018 8.63696C12.2431 8.63696 13.4116 9.80544 13.4116 11.2468Z",
        background: gradient(15.1481, 9.94188, 15.1481, 13.6375, 0x54ECE7, 0x658EFF, 1.0),
    }]
}

/// Artwork kinds by the oracle's component names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Artwork {
    Terminal,
    Loop,
    Subagent,
    Search,
    Default,
}

/// Paint one artwork glyph inside an `edge`×`edge` canvas.
pub fn artwork(kind: Artwork, edge: f32) -> impl IntoElement {
    let shapes: Vec<Shape> = match kind {
        Artwork::Terminal => terminal_shapes(),
        Artwork::Loop => loop_shapes(),
        Artwork::Subagent => subagent_shapes(),
        Artwork::Search => search_shapes(),
        Artwork::Default => default_shapes(),
    };
    dsh_ui_prelude::gpui::canvas(
        move |_, _, _| (),
        move |bounds, (), window, _| {
            paint_glyph_owned(&shapes, bounds, window);
        },
    )
    .size(px(edge))
    .flex_none()
}

fn paint_glyph_owned(
    shapes: &[Shape],
    bounds: dsh_ui_prelude::gpui::Bounds<Pixels>,
    window: &mut dsh_ui_prelude::gpui::Window,
) {
    let edge = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
    let scale = edge / 36.0;
    for shape in shapes {
        match shape {
            Shape::Fill { d, background } => {
                if let Some(path) =
                    build_path_offset(d, None, scale, bounds.origin.x, bounds.origin.y)
                {
                    window.paint_path(path, *background);
                }
            }
            Shape::Stroke { d, color, width } => {
                if let Some(path) =
                    build_path_offset(d, Some(*width), scale, bounds.origin.x, bounds.origin.y)
                {
                    window.paint_path(path, *color);
                }
            }
        }
    }
}

/// Build the path in window coordinates: viewBox units scaled, then shifted
/// by the canvas bounds origin.
fn build_path_offset(
    d: &str,
    stroke_width: Option<f32>,
    scale: f32,
    origin_x: Pixels,
    origin_y: Pixels,
) -> Option<dsh_ui_prelude::gpui::Path<Pixels>> {
    let ox = f32::from(origin_x);
    let oy = f32::from(origin_y);
    build_path_with(d, stroke_width, move |x, y| {
        point(px(ox + x * scale), px(oy + y * scale))
    })
}

fn build_path_with(
    d: &str,
    stroke_width: Option<f32>,
    at: impl Fn(f32, f32) -> dsh_ui_prelude::gpui::Point<Pixels>,
) -> Option<dsh_ui_prelude::gpui::Path<Pixels>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            tokens.push(ch.to_string());
        } else if ch == '-' && current.is_empty() {
            current.push(ch);
        } else if ch == '-' {
            tokens.push(std::mem::take(&mut current));
            current.push(ch);
        } else if ch == ',' || ch == ' ' {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    let mut builder = match stroke_width {
        Some(width) => PathBuilder::stroke(px(width)),
        None => PathBuilder::fill(),
    };
    let (mut x, mut y, mut start_x, mut start_y) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut index = 0;
    let mut command = ' ';
    let number = |tokens: &[String], index: usize| -> f32 {
        tokens
            .get(index)
            .and_then(|t| t.parse::<f32>().ok())
            .unwrap_or(0.0)
    };
    while index < tokens.len() {
        let token = &tokens[index];
        if token.len() == 1
            && token
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            command = token.chars().next().unwrap_or(' ');
            index += 1;
            if command == 'Z' || command == 'z' {
                builder.close();
                x = start_x;
                y = start_y;
            }
            continue;
        }
        match command {
            'M' => {
                x = number(&tokens, index);
                y = number(&tokens, index + 1);
                builder.move_to(at(x, y));
                start_x = x;
                start_y = y;
                index += 2;
                command = 'L';
            }
            'L' => {
                x = number(&tokens, index);
                y = number(&tokens, index + 1);
                builder.line_to(at(x, y));
                index += 2;
            }
            'H' => {
                x = number(&tokens, index);
                builder.line_to(at(x, y));
                index += 1;
            }
            'V' => {
                y = number(&tokens, index);
                builder.line_to(at(x, y));
                index += 1;
            }
            'C' => {
                let x1 = number(&tokens, index);
                let y1 = number(&tokens, index + 1);
                let x2 = number(&tokens, index + 2);
                let y2 = number(&tokens, index + 3);
                x = number(&tokens, index + 4);
                y = number(&tokens, index + 5);
                builder.cubic_bezier_to(at(x, y), at(x1, y1), at(x2, y2));
                index += 6;
            }
            _ => {
                index += 1;
            }
        }
    }
    builder.build().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_gradient_vectors_convert_to_css_angles() {
        // Straight down the screen is CSS angle 180 (to bottom).
        assert!((gradient_angle(0.0, 0.0, 0.0, 10.0) - 180.0).abs() < 0.01);
        // Straight right is CSS angle 90.
        assert!((gradient_angle(0.0, 0.0, 10.0, 0.0) - 90.0).abs() < 0.01);
        // Straight up is 0.
        assert!(gradient_angle(0.0, 10.0, 0.0, 0.0).abs() < 0.01);
    }

    #[test]
    fn path_parser_handles_moveto_lineto_close() {
        let path = build_path_with("M0 0L10 0L10 10Z", None, |x, y| point(px(x), px(y)));
        assert!(path.is_some());
    }

    #[test]
    fn path_parser_handles_horizontal_vertical_cubic() {
        let path = build_path_with("M20.1211 24.4946H26.8685", Some(3.5), |x, y| {
            point(px(x), px(y))
        });
        assert!(path.is_some());
        let cubic = build_path_with(
            "M10 11L16.606 17.606C16.6841 17.6841 16.6841 17.8107 16.606 17.8888L10 24.4948",
            None,
            |x, y| point(px(x), px(y)),
        );
        assert!(cubic.is_some());
        // The default artwork's dense H/V/C stream parses.
        let dense = build_path_with(default_shapes_d(), None, |x, y| point(px(x), px(y)));
        assert!(dense.is_some());
    }

    fn default_shapes_d() -> &'static str {
        "M24.6294 8.63696C26.2862 8.63705 27.6294 9.98016 27.6294 11.637V12.7825C27.6292 14.4391 26.2861 15.7824 24.6294 15.7825H23.4839C22.6519 15.7825 21.5454 16.3459 21.5454 17.1778V18.1573C21.5454 18.7757 22.216 19.1966 22.8345 19.1965H24.6294C26.2861 19.1965 27.6292 20.5398 27.6294 22.1965V23.9924C27.6292 25.6491 26.2861 26.9924 24.6294 26.9924H22.8345C21.1778 26.9924 19.8347 25.649 19.8345 23.9924V22.1965C19.8345 21.7148 19.4957 21.2327 19.014 21.2327H16.4792C15.7975 21.2327 15.3374 22.0061 15.3374 22.6877V23.8333C15.3373 25.49 13.9942 26.8333 12.3374 26.8333H11.1919C9.53509 26.8333 8.19198 25.49 8.19189 23.8333V22.6877C8.19189 21.0309 9.53504 19.6877 11.1919 19.6877H12.3374C13.1964 19.6877 14.3999 19.0959 14.3999 18.2369V16.0185C14.3999 14.9518 15.2646 14.0872 16.3312 14.0872H19.435C20.0596 14.0872 20.484 13.4071 20.4839 12.7825V11.637C20.4839 9.98011 21.827 8.63696 23.4839 8.63696H24.6294ZM13.4116 11.2468C13.4116 12.6882 12.2431 13.8567 10.8018 13.8567C9.36037 13.8567 8.19189 12.6882 8.19189 11.2468C8.19189 9.80544 9.36037 8.63696 10.8018 8.63696C12.2431 8.63696 13.4116 9.80544 13.4116 11.2468Z"
    }
}
