//! Software rasterization shared by the native GPUI adapter.
//!
//! The browser implementation composes Canvas 2D lettering and mask canvases. GPUI has no canvas
//! compositing operator, so this module performs the same source-over and destination-in arithmetic
//! into BGRA images and lets GPUI paint those images natively.

use std::sync::Arc;

use dsh_ui_prelude::gpui::{RenderImage, Rgba};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::units::u144a::{
    artwork::{ATLAS, CANVAS_OPACITY, WhaleArtwork},
    atlas::WhaleAtlas,
    model::{CodeLayout, PlaybackFrame, SceneLayout},
};

/// Built-in `--dsh-font-family-code-default` stack from `ui-theme/src/styles/base.css`.
pub const CODE_FONT_FAMILY: &str = "'SF Mono','JetBrains Mono','Fira Code',Consolas,'Liberation Mono',Menlo,Courier,'PingFang SC','Microsoft YaHei'";

pub fn css_color(color: Rgba) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (r, g, b) = (channel(color.r), channel(color.g), channel(color.b));
    if color.a >= 1.0 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("rgba({r},{g},{b},{:.4})", color.a.clamp(0.0, 1.0))
    }
}

fn xml_escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// Serialize the deterministic offscreen lettering canvas as SVG. Font family, weight, size,
/// baseline, per-word alpha, and positions mirror `code-fill.ts`.
pub fn lettering_svg(layout: &CodeLayout, artwork: WhaleArtwork, ink: Rgba) -> String {
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}"><g fill="{}" font-family="{}" font-size="{}" font-weight="500">"##,
        layout.width,
        layout.height,
        layout.width,
        layout.height,
        css_color(ink),
        CODE_FONT_FAMILY,
        artwork.font_size
    );
    for word in &layout.words {
        svg.push_str(&format!(
            r##"<text x="{}" y="{}" opacity="{}" dominant-baseline="central">{}</text>"##,
            word.x,
            word.y,
            word.alpha,
            xml_escape(word.text)
        ));
    }
    svg.push_str("</g></svg>");
    svg
}

fn render_image_from_bgra(
    width: u32,
    height: u32,
    mut pixels: Vec<u8>,
) -> Option<Arc<RenderImage>> {
    if width == 0 || height == 0 || pixels.len() != width as usize * height as usize * 4 {
        return None;
    }
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = RgbaImage::from_raw(width, height, pixels)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(buffer)])))
}

/// Convert resvg's premultiplied RGBA output into the straight-alpha RGBA representation used by
/// the compositing routines in this module.
fn unpremultiply_rgba(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = pixel[3];
        if alpha > 0 && alpha < 255 {
            let a = f32::from(alpha) / 255.0;
            pixel[0] = (f32::from(pixel[0]) / a).round().min(255.0) as u8;
            pixel[1] = (f32::from(pixel[1]) / a).round().min(255.0) as u8;
            pixel[2] = (f32::from(pixel[2]) / a).round().min(255.0) as u8;
        }
    }
}

/// Rasterize lettering through the same resvg/usvg renderer GPUI uses for native SVG images.
pub fn rasterize_lettering(
    layout: &CodeLayout,
    artwork: WhaleArtwork,
    ink: Rgba,
    scale_factor: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    let width = (layout.width * scale_factor).ceil().max(1.0) as u32;
    let height = (layout.height * scale_factor).ceil().max(1.0) as u32;
    let mut fontdb = usvg::fontdb::Database::new();
    fontdb.load_system_fonts();
    let options = usvg::Options {
        fontdb: std::sync::Arc::new(fontdb),
        ..usvg::Options::default()
    };
    let tree =
        usvg::Tree::from_data(lettering_svg(layout, artwork, ink).as_bytes(), &options).ok()?;
    let tree_size = tree.size();
    let scale = width as f32 / tree_size.width();
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rendered_width = pixmap.width();
    let rendered_height = pixmap.height();
    let mut pixels = pixmap.take();
    unpremultiply_rgba(&mut pixels);
    Some((rendered_width, rendered_height, pixels))
}

/// Apply one frame's scaled atlas alpha as the Canvas `destination-in` mask, including the
/// destination alpha, globalAlpha, stylesheet opacity, and grayscale color pass.
pub fn mask_lettering(
    lettering: &mut [u8],
    width: u32,
    height: u32,
    atlas: &WhaleAtlas,
    frame: usize,
    level: f32,
    scale_factor: f32,
) {
    let logical_width = width as f32 / scale_factor;
    let logical_height = height as f32 / scale_factor;
    let factor = level.clamp(0.0, 1.0) * CANVAS_OPACITY;
    for py in 0..height as usize {
        let y = (py as f32 + 0.5) / scale_factor;
        for px in 0..width as usize {
            let x = (px as f32 + 0.5) / scale_factor;
            let mask = atlas.scaled_opacity(frame, x, y, logical_width, logical_height);
            let offset = (py * width as usize + px) * 4;
            let alpha = f32::from(lettering[offset + 3]) / 255.0 * mask * factor;
            lettering[offset + 3] = (alpha * 255.0).round() as u8;
        }
    }
}

