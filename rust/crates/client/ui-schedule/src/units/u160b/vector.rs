//! Small SVG-path renderer used by schedule-owned artwork.
//!
//! GPUI's `svg()` element intentionally loads through the application asset
//! source. These glyphs are inline React SVG rather than asset files in the
//! oracle, so this module preserves them as vector data and paints the same
//! path commands through GPUI's Lyon-backed path builder. It supports the SVG
//! commands present in the source artwork: M/L/H/V/C/S/Q/T/A/Z and their
//! relative forms.

use dsh_ui_prelude::gpui::{self, Hsla, PathBuilder, PathStyle, Window, point, px};
use lyon::tessellation::{LineCap, LineJoin, StrokeOptions};

/// One absolute path operation in SVG user units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathOp {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    QuadraticTo(f32, f32, f32, f32),
    ArcTo {
        rx: f32,
        ry: f32,
        x_rotation: f32,
        large_arc: bool,
        sweep: bool,
        x: f32,
        y: f32,
    },
    Close,
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text: text.as_bytes(),
            at: 0,
        }
    }

    fn skip_separators(&mut self) {
        while self
            .text
            .get(self.at)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b',')
        {
            self.at += 1;
        }
    }

    fn peek_command(&mut self) -> Option<u8> {
        self.skip_separators();
        self.text
            .get(self.at)
            .copied()
            .filter(|byte| byte.is_ascii_alphabetic())
    }

    fn command(&mut self) -> Option<u8> {
        let command = self.peek_command()?;
        self.at += 1;
        Some(command)
    }

    fn exhausted(&mut self) -> bool {
        self.skip_separators();
        self.at >= self.text.len()
    }

    fn number(&mut self) -> Option<f32> {
        self.skip_separators();
        let start = self.at;
        if matches!(self.text.get(self.at), Some(b'+') | Some(b'-')) {
            self.at += 1;
        }
        let mut digits = false;
        while self.text.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
            digits = true;
        }
        if self.text.get(self.at) == Some(&b'.') {
            self.at += 1;
            while self.text.get(self.at).is_some_and(u8::is_ascii_digit) {
                self.at += 1;
                digits = true;
            }
        }
        if !digits {
            self.at = start;
            return None;
        }
        if matches!(self.text.get(self.at), Some(b'e') | Some(b'E')) {
            let exponent = self.at;
            self.at += 1;
            if matches!(self.text.get(self.at), Some(b'+') | Some(b'-')) {
                self.at += 1;
            }
            let exponent_digits = self.at;
            while self.text.get(self.at).is_some_and(u8::is_ascii_digit) {
                self.at += 1;
            }
            if self.at == exponent_digits {
                self.at = exponent;
            }
        }
        std::str::from_utf8(&self.text[start..self.at])
            .ok()?
            .parse()
            .ok()
    }

    fn flag(&mut self) -> Option<bool> {
        self.skip_separators();
        let flag = match self.text.get(self.at) {
            Some(b'0') => false,
            Some(b'1') => true,
            _ => return None,
        };
        self.at += 1;
        Some(flag)
    }
}

fn is_command(command: u8, family: &[u8]) -> bool {
    family.contains(&command.to_ascii_uppercase())
}

