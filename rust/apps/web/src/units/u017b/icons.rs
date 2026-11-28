//! Install-icon document rewriting and rasterization from `apps/web/scripts/render-app-icons.ts`.

use std::error::Error;
use std::fmt::{Display, Formatter};

use dsh_prelude::serde::{Deserialize, Serialize};
use image::ImageEncoder;

/// Repository-relative vector source owned by the desktop application.
pub const TILE_SOURCE: &str = "apps/desktop/resources/icon.svg";
/// Repository-relative directory the generated PNGs are committed to.
pub const ICON_OUTPUT_DIRECTORY: &str = "apps/web/public/";
/// Tile edge in source units; every render density is expressed against it.
pub const TILE_EDGE: u32 = 1024;
/// Corner radius in source units, matching the macOS tile.
pub const TILE_CORNER_RADIUS: u32 = 230;
/// Tile inset in the source canvas: the drop shadow occupies the surrounding band.
pub const TILE_INSET_X: u32 = 40;
pub const TILE_INSET_Y: u32 = 32;
/// Tile centre in source units, the fixed point of the maskable scale.
pub const TILE_CENTER_X: u32 = TILE_INSET_X + TILE_EDGE / 2;
pub const TILE_CENTER_Y: u32 = TILE_INSET_Y + TILE_EDGE / 2;
/// Density at which the source's own 1:1 scale renders.
pub const SOURCE_DENSITY: u32 = 72;
/// Samples per output pixel along each axis before reduction.
pub const RENDER_SCALE: u32 = 4;
/// Fraction of a maskable icon the artwork keeps.
pub const MASKABLE_ARTWORK_SCALE: f64 = 0.82;
/// Radius a platform mask is guaranteed to show, as a fraction of the icon edge.
pub const MASKABLE_SAFE_RADIUS_RATIO: f64 = 0.4;

const TILE_SHADOW_GROUP: &str = r#"<g filter="url(#filter0_d_1637_371)">"#;
const TILE_ARTWORK_GROUP: &str = r#"<g filter="url(#filter1_ddi_1637_371)">"#;

/// Target rendering of one committed install icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppIconKind {
    Rounded,
    Tile,
    Maskable,
}

/// One committed install icon: the manifest or link member it serves and its edge in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppIconVariant {
    /// File name inside `public/`.
    pub file: &'static str,
    /// Square edge in pixels.
    pub size: u32,
    /// Target rendering; `tile` is an opaque square for system masking.
    pub kind: AppIconKind,
}

/// Install icons the Web application ships, in declaration order.
pub const APP_ICON_VARIANTS: &[AppIconVariant] = &[
    AppIconVariant {
        file: "icon-192.png",
        size: 192,
        kind: AppIconKind::Rounded,
    },
    AppIconVariant {
        file: "icon-512.png",
        size: 512,
        kind: AppIconKind::Rounded,
    },
    AppIconVariant {
        file: "icon-maskable-512.png",
        size: 512,
        kind: AppIconKind::Maskable,
    },
    AppIconVariant {
        file: "apple-touch-icon.png",
        size: 180,
        kind: AppIconKind::Tile,
    },
];

/// Failures produced while rewriting or rasterizing install artwork.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppIconError(pub String);

impl Display for AppIconError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl Error for AppIconError {}

fn document_error(message: &'static str) -> AppIconError {
    AppIconError(message.into())
}

fn format_js_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// The cropped 1:1 root every variant shares, at the tile's own square extent.
pub fn cropped_root() -> String {
    format!(
        "<svg width=\"{TILE_EDGE}\" height=\"{TILE_EDGE}\" viewBox=\"{TILE_INSET_X} {TILE_INSET_Y} {TILE_EDGE} {TILE_EDGE}\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\">"
    )
}

/// A scale about the tile centre, so a masked crop stays symmetric.
pub fn about_center(scale: f64) -> String {
    format!(
        "translate({TILE_CENTER_X} {TILE_CENTER_Y}) scale({}) translate(-{TILE_CENTER_X} -{TILE_CENTER_Y})",
        format_js_number(scale)
    )
}

