//! Image media-type and panning geometry behavior.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u164a::zoom::{DEFAULT_ZOOM, ZoomPreference};

/// Resolve a supported filename to the media type assigned to its bytes.
pub fn image_media_type(path: &str) -> Option<&'static str> {
    let normalized = path.replace('\\', "/");
    let name = normalized
        .rsplit('/')
        .next()
        .unwrap_or(&normalized)
        .to_lowercase();
    let extension = name.rsplit('.').next()?;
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

/// Pan interaction state for one image inside the document zoom scrollport.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ImagePanState {
    None,
    Available,
    Active,
}

/// Overflow determines whether mouse panning is available; contained images
/// keep native file dragging.
pub fn image_pan_state(
    scroll_width: f32,
    scroll_height: f32,
    client_width: f32,
    client_height: f32,
    active: bool,
) -> ImagePanState {
    if active {
        ImagePanState::Active
    } else if scroll_width > client_width || scroll_height > client_height {
        ImagePanState::Available
    } else {
        ImagePanState::None
    }
}

/// Clamp applied to one pan motion against the scrollport's legal range.
pub fn clamped_pan_position(position: f32, scroll_extent: f32, client_extent: f32) -> f32 {
    position.clamp(0.0, (scroll_extent - client_extent).max(0.0))
}

/// Apply one mouse delta exactly as the DOM pan binding does.
pub fn pan_by(
    scroll_left: f32,
    scroll_top: f32,
    delta_x: f32,
    delta_y: f32,
    scroll_width: f32,
    scroll_height: f32,
    client_width: f32,
    client_height: f32,
) -> (f32, f32) {
    (
        clamped_pan_position(scroll_left + delta_x, scroll_width, client_width),
        clamped_pan_position(scroll_top + delta_y, scroll_height, client_height),
    )
}

/// Tab-local image zoom state (the shared zoom state specialized by identity).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ImageZoomState {
    pub by_tab: BTreeMap<String, ZoomPreference>,
}

impl ImageZoomState {
    pub fn for_tab(&self, tab: &str) -> ZoomPreference {
        self.by_tab.get(tab).copied().unwrap_or(DEFAULT_ZOOM)
    }

    pub fn zoom(&mut self, tab: &str, preference: ZoomPreference) {
        self.by_tab.insert(tab.into(), preference);
    }

    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes_map_to_blob_media_types() {
        assert_eq!(image_media_type("x/y.JPG"), Some("image/jpeg"));
        assert_eq!(image_media_type("x\\y.svg"), Some("image/svg+xml"));
        assert_eq!(image_media_type("x/y.txt"), None);
    }

    #[test]
    fn pan_availability_and_clamping_match_scroll_geometry() {
        assert_eq!(
            image_pan_state(500.0, 100.0, 300.0, 100.0, false),
            ImagePanState::Available
        );
        assert_eq!(
            image_pan_state(300.0, 100.0, 300.0, 100.0, false),
            ImagePanState::None
        );
        assert_eq!(
            pan_by(10.0, 20.0, 500.0, -50.0, 400.0, 300.0, 200.0, 100.0),
            (200.0, 0.0)
        );
    }
}
