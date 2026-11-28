//! Official brand contributions and native home-decoration playback.
//!
//! The platform-neutral artwork, timing, click, geometry, and deterministic lettering rules live in
//! [`model`], [`artwork`], and [`atlas`]. GPUI-specific painting and view composition are isolated in
//! [`view`] and [`brand`] so another Rust UI adapter can reuse the same behavior.

pub mod artwork;
pub mod atlas;
pub mod brand;
pub mod model;
pub mod raster;
pub mod view;

use std::time::Duration;

pub use artwork::{
    ATLAS, ATLAS_FRAMES, CANVAS_OPACITY, FRAME_RATE, RIPPLE_DURATION, WHALE_ARTWORK, WhaleArtwork,
};
pub use atlas::{WhaleAtlas, decode_embedded_atlas};
pub use brand::{BrandWordmark, official_brand_mark, official_brand_name, wordmark_svg};
pub use model::{
    BlankClickInput, CodeLayout, CodeWord, Fill, HERO_SLOT, INJECT, INJECTED_SERVICES, MARK_SLOT,
    NAME_SLOT, PIXEL_WHALE_ID, Playback, PlaybackFrame, SceneLayout, hero_registration_id,
    playback_frame_at, plugin_metadata, redraw_due, sidebar_slots,
};
pub use view::{PixelWhaleHandle, pixel_whale_canvas, pixel_whale_frame};

pub use dsh_ui_prelude::FishLogo;

/// Compatibility frame shape used by the first migration pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub fill: Fill,
}

/// Hero-scoped playback controller retained for non-GPUI integration tests and adapters. New native
/// UI code should prefer [`PixelWhaleHandle`], which also owns geometry, visibility, failure, and
/// raster caches.
pub struct HomeDecoration {
    hero: bool,
    playback: Playback,
}

impl Default for HomeDecoration {
    fn default() -> Self {
        Self {
            hero: false,
            playback: Playback::default(),
        }
    }
}

impl HomeDecoration {
    pub fn set_hero(&mut self, hero: bool) {
        self.hero = hero;
        if !hero {
            // Browser unmount disposes the renderer and a later mount starts with the initial fill.
            self.playback = Playback::default();
        }
    }

    /// Request playback from classified input. `blank` is the DOM-frame hit result and `selecting`
    /// is the frame-local noncollapsed-selection fact; prefer [`BlankClickInput`] in new adapters.
    pub fn click(
        &mut self,
        now: Duration,
        primary: bool,
        blank: bool,
        selecting: bool,
        reduced_motion: bool,
    ) -> bool {
        self.playback.play(
            now,
            self.hero && primary && blank && !selecting && !reduced_motion,
        )
    }

    pub fn frame(&self, now: Duration) -> Option<Frame> {
        self.playback.frame(now).map(|frame| Frame {
            index: frame.index,
            fill: frame.fill,
        })
    }
}

/// Host plugin body — this package contributes browser presentation only.
pub fn host_apply() {}

/// The browser plugin declares exactly the slot service it uses.
pub fn inject_services() -> &'static [&'static str] {
    INJECTED_SERVICES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_art_is_profile_gated_and_only_a_blank_home_click_plays() {
        assert_eq!(sidebar_slots("official"), Some([MARK_SLOT, NAME_SLOT]));
        assert!(sidebar_slots("dev").is_none());
        let mut art = HomeDecoration::default();
        assert!(!art.click(Duration::ZERO, true, true, false, false));
        art.set_hero(true);
        assert!(!art.click(Duration::ZERO, true, false, false, false));
        assert!(art.click(Duration::ZERO, true, true, false, false));
        assert!(!art.click(Duration::from_millis(500), true, true, false, false));
        assert_eq!(
            art.frame(Duration::from_millis(500)),
            Some(Frame {
                index: 12,
                fill: Fill::Pixels
            })
        );
        assert_eq!(art.frame(RIPPLE_DURATION), None);
        assert!(art.click(RIPPLE_DURATION, true, true, false, false));
        assert_eq!(
            art.frame(RIPPLE_DURATION),
            Some(Frame {
                index: 0,
                fill: Fill::Code
            })
        );
        art.set_hero(false);
        assert_eq!(art.frame(Duration::ZERO), None);
    }

    #[test]
    fn host_half_is_inert_and_client_injection_is_exact() {
        host_apply();
        assert_eq!(inject_services(), &["slots"]);
        assert_eq!(hero_registration_id(), "pixel-whale");
    }
}