fn find_svg_root_end(source: &str) -> Option<usize> {
    if !source.starts_with("<svg") {
        return None;
    }
    source.find('>').map(|index| index + 1)
}

fn find_defs_opening(source: &str) -> Option<(usize, usize)> {
    let mut search = 0;
    while let Some(relative) = source.get(search..)?.find("<defs") {
        let start = search + relative;
        let end = source.get(start..)?.find('>').map(|end| start + end + 1)?;
        // The TypeScript regexp is /<defs(?:\s[^>]*)?>/: whitespace is required
        // before attributes, while a bare <defs> is also accepted.
        let inside = &source[start + 5..end - 1];
        if inside.is_empty() || inside.starts_with(char::is_whitespace) {
            return Some((start, end));
        }
        search = end;
    }
    None
}

/// Replace the source root so the icon canvas is exactly the tile.
pub fn reparent(source: &str, tile_group: Option<&str>) -> Result<String, AppIconError> {
    let trimmed = source.trim();
    let root_end = find_svg_root_end(trimmed)
        .ok_or_else(|| document_error("app icons: the tile source has no root element"))?;
    if !trimmed.contains(TILE_SHADOW_GROUP) {
        return Err(document_error(
            "app icons: the tile source has no shadowed tile group",
        ));
    }
    if !trimmed.contains(TILE_ARTWORK_GROUP) {
        return Err(document_error(
            "app icons: the tile source has no artwork group",
        ));
    }
    if find_defs_opening(trimmed).is_none() {
        return Err(document_error(
            "app icons: the tile source has no definitions element",
        ));
    }
    let tile_group = tile_group.unwrap_or("<g>");
    Ok(format!(
        "{}{}",
        cropped_root(),
        trimmed[root_end..].replacen(TILE_SHADOW_GROUP, tile_group, 1)
    ))
}

/// Rewrite the tile source so the icon canvas is exactly the tile.
pub fn tile_document(source: &str) -> Result<String, AppIconError> {
    reparent(source, None)
}