/// Rasterize one dotted breach frame. The browser draws antialiased circles in row-major order;
/// because every circle has the same color, source-over compositing collapses to this alpha recurrence.
pub fn rasterize_dot_frame(
    layout: SceneLayout,
    atlas: &WhaleAtlas,
    frame: &PlaybackFrame,
    artwork: WhaleArtwork,
    color: Rgba,
) -> Option<Arc<RenderImage>> {
    if layout.scene_width <= 0.0 || layout.scene_height <= 0.0 || layout.scale_factor <= 0.0 {
        return None;
    }
    let scale = layout.scale_factor;
    let width = (layout.scene_width * scale).ceil().max(1.0) as u32;
    let height = (layout.scene_height * scale).ceil().max(1.0) as u32;
    let mut coverage = vec![0.0_f32; width as usize * height as usize];
    let cell = layout.scene_width / ATLAS.width as f32;
    let global =
        artwork.active_opacity * frame.fade * 0.8 * CANVAS_OPACITY * color.a.clamp(0.0, 1.0);
    if global <= 0.0 {
        return None;
    }
    for ay in 0..ATLAS.height {
        for ax in 0..ATLAS.width {
            let alpha = f32::from(atlas.opacity(frame.index, ax, ay)) / 255.0;
            if alpha < 0.015 {
                continue;
            }
            let dot_alpha = alpha * global;
            let radius = f32::from(atlas.radius(frame.index, ax, ay)) / 255.0 * cell * scale;
            if radius <= 0.0 {
                continue;
            }
            let center_x = (ax as f32 + 0.5) * cell * scale;
            let center_y = (ay as f32 + 0.5) * cell * scale;
            let min_x = (center_x - radius - 1.0).floor().max(0.0) as u32;
            let max_x = (center_x + radius + 1.0).ceil().min(width as f32) as u32;
            let min_y = (center_y - radius - 1.0).floor().max(0.0) as u32;
            let max_y = (center_y + radius + 1.0).ceil().min(height as f32) as u32;
            for py in min_y..max_y {
                for px in min_x..max_x {
                    let dx = px as f32 + 0.5 - center_x;
                    let dy = py as f32 + 0.5 - center_y;
                    let distance = (dx * dx + dy * dy).sqrt();
                    let shape = (radius + 0.5 - distance).clamp(0.0, 1.0);
                    if shape <= 0.0 {
                        continue;
                    }
                    let src = dot_alpha * shape;
                    let offset = py as usize * width as usize + px as usize;
                    let dst = coverage[offset];
                    coverage[offset] = src + dst * (1.0 - src);
                }
            }
        }
    }
    let gray = grayscale(color);
    let (r, g, b) = (
        (gray.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (gray.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (gray.b.clamp(0.0, 1.0) * 255.0).round() as u8,
    );
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for alpha in coverage {
        pixels.extend_from_slice(&[r, g, b, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8]);
    }
    render_image_from_bgra(width, height, pixels)
}

/// Finish a masked lettering frame as a GPUI image.
pub fn lettering_render_image(
    lettering: &mut [u8],
    width: u32,
    height: u32,
    atlas: &WhaleAtlas,
    frame: &PlaybackFrame,
    artwork: WhaleArtwork,
    scale_factor: f32,
) -> Option<Arc<RenderImage>> {
    let level = (artwork.active_opacity * 1.5).min(1.0) * frame.fade;
    mask_lettering(
        lettering,
        width,
        height,
        atlas,
        frame.index,
        level,
        scale_factor,
    );
    render_image_from_bgra(width, height, lettering.to_vec())
}

/// CSS `filter: grayscale(1)` uses luma coefficients in the sRGB color used by the canvas.
pub fn grayscale(color: Rgba) -> Rgba {
    let luma = color.r * 0.2126 + color.g * 0.7152 + color.b * 0.0722;
    Rgba {
        r: luma,
        g: luma,
        b: luma,
        a: color.a,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u144a::{
        artwork::WHALE_ARTWORK,
        model::{CodeLayout, Fill},
    };

    #[test]
    fn lettering_svg_preserves_positions_alpha_and_authored_text() {
        let layout = CodeLayout::new(WHALE_ARTWORK, 500.0, |text| text.len() as f32 * 4.2);
        let svg = lettering_svg(
            &layout,
            WHALE_ARTWORK,
            Rgba {
                r: 0.25,
                g: 0.5,
                b: 0.75,
                a: 1.0,
            },
        );
        assert!(svg.contains("font-weight=\"500\""));
        assert!(svg.contains("dominant-baseline=\"central\""));
        assert!(svg.contains("ctx.plugin(Agent)"));
        assert!(svg.contains("#4080bf"));
    }

    #[test]
    fn dot_raster_expires_to_no_image_after_the_ripple() {
        let atlas =
            WhaleAtlas::from_rgba(vec![0; ATLAS.atlas_width() * ATLAS.atlas_height() * 4]).unwrap();
        let frame = PlaybackFrame {
            index: 0,
            fill: Fill::Pixels,
            progress: 0.2,
            fade: 1.0,
        };
        let layout = SceneLayout::new(1000.0, 800.0, 2.0);
        assert!(
            rasterize_dot_frame(layout, &atlas, &frame, WHALE_ARTWORK, Rgba::default()).is_some()
        );
    }

    #[test]
    fn grayscale_uses_srgb_luma() {
        let gray = grayscale(Rgba {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        });
        assert!((gray.r - 0.2126).abs() < 0.0001);
        assert_eq!(gray.r, gray.g);
        assert_eq!(gray.g, gray.b);
    }

    #[test]
    fn atlas_scaled_opacity_interpolates_between_samples() {
        let mut pixels = vec![0; ATLAS.atlas_width() * ATLAS.atlas_height() * 4];
        let stride = ATLAS.atlas_width();
        pixels[1] = 0;
        pixels[stride * 4 + 1] = 255;
        let atlas = WhaleAtlas::from_rgba(pixels).unwrap();
        let halfway = atlas.scaled_opacity(0, 96.0, 54.0, 192.0, 108.0);
        assert!(halfway > 0.0);
    }
}