/// Parse SVG path data into absolute operations. Malformed trailing input is
/// rejected rather than partially painted, matching the all-or-nothing nature
/// of an SVG attribute parse.
pub fn parse_path(data: &str) -> Option<Vec<PathOp>> {
    let mut parser = Parser::new(data);
    let mut ops = Vec::new();
    let mut command: Option<u8> = None;
    let mut x = 0.0;
    let mut y = 0.0;
    let mut start_x = 0.0;
    let mut start_y = 0.0;
    let mut last_cubic: Option<(f32, f32)> = None;
    let mut last_quadratic: Option<(f32, f32)> = None;
    let mut previous: Option<u8> = None;

    while !parser.exhausted() {
        if let Some(next) = parser.command() {
            command = Some(next);
        }
        let Some(raw_command) = command else {
            return None;
        };
        let upper = raw_command.to_ascii_uppercase();
        let relative = raw_command.is_ascii_lowercase();
        match upper {
            b'Z' => {
                ops.push(PathOp::Close);
                x = start_x;
                y = start_y;
                last_cubic = None;
                last_quadratic = None;
                command = None;
            }
            b'M' | b'L' => {
                let mut first = true;
                loop {
                    let (Some(mut nx), Some(mut ny)) = (parser.number(), parser.number()) else {
                        break;
                    };
                    if relative {
                        nx += x;
                        ny += y;
                    }
                    if upper == b'M' && first {
                        ops.push(PathOp::MoveTo(nx, ny));
                        start_x = nx;
                        start_y = ny;
                    } else {
                        ops.push(PathOp::LineTo(nx, ny));
                    }
                    x = nx;
                    y = ny;
                    first = false;
                    if parser.peek_command().is_some() {
                        break;
                    }
                }
                if first {
                    return None;
                }
                last_cubic = None;
                last_quadratic = None;
                if upper == b'M' {
                    command = Some(if relative { b'l' } else { b'L' });
                }
            }
            b'H' => {
                let mut consumed = false;
                while parser.peek_command().is_none() {
                    let Some(mut nx) = parser.number() else {
                        break;
                    };
                    if relative {
                        nx += x;
                    }
                    ops.push(PathOp::LineTo(nx, y));
                    x = nx;
                    consumed = true;
                }
                if !consumed {
                    return None;
                }
                last_cubic = None;
                last_quadratic = None;
            }
            b'V' => {
                let mut consumed = false;
                while parser.peek_command().is_none() {
                    let Some(mut ny) = parser.number() else {
                        break;
                    };
                    if relative {
                        ny += y;
                    }
                    ops.push(PathOp::LineTo(x, ny));
                    y = ny;
                    consumed = true;
                }
                if !consumed {
                    return None;
                }
                last_cubic = None;
                last_quadratic = None;
            }
            b'C' | b'S' => {
                let mut consumed = false;
                while parser.peek_command().is_none() {
                    let (c1x, c1y) = if upper == b'C' {
                        let (Some(mut c1x), Some(mut c1y)) = (parser.number(), parser.number())
                        else {
                            break;
                        };
                        if relative {
                            c1x += x;
                            c1y += y;
                        }
                        (c1x, c1y)
                    } else if previous.is_some_and(|previous| is_command(previous, b"CS")) {
                        let Some((control_x, control_y)) = last_cubic else {
                            break;
                        };
                        (2.0 * x - control_x, 2.0 * y - control_y)
                    } else {
                        (x, y)
                    };
                    let (Some(mut c2x), Some(mut c2y), Some(mut nx), Some(mut ny)) = (
                        parser.number(),
                        parser.number(),
                        parser.number(),
                        parser.number(),
                    ) else {
                        break;
                    };
                    if relative {
                        c2x += x;
                        c2y += y;
                        nx += x;
                        ny += y;
                    }
                    ops.push(PathOp::CubicTo(c1x, c1y, c2x, c2y, nx, ny));
                    x = nx;
                    y = ny;
                    last_cubic = Some((c2x, c2y));
                    last_quadratic = None;
                    consumed = true;
                    previous = Some(upper);
                }
                if !consumed {
                    return None;
                }
            }
            b'Q' | b'T' => {
                let mut consumed = false;
                while parser.peek_command().is_none() {
                    let (cx, cy) = if upper == b'Q' {
                        let (Some(mut cx), Some(mut cy)) = (parser.number(), parser.number())
                        else {
                            break;
                        };
                        if relative {
                            cx += x;
                            cy += y;
                        }
                        (cx, cy)
                    } else if previous.is_some_and(|previous| is_command(previous, b"QT")) {
                        let Some((control_x, control_y)) = last_quadratic else {
                            break;
                        };
                        (2.0 * x - control_x, 2.0 * y - control_y)
                    } else {
                        (x, y)
                    };
                    let (Some(mut nx), Some(mut ny)) = (parser.number(), parser.number()) else {
                        break;
                    };
                    if relative {
                        nx += x;
                        ny += y;
                    }
                    ops.push(PathOp::QuadraticTo(cx, cy, nx, ny));
                    x = nx;
                    y = ny;
                    last_quadratic = Some((cx, cy));
                    last_cubic = None;
                    consumed = true;
                    previous = Some(upper);
                }
                if !consumed {
                    return None;
                }
            }
            b'A' => {
                let mut consumed = false;
                while parser.peek_command().is_none() {
                    let (
                        Some(rx),
                        Some(ry),
                        Some(x_rotation),
                        Some(large_arc),
                        Some(sweep),
                        Some(mut nx),
                        Some(mut ny),
                    ) = (
                        parser.number(),
                        parser.number(),
                        parser.number(),
                        parser.flag(),
                        parser.flag(),
                        parser.number(),
                        parser.number(),
                    )
                    else {
                        break;
                    };
                    if relative {
                        nx += x;
                        ny += y;
                    }
                    ops.push(PathOp::ArcTo {
                        rx,
                        ry,
                        x_rotation,
                        large_arc,
                        sweep,
                        x: nx,
                        y: ny,
                    });
                    x = nx;
                    y = ny;
                    consumed = true;
                }
                if !consumed {
                    return None;
                }
                last_cubic = None;
                last_quadratic = None;
            }
            _ => return None,
        }
        previous = Some(upper);
    }
    Some(ops)
}