/// Round the generic install tile for launchers that display it without a mask.
pub fn rounded_document(source: &str) -> Result<String, AppIconError> {
    let reparented = reparent(source, Some(r#"<g clip-path="url(#install-tile-clip)">"#))?;
    let Some((_, defs_end)) = find_defs_opening(&reparented) else {
        return Err(document_error(
            "app icons: the tile source has no definitions element",
        ));
    };
    let clip = format!(
        "<clipPath id=\"install-tile-clip\"><rect x=\"{TILE_INSET_X}\" y=\"{TILE_INSET_Y}\" width=\"{TILE_EDGE}\" height=\"{TILE_EDGE}\" rx=\"{TILE_CORNER_RADIUS}\"/></clipPath>"
    );
    Ok(format!(
        "{}{}{}",
        &reparented[..defs_end],
        clip,
        &reparented[defs_end..]
    ))
}

/// Rewrite the tile source into a maskable icon.
pub fn maskable_document(source: &str) -> Result<String, AppIconError> {
    let relocated = reparent(source, None)?;
    let replacement = format!(
        "{} transform=\"{}\">",
        &TILE_ARTWORK_GROUP[..TILE_ARTWORK_GROUP.len() - 1],
        about_center(MASKABLE_ARTWORK_SCALE)
    );
    Ok(relocated.replacen(TILE_ARTWORK_GROUP, &replacement, 1))
}

/// Select the rewritten SVG document for one icon kind.
pub fn document_for_variant(source: &str, kind: AppIconKind) -> Result<String, AppIconError> {
    match kind {
        AppIconKind::Rounded => rounded_document(source),
        AppIconKind::Tile => tile_document(source),
        AppIconKind::Maskable => maskable_document(source),
    }
}

/// Rasterization inputs exactly matching the two-stage sharp pipeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconRenderPlan {
    /// Square intermediate raster edge in physical pixels.
    pub render_size: u32,
    /// SVG density used by the first raster pass.
    pub density: f64,
    /// Final square PNG edge.
    pub output_size: u32,
}

/// Compute the source's density-independent two-pass raster plan.
pub fn render_plan(size: u32) -> IconRenderPlan {
    let render_size = TILE_EDGE.max(size * RENDER_SCALE);
    IconRenderPlan {
        render_size,
        density: SOURCE_DENSITY as f64 * render_size as f64 / TILE_EDGE as f64,
        output_size: size,
    }
}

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

/// Rasterize one rewritten document at a square edge.
///
/// The TypeScript build script uses sharp. The native implementation uses the
/// resvg/usvg renderer already used by the GPUI product for SVG artwork, then
/// performs the same explicit Lanczos3 reduction and PNG emission.
pub fn render_png(document: &str, size: u32) -> Result<Vec<u8>, AppIconError> {
    if size == 0 {
        return Err(AppIconError("app icons: size must be positive".into()));
    }
    let plan = render_plan(size);
    let mut fontdb = usvg::fontdb::Database::new();
    fontdb.load_system_fonts();
    let options = usvg::Options {
        fontdb: std::sync::Arc::new(fontdb),
        dpi: plan.density as f32,
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_data(document.as_bytes(), &options)
        .map_err(|error| AppIconError(format!("app icons: SVG rasterization failed: {error}")))?;
    let tree_size = tree.size();
    let scale = plan.render_size as f32 / tree_size.width().max(f32::EPSILON);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(plan.render_size, plan.render_size)
        .ok_or_else(|| AppIconError("app icons: intermediate raster allocation failed".into()))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut pixels = pixmap.take();
    unpremultiply_rgba(&mut pixels);
    let raster = image::RgbaImage::from_raw(plan.render_size, plan.render_size, pixels)
        .ok_or_else(|| AppIconError("app icons: intermediate raster is malformed".into()))?;
    let resized =
        image::imageops::resize(&raster, size, size, image::imageops::FilterType::Lanczos3);
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            resized.as_raw(),
            size,
            size,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| AppIconError(format!("app icons: PNG encoding failed: {error}")))?;
    Ok(png)
}

/// One rendered install icon and its variant metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedAppIcon {
    pub variant: AppIconVariant,
    pub png: Vec<u8>,
}

/// Render every install icon from the tile source, in declaration order.
pub fn render_app_icons_blocking(source: &str) -> Result<Vec<RenderedAppIcon>, AppIconError> {
    APP_ICON_VARIANTS
        .iter()
        .copied()
        .map(|variant| {
            let document = document_for_variant(source, variant.kind)?;
            let png = render_png(&document, variant.size)?;
            Ok(RenderedAppIcon { variant, png })
        })
        .collect()
}

/// Async equivalent of the TypeScript `Promise.all` renderer. Variants are
/// independent CPU rasterizations and are scheduled concurrently.
pub async fn render_app_icons(source: &str) -> Result<Vec<RenderedAppIcon>, AppIconError> {
    let mut tasks = Vec::with_capacity(APP_ICON_VARIANTS.len());
    for variant in APP_ICON_VARIANTS.iter().copied() {
        let owned = source.to_owned();
        tasks.push(dsh_prelude::tokio::task::spawn_blocking(move || {
            let document = document_for_variant(&owned, variant.kind)?;
            let png = render_png(&document, variant.size)?;
            Ok(RenderedAppIcon { variant, png })
        }));
    }
    let mut rendered = Vec::with_capacity(tasks.len());
    for task in tasks {
        rendered.push(
            task.await.map_err(|error| {
                AppIconError(format!("app icons: raster task failed: {error}"))
            })??,
        );
    }
    Ok(rendered)
}

/// Format the exact completion line printed by the TypeScript script.
pub fn app_icons_completion_message(files: &[&str], output_directory: &str) -> String {
    format!(
        "app icons: wrote {} to {}",
        files.join(", "),
        output_directory
    )
}

