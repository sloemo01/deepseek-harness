//! Embedded icon and plugin artwork. SVG bytes are retained verbatim from the
//! design export; GPUI receives each SVG as an independent document, so ids are
//! instance-scoped before rasterization rather than document-global.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use dsh_ui_prelude::gpui::{self, Image, ImageFormat, Img, prelude::*, px};

pub use crate::units::u129a::generated_code_artwork::{
    CODE_FILE_ARTWORK, CODE_FILE_ICON_ID_TOKEN, artwork_for,
};

static ARTWORK_INSTANCE: AtomicU64 = AtomicU64::new(0);

fn instance_id() -> String {
    format!(
        "dsh_plugin_art_{:x}",
        ARTWORK_INSTANCE.fetch_add(1, Ordering::Relaxed)
    )
}

/// Render SVG bytes as an independent GPUI image at exact square geometry.
pub fn svg_image(svg: String, size: f32) -> Img {
    gpui::img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        svg.into_bytes(),
    )))
    .size(px(size))
    .flex_none()
}

/// Substitute the exported instance token used by detailed code-file artwork.
pub fn instantiate_code_file_artwork(markup: &str, instance: &str) -> String {
    markup.replace(CODE_FILE_ICON_ID_TOKEN, instance)
}

fn weighted_svg(paths: &str, size: f32, stroke_width: f32) -> String {
    format!(
        "<svg width=\"{size}\" height=\"{size}\" viewBox=\"0 0 16 16\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" stroke-width=\"{stroke_width}\">{paths}</svg>"
    )
}

/// Conversation geometry — the chat bubble around two text lines — matching `queue-outline`.
pub fn chat_lines_outline_artwork(size: f32, stroke_width: f32) -> String {
    weighted_svg(
        "<path vector-effect=\"non-scaling-stroke\" d=\"M5 6.75H11\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M5 9H8\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M2.37067 11.2497C1.5872 9.89252 1.32042 8.29798 1.61945 6.7597C1.91847 5.22141 2.76317 3.84293 3.99801 2.87809C5.23285 1.91325 6.7747 1.427 8.33964 1.50888C9.90458 1.59076 11.3873 2.23526 12.5147 3.32369C13.6422 4.41232 14.3384 5.8717 14.4751 7.43304C14.6118 8.99438 14.1797 10.5525 13.2585 11.8205C12.3372 13.0885 10.9889 13.9809 9.4617 14.3334C8.18666 14.6277 6.8587 14.529 5.64964 14.0601C5.17095 13.8745 4.76937 13.4929 4.26509 13.3963C3.67389 13.2832 2.95232 13.5595 2.0377 14.3334\" stroke=\"currentColor\"/>",
        size,
        stroke_width,
    )
}

/// Globe geometry matching the `globe-outline` product glyph.
pub fn globe_outline_artwork(size: f32, stroke_width: f32) -> String {
    weighted_svg(
        "<path vector-effect=\"non-scaling-stroke\" d=\"M7.99986 14.0887C11.3626 14.0887 14.0886 11.3627 14.0886 7.99998C14.0886 4.63727 11.3626 1.91125 7.99986 1.91125C4.63715 1.91125 1.91113 4.63727 1.91113 7.99998C1.91113 11.3627 4.63715 14.0887 7.99986 14.0887Z\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M2.34619 8H13.6538\" stroke=\"currentColor\" stroke-linecap=\"square\"/><path vector-effect=\"non-scaling-stroke\" d=\"M7.99976 14.0889C9.23509 14.0889 10.1743 11.3629 10.1743 8.00006C10.1743 4.63739 9.23509 1.91138 7.99976 1.91138\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M7.99973 14.0889C6.76445 14.0889 5.8252 11.3629 5.8252 8.00006C5.8252 4.63739 6.76445 1.91138 7.99973 1.91138\" stroke=\"currentColor\"/>",
        size,
        stroke_width,
    )
}

/// Code-bracket geometry matching the `inspect-outline` product glyph.
pub fn code_brackets_artwork(size: f32, stroke_width: f32) -> String {
    weighted_svg(
        "<path vector-effect=\"non-scaling-stroke\" d=\"M4.67398 4.25061L1.36094 7.86484C1.29085 7.9413 1.29085 8.05866 1.36094 8.13513L4.67398 11.7494\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M11.3262 4.25061L14.6392 7.86484C14.7093 7.9413 14.7093 8.05866 14.6392 8.13513L11.3262 11.7494\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M9.56222 3.62573L6.43774 12.3743\" stroke=\"currentColor\"/>",
        size,
        stroke_width,
    )
}

