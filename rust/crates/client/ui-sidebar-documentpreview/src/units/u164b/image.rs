//! Complete image bytes rendered in the shared document zoom model.

use std::sync::Arc;

use dsh_ui_prelude::gpui::{
    Context, Image, ImageFormat, ObjectFit, ParentElement, Render, ScrollHandle, Styled, Window,
    div, img, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u164a::documents::{ImageSize, clamp_pan};
use crate::units::u164a::locales::{DocumentCopy, IMAGE_NS};
use crate::units::u164c::zoom::{ZoomPreference, fit_width_zoom};

/// Resolve a supported filename to its media type.
pub fn image_media_type(path: &str) -> Option<&'static str> {
    let normalized = path.replace('\\', "/");
    let name = normalized
        .rsplit('/')
        .next()
        .unwrap_or(normalized.as_str())
        .to_lowercase();
    let extension = name.rsplit_once('.').map(|(_, extension)| extension)?;
    Some(match extension {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ImagePanState {
    #[default]
    None,
    Available,
    Active,
}

impl ImagePanState {
    pub const fn data_value(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Available => "available",
            Self::Active => "active",
        }
    }
}

/// Framework-free equivalent of `bindImagePan`'s measurements and pointer arithmetic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImagePanModel {
    pub state: ImagePanState,
    pub pointer: Option<(f32, f32)>,
}

impl ImagePanModel {
    pub fn overflowing(content: ImageSize, viewport: ImageSize) -> bool {
        content.width > viewport.width || content.height > viewport.height
    }

    pub fn measure(&mut self, content: ImageSize, viewport: ImageSize) {
        if self.pointer.is_some() {
            return;
        }
        self.state = if Self::overflowing(content, viewport) {
            ImagePanState::Available
        } else {
            ImagePanState::None
        };
    }

    /// Returns the scroll delta produced by a primary-mouse pan movement.
    pub fn pointer_move(
        &mut self,
        previous: (f32, f32),
        next: (f32, f32),
        scroll: (f32, f32),
        content: ImageSize,
        viewport: ImageSize,
    ) -> Option<(f32, f32)> {
        if !Self::overflowing(content, viewport) {
            return None;
        }
        self.state = ImagePanState::Active;
        self.pointer = Some(next);
        let max_x = (content.width - viewport.width).max(0.0);
        let max_y = (content.height - viewport.height).max(0.0);
        Some((
            (scroll.0 + previous.0 - next.0).clamp(0.0, max_x),
            (scroll.1 + previous.1 - next.1).clamp(0.0, max_y),
        ))
    }

    pub fn finish(&mut self, content: ImageSize, viewport: ImageSize) {
        self.pointer = None;
        self.measure(content, viewport);
    }

    pub fn clamp_centered_offset(
        x: f32,
        y: f32,
        content: ImageSize,
        viewport: ImageSize,
    ) -> (f32, f32) {
        clamp_pan(x, y, content, viewport)
    }
}

pub struct ImagePreview {
    locale: Locale,
    bytes: Option<Arc<Vec<u8>>>,
    media_type: Option<&'static str>,
    name: String,
    preference: ZoomPreference,
    intrinsic_width: Option<f32>,
    failed: bool,
    scroll: ScrollHandle,
}

impl ImagePreview {
    pub fn new(locale: Locale) -> Self {
        Self {
            locale,
            bytes: None,
            media_type: None,
            name: String::new(),
            preference: ZoomPreference::FitWidth,
            intrinsic_width: None,
            failed: false,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn set_source(&mut self, path: &str, bytes: Option<&[u8]>, preference: ZoomPreference) {
        self.media_type = image_media_type(path);
        self.bytes = bytes.map(|bytes| Arc::new(bytes.to_vec()));
        self.name = path
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .to_owned();
        self.preference = preference;
        self.failed = false;
        self.intrinsic_width = probe_image_width(bytes.unwrap_or(&[]), self.media_type);
    }

    pub fn preference(&self) -> ZoomPreference {
        self.preference
    }
}

fn probe_image_width(bytes: &[u8], media_type: Option<&str>) -> Option<f32> {
    match media_type {
        Some("image/png") if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Some(
            f32::from(u32::from_be_bytes(bytes[16..20].try_into().ok()?)),
        ),
        Some("image/gif")
            if bytes.len() >= 10
                && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) =>
        {
            Some(f32::from(u16::from_le_bytes(bytes[6..8].try_into().ok()?)))
        }
        Some("image/bmp") if bytes.len() >= 26 && bytes.starts_with(b"BM") => {
            Some(i32::from_le_bytes(bytes[18..22].try_into().ok()?).unsigned_abs() as f32)
        }
        _ => None,
    }
}

impl Render for ImagePreview {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl dsh_ui_prelude::gpui::IntoElement {
        let copy = DocumentCopy::new(IMAGE_NS, self.locale);
        let palette = cx.theme().palette;
        let (Some(bytes), Some(media_type)) = (self.bytes.clone(), self.media_type) else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(10.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(palette.alias_label_secondary)
                .child(copy.t("unsupported"))
                .into_any_element();
        };
        if self.failed {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(10.0))
                .text_color(palette.alias_label_secondary)
                .child(copy.t("failed"))
                .into_any_element();
        }
        let format = ImageFormat::from_mime_type(media_type).unwrap_or(ImageFormat::Png);
        let image = Arc::new(Image::from_bytes(format, bytes.as_ref().clone()));
        let viewport_width = self.scroll.bounds().size.width.max(px(1.0));
        let zoom = match self.preference {
            ZoomPreference::FitWidth => {
                fit_width_zoom(f32::from(viewport_width), self.intrinsic_width, 24.0)
            }
            ZoomPreference::Fixed { scale } => scale,
        };
        let alt = copy.t_with("preview", &[("name", self.name.as_str())]);
        let fit = matches!(self.preference, ZoomPreference::FitWidth);
        let fallback = copy.t("failed");
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .id("image-preview-scroll")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_full()
                            .min_h_full()
                            .p(px(12.0))
                            .child(
                                div()
                                    .m_auto()
                                    .flex_none()
                                    .when(fit, |style| style.max_w_full())
                                    .child(
                                        img(image)
                                            .object_fit(if fit {
                                                ObjectFit::Contain
                                            } else {
                                                ObjectFit::None
                                            })
                                            .when(fit, |style| style.w_full().h_auto())
                                            .when(!fit, |style| {
                                                style
                                                    .w(px(
                                                        self.intrinsic_width.unwrap_or(0.0) * zoom
                                                    ))
                                                    .h_auto()
                                            })
                                            .rounded(px(6.0))
                                            .with_fallback(move || {
                                                div().child(fallback.clone()).into_any_element()
                                            }),
                                    ),
                            ),
                    ),
            )
            .child(div().invisible().child(alt))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_types_follow_filename_suffixes() {
        assert_eq!(image_media_type(r"C:\x\A.JPEG"), Some("image/jpeg"));
        assert_eq!(image_media_type("x/a.ico"), Some("image/x-icon"));
        assert_eq!(image_media_type("x/a.tiff"), None);
    }

    #[test]
    fn pan_clamps_scroll_to_overflow() {
        let mut pan = ImagePanModel::default();
        let content = ImageSize {
            width: 500.0,
            height: 300.0,
        };
        let viewport = ImageSize {
            width: 200.0,
            height: 100.0,
        };
        assert_eq!(
            pan.pointer_move((20.0, 20.0), (10.0, 15.0), (0.0, 0.0), content, viewport),
            Some((10.0, 5.0))
        );
        assert_eq!(pan.state, ImagePanState::Active);
    }
}