fn build_path(
    ops: &[PathOp],
    at: impl Fn(f32, f32) -> gpui::Point<gpui::Pixels> + Copy,
    scale: (f32, f32),
    stroke_width: Option<f32>,
) -> Result<gpui::Path<gpui::Pixels>, dsh_prelude::anyhow::Error> {
    let mut builder = match stroke_width {
        Some(width) => {
            let options = StrokeOptions::default()
                .with_line_width(width)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);
            PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options))
        }
        None => PathBuilder::fill(),
    };
    for op in ops {
        match *op {
            PathOp::MoveTo(x, y) => builder.move_to(at(x, y)),
            PathOp::LineTo(x, y) => builder.line_to(at(x, y)),
            PathOp::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                builder.cubic_bezier_to(at(x, y), at(c1x, c1y), at(c2x, c2y));
            }
            PathOp::QuadraticTo(cx, cy, x, y) => {
                builder.curve_to(at(x, y), at(cx, cy));
            }
            PathOp::ArcTo {
                rx,
                ry,
                x_rotation,
                large_arc,
                sweep,
                x,
                y,
            } => {
                builder.arc_to(
                    point(px(rx * scale.0), px(ry * scale.1)),
                    px(x_rotation),
                    large_arc,
                    sweep,
                    at(x, y),
                );
            }
            PathOp::Close => builder.close(),
        }
    }
    builder.build()
}

/// One shape of an inline SVG, in SVG user units.
#[derive(Clone, Copy, Debug)]
pub struct VectorShape {
    pub data: &'static str,
    /// Fill color. `None` reproduces the oracle root's `fill="none"`.
    pub fill: Option<Hsla>,
    /// Stroke width in user units and its color.
    pub stroke: Option<(f32, Hsla)>,
}

/// Paint shapes scaled from a view box into the element bounds.
pub fn paint_vector_shapes(
    bounds: gpui::Bounds<gpui::Pixels>,
    view_box: (f32, f32),
    shapes: &[VectorShape],
    window: &mut Window,
) {
    let scale_x = f32::from(bounds.size.width) / view_box.0;
    let scale_y = f32::from(bounds.size.height) / view_box.1;
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let at = move |x: f32, y: f32| point(px(origin_x + x * scale_x), px(origin_y + y * scale_y));
    for shape in shapes {
        let Some(ops) = parse_path(shape.data) else {
            continue;
        };
        if let Some(fill) = shape.fill {
            if let Ok(path) = build_path(&ops, at, (scale_x, scale_y), None) {
                window.paint_path(path, fill);
            }
        }
        if let Some((width, color)) = shape.stroke {
            let width = width * (scale_x + scale_y) * 0.5;
            if let Ok(path) = build_path(&ops, at, (scale_x, scale_y), Some(width)) {
                window.paint_path(path, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_moveto_implicit_lineto_and_close() {
        let ops = parse_path("M1 2 3 4L5 6Z").unwrap();
        assert_eq!(
            ops,
            vec![
                PathOp::MoveTo(1.0, 2.0),
                PathOp::LineTo(3.0, 4.0),
                PathOp::LineTo(5.0, 6.0),
                PathOp::Close,
            ],
        );
    }

    #[test]
    fn parses_relative_curves_and_arcs() {
        let ops = parse_path("m1 1c1 0 2 1 2 2s-1 2-2 2a2 2 0 0 1-2-2z").unwrap();
        assert!(matches!(ops[1], PathOp::CubicTo(..)));
        assert!(matches!(ops[2], PathOp::CubicTo(..)));
        assert!(matches!(ops[3], PathOp::ArcTo { .. }));
    }

    #[test]
    fn parses_artwork_paths_used_by_this_package() {
        for data in [
            "M1.4 5.6H12.6",
            "M4.4 1.4V3.6M9.6 1.4V3.6",
            "M5 14A5 5 0 0 1 15 14Z",
            "M10.43 8.12A3 3 0 1 0 6.62 10.37",
            "M163.819 97.9382C163.819 126.572 144.48 135.329 115.847 135.329C87.2129 135.329 60.1276 126.572 60.1276 97.9382C60.1276 69.3047 101.003 46.0927 129.637 46.0927C158.27 46.0927 163.819 69.3047 163.819 97.9382Z",
        ] {
            assert!(parse_path(data).is_some(), "{data}");
        }
    }
}