/// Document-browse geometry matching the `browse-outline` product glyph.
pub fn browse_outline_artwork(size: f32, stroke_width: f32) -> String {
    weighted_svg(
        "<path vector-effect=\"non-scaling-stroke\" d=\"M4.9375 5.90295H11.0625\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M4.9375 9.02991H8.27841\" stroke=\"currentColor\"/><path d=\"M12.5 1.32617C13.3039 1.32617 14 1.95171 14 2.77637V13.2246C13.9996 14.0489 13.3036 14.6738 12.5 14.6738H3.5C2.69637 14.6738 2.00042 14.0489 2 13.2246V2.77637C2 1.95171 2.69613 1.32617 3.5 1.32617H12.5ZM3.5 2.32617C3.1993 2.32617 3 2.55186 3 2.77637V13.2246C3.00044 13.4489 3.19963 13.6738 3.5 13.6738H12.5C12.8004 13.6738 12.9996 13.4489 13 13.2246V2.77637C13 2.55186 12.8007 2.32617 12.5 2.32617H3.5Z\" fill=\"currentColor\"/>",
        size,
        stroke_width,
    )
}

/// Closed-folder geometry matching the `folder-close` product glyph.
pub fn folder_close_artwork(size: f32, stroke_width: f32) -> String {
    weighted_svg(
        "<path vector-effect=\"non-scaling-stroke\" d=\"M1.50439 3.11059C1.50439 2.55831 1.95211 2.1106 2.50439 2.1106H5.43389C5.67773 2.1106 5.91318 2.19969 6.09593 2.36113L7.71649 3.79265C7.89924 3.95409 8.1347 4.04319 8.3785 4.04319H13.4958C14.0481 4.04319 14.4958 4.4909 14.4958 5.04319V12.8894C14.4958 13.4417 14.0481 13.8894 13.4958 13.8894H2.50439C1.95211 13.8894 1.50439 13.4417 1.50439 12.8894V4.04319V3.11059Z\" stroke=\"currentColor\"/><path vector-effect=\"non-scaling-stroke\" d=\"M3.63501 7.66614H12.3647\" stroke=\"currentColor\"/>",
        size,
        stroke_width,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluginArtworkKind {
    Terminal,
    Loop,
    Subagent,
    Search,
    Default,
}

fn svg_root(size: f32, body: String) -> String {
    format!(
        "<svg width=\"{size}\" height=\"{size}\" viewBox=\"0 0 36 36\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\">{body}</svg>"
    )
}

/// Exact fixed-palette plugin artwork. The returned SVG uses `uid` for every def
/// reference so independent instances cannot collide even if embedded in one DOM-like tree.
pub fn plugin_artwork_svg(kind: PluginArtworkKind, size: f32, uid: &str) -> String {
    match kind {
        PluginArtworkKind::Terminal => svg_root(size, "<path d=\"M10 11L16.606 17.606C16.6841 17.6841 16.6841 17.8107 16.606 17.8888L10 24.4948\" stroke=\"#679EFE\" stroke-width=\"3.5\"/><path d=\"M20.1211 24.4946H26.8685\" stroke=\"#679EFE\" stroke-width=\"3.5\"/>".into()),
        PluginArtworkKind::Loop => svg_root(size, format!("<path d=\"M18.0486 28.4901C12.0858 28.4901 7.25195 23.6562 7.25195 17.6934C13.2148 17.6934 18.0486 22.5272 18.0486 28.4901Z\" fill=\"#A797FC\"/><path d=\"M18.0486 6.89667C12.0858 6.89667 7.25195 11.7305 7.25195 17.6934C13.2148 17.6934 18.0486 12.8595 18.0486 6.89667Z\" fill=\"url(#{uid}a)\"/><path d=\"M18.0485 28.4901C24.0114 28.4901 28.8452 23.6562 28.8452 17.6934C22.8824 17.6934 18.0485 22.5272 18.0485 28.4901Z\" fill=\"#4561EE\"/><path d=\"M18.0485 6.89667C24.0114 6.89667 28.8452 11.7305 28.8452 17.6934C22.8824 17.6934 18.0485 12.8595 18.0485 6.89667Z\" fill=\"#658EFF\"/><defs><linearGradient id=\"{uid}a\" x1=\"16.7911\" y1=\"16.1655\" x2=\"8.98192\" y2=\"8.74289\" gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"#A23AE7\"/><stop offset=\"1\" stop-color=\"#E2E2E2\"/></linearGradient></defs>")),
        PluginArtworkKind::Subagent => svg_root(size, format!("<rect x=\"14.9893\" y=\"15.1877\" width=\"12.2365\" height=\"12.2365\" rx=\"2\" fill=\"url(#{uid}a)\" fill-opacity=\"0.8\"/><rect x=\"8.87109\" y=\"9.0697\" width=\"12.2365\" height=\"12.2365\" rx=\"2\" fill=\"url(#{uid}b)\" fill-opacity=\"0.8\"/><defs><linearGradient id=\"{uid}a\" x1=\"21.1075\" y1=\"15.1877\" x2=\"21.1075\" y2=\"27.4243\" gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"#45E7A4\"/><stop offset=\"1\" stop-color=\"#05909D\"/></linearGradient><linearGradient id=\"{uid}b\" x1=\"14.9894\" y1=\"9.0697\" x2=\"14.9894\" y2=\"21.3063\" gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"#69B9FF\"/><stop offset=\"1\" stop-color=\"#324DE2\"/></linearGradient></defs>")),
        PluginArtworkKind::Search => svg_root(size, format!("<path d=\"M26.5362 26.9865L22.3813 22.8317\" stroke=\"#658EFF\" stroke-width=\"3\"/><g clip-path=\"url(#{uid}ring)\"><g transform=\"matrix(0.0119394 -0.00173904 0.00173904 0.0119394 15.7661 16.2159)\"><foreignObject x=\"-958.94\" y=\"-958.94\" width=\"1917.88\" height=\"1917.88\"><div xmlns=\"http://www.w3.org/1999/xhtml\" style=\"background:conic-gradient(from 90deg, rgb(65, 225, 172) 0deg, rgb(101, 142, 255) 62.0619deg, rgb(65, 225, 172) 360deg);height:100%;width:100%\"></div></foreignObject></g></g><defs><clipPath id=\"{uid}ring\"><path d=\"M21.9717 16.2159H19.9717C19.9717 18.5386 18.0888 20.4215 15.7661 20.4215V22.4215V24.4215C20.2979 24.4215 23.9717 20.7478 23.9717 16.2159H21.9717ZM15.7661 22.4215V20.4215C13.4434 20.4215 11.5605 18.5386 11.5605 16.2159H9.56055H7.56055C7.56055 20.7478 11.2343 24.4215 15.7661 24.4215V22.4215ZM9.56055 16.2159H11.5605C11.5605 13.8933 13.4434 12.0104 15.7661 12.0104V10.0104V8.01038C11.2343 8.01038 7.56055 11.6841 7.56055 16.2159H9.56055ZM15.7661 10.0104V12.0104C18.0888 12.0104 19.9717 13.8933 19.9717 16.2159H21.9717H23.9717C23.9717 11.6841 20.2979 8.01038 15.7661 8.01038V10.0104Z\"/></clipPath></defs>")),
        PluginArtworkKind::Default => svg_root(size, format!("<path d=\"M24.6294 8.63696C26.2862 8.63705 27.6294 9.98016 27.6294 11.637V12.7825C27.6292 14.4391 26.2861 15.7824 24.6294 15.7825H23.4839C22.6519 15.7825 21.5454 16.3459 21.5454 17.1778V18.1573C21.5454 18.7757 22.216 19.1966 22.8345 19.1965H24.6294C26.2861 19.1965 27.6292 20.5398 27.6294 22.1965V23.9924C27.6292 25.6491 26.2861 26.9924 24.6294 26.9924H22.8345C21.1778 26.9924 19.8347 25.649 19.8345 23.9924V22.1965C19.8345 21.7148 19.4957 21.2327 19.014 21.2327H16.4792C15.7975 21.2327 15.3374 22.0061 15.3374 22.6877V23.8333C15.3373 25.49 13.9942 26.8333 12.3374 26.8333H11.1919C9.53509 26.8333 8.19198 25.49 8.19189 23.8333V22.6877C8.19189 21.0309 9.53504 19.6877 11.1919 19.6877H12.3374C13.1964 19.6877 14.3999 19.0959 14.3999 18.2369V16.0185C14.3999 14.9518 15.2646 14.0872 16.3312 14.0872H19.435C20.0596 14.0872 20.484 13.4071 20.4839 12.7825V11.637C20.4839 9.98011 21.827 8.63696 23.4839 8.63696H24.6294ZM13.4116 11.2468C13.4116 12.6882 12.2431 13.8567 10.8018 13.8567C9.36037 13.8567 8.19189 12.6882 8.19189 11.2468C8.19189 9.80544 9.36037 8.63696 10.8018 8.63696C12.2431 8.63696 13.4116 9.80544 13.4116 11.2468Z\" fill=\"url(#{uid}a)\"/><defs><linearGradient id=\"{uid}a\" x1=\"15.1481\" y1=\"9.94188\" x2=\"15.1481\" y2=\"13.6375\" gradientUnits=\"userSpaceOnUse\"><stop stop-color=\"#54ECE7\"/><stop offset=\"1\" stop-color=\"#658EFF\"/></linearGradient></defs>")),
    }
}

/// Instantiate and rasterize one plugin artwork. Default size is the oracle's 36px.
pub fn plugin_artwork_image(kind: PluginArtworkKind, size: Option<f32>) -> Img {
    let uid = instance_id();
    svg_image(
        plugin_artwork_svg(kind, size.unwrap_or(36.0), &uid),
        size.unwrap_or(36.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_artwork_uses_unique_referenced_ids() {
        let first = plugin_artwork_svg(PluginArtworkKind::Search, 36.0, "one");
        let second = plugin_artwork_svg(PluginArtworkKind::Search, 36.0, "two");
        assert_ne!(first, second);
        assert!(first.contains("id=\"onering\""));
        assert!(first.contains("clip-path=\"url(#onering)\""));
        assert!(first.contains("rgb(65, 225, 172)"));
        assert!(first.contains("stroke=\"#658EFF\""));
    }

    #[test]
    fn detailed_artwork_token_is_instance_scoped() {
        let Some(markup) = artwork_for("swift") else {
            panic!("swift artwork is exported");
        };
        assert!(markup.contains(CODE_FILE_ICON_ID_TOKEN));
        assert!(!instantiate_code_file_artwork(markup, "x").contains(CODE_FILE_ICON_ID_TOKEN));
    }
}
