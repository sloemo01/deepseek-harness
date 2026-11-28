//! Image media-type recognition and model-facing `read_image` rendering.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageMediaType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "image/gif")]
    Gif,
}

impl ImageMediaType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }
}

fn matches_ascii(data: &[u8], offset: usize, value: &str) -> bool {
    data.len() >= offset + value.len() && &data[offset..offset + value.len()] == value.as_bytes()
}

/// Identify supported image bytes by their file signature. Extensionless PNG,
/// JPEG, GIF, and WebP files are accepted by the oracle through this probe.
pub fn sniff_image_media_type(data: &[u8]) -> Option<ImageMediaType> {
    if data.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(ImageMediaType::Png);
    }
    if data.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageMediaType::Jpeg);
    }
    if matches_ascii(data, 0, "GIF87a") || matches_ascii(data, 0, "GIF89a") {
        return Some(ImageMediaType::Gif);
    }
    if matches_ascii(data, 0, "RIFF") && matches_ascii(data, 8, "WEBP") {
        return Some(ImageMediaType::Webp);
    }
    None
}

pub fn image_media_type_for_path(file_path: &str) -> Option<ImageMediaType> {
    match Path::new(file_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => Some(ImageMediaType::Png),
        Some("jpg" | "jpeg") => Some(ImageMediaType::Jpeg),
        Some("webp") => Some(ImageMediaType::Webp),
        Some("gif") => Some(ImageMediaType::Gif),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageReadImage {
    #[serde(rename = "attachmentId")]
    pub attachment_id: String,
    #[serde(rename = "mediaType")]
    pub media_type: ImageMediaType,
    pub bytes: usize,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(
        rename = "originalDimensions",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub original_dimensions: Option<ImageDimensions>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageReadValue {
    pub path: String,
    pub image: ImageReadImage,
}

fn fixed_two(value: f64) -> String {
    format!("{value:.2}")
}

/// Format the envelope beside the adjacent image block. Downscaled images
/// include the coordinate multiplier advice using two-digit ratios.
pub fn format_image_read_output(display_path: &str, image: &ImageReadImage) -> String {
    let mut scaled = String::new();
    if let Some(original) = &image.original_dimensions {
        let x = fixed_two(original.width as f64 / image.width as f64);
        let y = fixed_two(original.height as f64 / image.height as f64);
        let advice = if x == y {
            format!("multiply coordinates by {x}")
        } else {
            format!("multiply x coordinates by {x} and y coordinates by {y}")
        };
        scaled = format!(
            " (downscaled from {}x{} px; {} to locate features in the original file)",
            original.width, original.height, advice
        );
    }
    format!(
        "<path>{display_path}</path>\n<type>image</type>\n<content>\n{} image, {}x{} px, {} bytes{scaled}\n</content>",
        image.media_type.as_str(),
        image.width,
        image.height,
        image.bytes
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_supported_signatures() {
        assert_eq!(
            sniff_image_media_type(&[0xff, 0xd8, 0xff, 0]),
            Some(ImageMediaType::Jpeg)
        );
        assert_eq!(sniff_image_media_type(b"GIF89a"), Some(ImageMediaType::Gif));
        assert_eq!(
            sniff_image_media_type(b"RIFF\0\0\0\0WEBP"),
            Some(ImageMediaType::Webp)
        );
        assert_eq!(sniff_image_media_type(b"plain"), None);
    }
}
