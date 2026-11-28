//! Link and permission glyph classification plus native inline-vector artwork.

use dsh_ui_prelude::{
    div,
    gpui::{Image, ImageFormat, Img, IntoElement, SharedString, img, prelude::*},
    px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkIconKind {
    Url,
    Folder,
    Code,
    Image,
    Document,
    Other,
}

/// Classifies file-system-ish paths and URLs exactly by basename/extension;
/// unknown or extensionless values use the oracle's folder fallback.
pub fn classify_link_path(path: &str) -> LinkIconKind {
    let lower = path.trim_end_matches('/').to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(lower.as_str());
    let Some((_, ext)) = name.rsplit_once('.') else {
        return LinkIconKind::Folder;
    };
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp" | "ico" => {
            LinkIconKind::Image
        }
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "rs" | "py" | "go" | "java" | "c" | "cc"
        | "cpp" | "h" | "hpp" | "cs" | "rb" | "php" | "swift" | "kt" | "kts" | "scala" | "sh"
        | "bash" | "zsh" | "fish" | "css" | "scss" | "less" | "html" | "vue" | "svelte" => {
            LinkIconKind::Code
        }
        "md" | "markdown" | "txt" | "pdf" | "doc" | "docx" | "rtf" | "odt" | "csv" | "tsv"
        | "xls" | "xlsx" | "ppt" | "pptx" | "json" | "yaml" | "yml" | "toml" | "xml" => {
            LinkIconKind::Document
        }
        _ => LinkIconKind::Other,
    }
}

fn svg_img(path_data: &str, size: f32, stroke_width: f32) -> Img {
    let source = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="{stroke_width}" stroke-linecap="round" stroke-linejoin="round">{path_data}</svg>"#
    );
    img(std::sync::Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        source.into_bytes(),
    )))
    .w(px(size))
    .h(px(size))
}

const GLOBE: &str = r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18"/><path d="M12 3c2.2 2.4 3.4 5.4 3.4 9s-1.2 6.6-3.4 9c-2.2-2.4-3.4-5.4-3.4-9S9.8 5.4 12 3z"/>"#;
const FOLDER: &str =
    r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#;
const CODE: &str = r#"<path d="m8 7-5 5 5 5"/><path d="m16 7 5 5-5 5"/><path d="m13.5 4-3 16"/>"#;
const IMAGE: &str = r#"<rect x="3" y="5" width="18" height="14" rx="2"/><circle cx="8.5" cy="10" r="1.5"/><path d="m5 18 5-5 3 3 3.5-3.5L21 17"/>"#;
const DOCUMENT: &str =
    r#"<path d="M6 2h8l5 5v15H6z"/><path d="M14 2v5h5"/><path d="M9 12h7M9 16h7"/>"#;
const OTHER: &str = r#"<path d="M6 2h8l5 5v15H6z"/><path d="M14 2v5h5"/>"#;

pub fn link_icon_path(kind: LinkIconKind) -> &'static str {
    match kind {
        LinkIconKind::Url => GLOBE,
        LinkIconKind::Folder => FOLDER,
        LinkIconKind::Code => CODE,
        LinkIconKind::Image => IMAGE,
        LinkIconKind::Document => DOCUMENT,
        LinkIconKind::Other => OTHER,
    }
}

pub fn link_icon(kind: LinkIconKind, size: f32, medium: bool) -> impl IntoElement {
    let stroke = if medium { 1.3 } else { 1.0 };
    div()
        .flex_none()
        .child(svg_img(link_icon_path(kind), size, stroke))
}

pub fn link_icon_for_path(path: &str, size: f32, medium: bool) -> impl IntoElement {
    link_icon(classify_link_path(path), size, medium)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PermissionIconKind {
    ReadOnly,
    WorkspaceWrite,
    FullAccess,
    AutoReview,
}

const READ_ONLY: &str = r#"<path d="M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6z"/><circle cx="12" cy="12" r="3"/>"#;
const WORKSPACE_WRITE: &str =
    r#"<path d="M4 20h16"/><path d="m5 15 9.5-9.5a2.1 2.1 0 0 1 3 3L8 18l-4 1z"/>"#;
const FULL_ACCESS: &str = r#"<path d="M12 2 4 5v6c0 5 3.4 9.7 8 11 4.6-1.3 8-6 8-11V5z"/><path d="m8.5 12 2.4 2.4 4.8-5"/>"#;
const AUTO_REVIEW: &str =
    r#"<path d="M12 2 4 5v6c0 5 3.4 9.7 8 11 4.6-1.3 8-6 8-11V5z"/><path d="M12 7v5l3 2"/>"#;

pub fn permission_icon_path(kind: PermissionIconKind) -> &'static str {
    match kind {
        PermissionIconKind::ReadOnly => READ_ONLY,
        PermissionIconKind::WorkspaceWrite => WORKSPACE_WRITE,
        PermissionIconKind::FullAccess => FULL_ACCESS,
        PermissionIconKind::AutoReview => AUTO_REVIEW,
    }
}

pub fn permission_icon(kind: PermissionIconKind, size: f32, medium: bool) -> impl IntoElement {
    let stroke = if medium { 1.3 } else { 1.0 };
    div()
        .flex_none()
        .child(svg_img(permission_icon_path(kind), size, stroke))
}

pub fn permission_icon_label(kind: PermissionIconKind) -> SharedString {
    match kind {
        PermissionIconKind::ReadOnly => "Read only",
        PermissionIconKind::WorkspaceWrite => "Workspace write",
        PermissionIconKind::FullAccess => "Full access",
        PermissionIconKind::AutoReview => "Auto review",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_is_extension_and_fallback_exact() {
        assert_eq!(classify_link_path("src/main.rs"), LinkIconKind::Code);
        assert_eq!(classify_link_path("README.md"), LinkIconKind::Document);
        assert_eq!(classify_link_path("photo.JPEG"), LinkIconKind::Image);
        assert_eq!(classify_link_path("directory"), LinkIconKind::Folder);
        assert_eq!(classify_link_path("archive.bin"), LinkIconKind::Other);
    }

    #[test]
    fn all_icon_kinds_have_distinct_artwork() {
        let paths = [
            LinkIconKind::Url,
            LinkIconKind::Folder,
            LinkIconKind::Code,
            LinkIconKind::Image,
            LinkIconKind::Document,
            LinkIconKind::Other,
        ]
        .into_iter()
        .map(link_icon_path)
        .collect::<std::collections::HashSet<_>>();
        assert_eq!(paths.len(), 6);
    }
}
