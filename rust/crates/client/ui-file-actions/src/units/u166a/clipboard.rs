//! GPUI clipboard adapter for pasteable images.

use dsh_ui_prelude::gpui::{AsyncApp, ClipboardItem, Image, ImageFormat};

use crate::units::u166a::types::{ClipboardImageSink, FileActionError, SourceBytes};

/// Native GPUI clipboard write adapter. The file-action model remains platform
/// neutral; this is the small render-shell seam that can be replaced by a Web
/// clipboard implementation in a future browser UI.
pub struct GpuiClipboardImageSink<'a> {
    cx: &'a mut AsyncApp,
}

impl<'a> GpuiClipboardImageSink<'a> {
    pub fn new(cx: &'a mut AsyncApp) -> Self {
        Self { cx }
    }
}

impl ClipboardImageSink for GpuiClipboardImageSink<'_> {
    fn write_png(&mut self, image: SourceBytes) -> Result<(), FileActionError> {
        let image = Image::from_bytes(ImageFormat::Png, image.bytes.to_vec());
        self.cx
            .update(|app| app.write_to_clipboard(ClipboardItem::new_image(&image)))?;
        Ok(())
    }
}