/// Script entry behavior: read the tile, render every variant, write each PNG
/// beside the public assets, and return the exact completion message.
pub async fn write_app_icons(
    tile_source: impl AsRef<std::path::Path>,
    output_directory: impl AsRef<std::path::Path>,
) -> Result<String, AppIconError> {
    let tile_source = tile_source.as_ref();
    let output_directory = output_directory.as_ref();
    let source = dsh_prelude::tokio::fs::read_to_string(tile_source)
        .await
        .map_err(|error| {
            AppIconError(format!(
                "app icons: cannot read {}: {error}",
                tile_source.display()
            ))
        })?;
    let icons = render_app_icons(&source).await?;
    let mut writes = Vec::with_capacity(icons.len());
    for icon in &icons {
        let path = output_directory.join(icon.variant.file);
        let png = icon.png.clone();
        writes.push(dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::fs::write(&path, png)
                .await
                .map_err(|error| {
                    AppIconError(format!(
                        "app icons: cannot write {}: {error}",
                        path.display()
                    ))
                })
        }));
    }
    for write in writes {
        write
            .await
            .map_err(|error| AppIconError(format!("app icons: write task failed: {error}")))??;
    }
    let files: Vec<&str> = icons.iter().map(|icon| icon.variant.file).collect();
    Ok(app_icons_completion_message(
        &files,
        &output_directory.to_string_lossy(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = concat!(
        "<svg width=\"1104\" height=\"1104\" viewBox=\"0 0 1104 1104\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\">",
        "<defs><linearGradient id=\"paint\"/></defs>",
        "<g filter=\"url(#filter0_d_1637_371)\"><rect width=\"1024\" height=\"1024\"/>",
        "<g filter=\"url(#filter1_ddi_1637_371)\"><path d=\"M0 0\"/></g></g></svg>"
    );

    #[test]
    fn rewrites_the_three_icon_documents_exactly() {
        let tile = tile_document(SOURCE).unwrap();
        assert!(
            tile.starts_with("<svg width=\"1024\" height=\"1024\" viewBox=\"40 32 1024 1024\"")
        );
        assert!(tile.contains("<g><rect"));
        assert!(!tile.contains("install-tile-clip"));

        let rounded = rounded_document(SOURCE).unwrap();
        assert!(rounded.contains("<g clip-path=\"url(#install-tile-clip)\"><rect"));
        assert!(rounded.contains("<clipPath id=\"install-tile-clip\"><rect x=\"40\" y=\"32\" width=\"1024\" height=\"1024\" rx=\"230\"/></clipPath>"));

        let maskable = maskable_document(SOURCE).unwrap();
        assert!(maskable.contains("<g filter=\"url(#filter1_ddi_1637_371)\" transform=\"translate(552 544) scale(0.82) translate(-552 -544)\">"));
    }

    #[test]
    fn malformed_sources_fail_with_the_script_messages() {
        assert_eq!(
            tile_document("").unwrap_err().to_string(),
            "app icons: the tile source has no root element"
        );
    }

    #[test]
    fn completion_message_is_exact() {
        assert_eq!(
            app_icons_completion_message(&["icon-192.png", "icon-512.png"], "/x/public/"),
            "app icons: wrote icon-192.png, icon-512.png to /x/public/"
        );
    }

    #[test]
    fn render_plan_preserves_supersampling_density() {
        assert_eq!(
            render_plan(192),
            IconRenderPlan {
                render_size: 1024,
                density: 72.0,
                output_size: 192,
            }
        );
        assert_eq!(render_plan(512).render_size, 2048);
    }

    #[test]
    fn rasterizes_a_png_at_the_requested_square_edge() {
        let png = render_png(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024"><rect width="1024" height="1024" fill="#123456"/></svg>"##,
            32,
        )
        .unwrap();
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap();
        assert_eq!(decoded.width(), 32);
        assert_eq!(decoded.height(), 32);
    }
}
