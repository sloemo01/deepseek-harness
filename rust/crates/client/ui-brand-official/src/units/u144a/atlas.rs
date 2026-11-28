//! Decoded access to the bundled whale animation atlas.

use std::sync::Arc;

use dsh_prelude::anyhow::{Context as _, bail};

use crate::units::u144a::artwork::{ATLAS, AtlasGeometry};

/// RGBA pixels of the complete WebP atlas. Red stores dot radius and green stores opacity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhaleAtlas {
    pixels: Arc<Vec<u8>>,
    geometry: AtlasGeometry,
}

impl WhaleAtlas {
    pub fn decode_webp(bytes: &[u8]) -> dsh_prelude::anyhow::Result<Self> {
        let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
            .context("Home whale atlas could not be decoded")?
            .into_rgba8();
        let width = decoded.width() as usize;
        let height = decoded.height() as usize;
        if width != ATLAS.atlas_width() || height != ATLAS.atlas_height() {
            bail!("Home whale atlas dimensions do not match its frame geometry");
        }
        Ok(Self {
            pixels: Arc::new(decoded.into_raw()),
            geometry: ATLAS,
        })
    }

    /// Build an atlas from already decoded RGBA pixels after applying the same geometry contract.
    pub fn from_rgba(pixels: Vec<u8>) -> dsh_prelude::anyhow::Result<Self> {
        if pixels.len() != ATLAS.atlas_width() * ATLAS.atlas_height() * 4 {
            bail!("Home whale atlas dimensions do not match its frame geometry");
        }
        Ok(Self {
            pixels: Arc::new(pixels),
            geometry: ATLAS,
        })
    }

    pub fn geometry(&self) -> AtlasGeometry {
        self.geometry
    }

    fn offset(&self, frame: usize, x: usize, y: usize) -> usize {
        let offset_x = (frame % self.geometry.columns) * self.geometry.width;
        let offset_y = (frame / self.geometry.columns) * self.geometry.height;
        ((offset_y + y) * self.geometry.atlas_width() + offset_x + x) * 4
    }

    /// Radius channel for one authored atlas sample.
    pub fn radius(&self, frame: usize, x: usize, y: usize) -> u8 {
        self.pixels[self.offset(frame, x, y)]
    }

    /// Opacity channel for one authored atlas sample.
    pub fn opacity(&self, frame: usize, x: usize, y: usize) -> u8 {
        self.pixels[self.offset(frame, x, y) + 1]
    }

    /// Bilinearly interpolated opacity after the 192 × 108 mask is scaled to `width × height`.
    /// Coordinates are logical scene coordinates and may be fractional.
    pub fn scaled_opacity(&self, frame: usize, x: f32, y: f32, width: f32, height: f32) -> f32 {
        if width <= 0.0 || height <= 0.0 {
            return 0.0;
        }
        let gx = x / width * self.geometry.width as f32 - 0.5;
        let gy = y / height * self.geometry.height as f32 - 0.5;
        if gx <= -1.0
            || gy <= -1.0
            || gx >= self.geometry.width as f32
            || gy >= self.geometry.height as f32
        {
            return 0.0;
        }
        let x0 = gx.floor().clamp(0.0, (self.geometry.width - 1) as f32) as usize;
        let y0 = gy.floor().clamp(0.0, (self.geometry.height - 1) as f32) as usize;
        let x1 = (x0 + 1).min(self.geometry.width - 1);
        let y1 = (y0 + 1).min(self.geometry.height - 1);
        let tx = (gx - x0 as f32).clamp(0.0, 1.0);
        let ty = (gy - y0 as f32).clamp(0.0, 1.0);
        let sample = |x, y| f32::from(self.opacity(frame, x, y)) / 255.0;
        let top = sample(x0, y0) * (1.0 - tx) + sample(x1, y0) * tx;
        let bottom = sample(x0, y1) * (1.0 - tx) + sample(x1, y1) * tx;
        top * (1.0 - ty) + bottom * ty
    }
}

pub fn decode_embedded_atlas() -> dsh_prelude::anyhow::Result<WhaleAtlas> {
    WhaleAtlas::decode_webp(crate::units::u144a::artwork::embedded_breach_atlas())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_atlas_matches_the_typescript_geometry() {
        let atlas = decode_embedded_atlas().unwrap();
        assert_eq!(atlas.geometry(), ATLAS);
        assert_eq!(atlas.pixels.len(), 2304 * 1296 * 4);
    }
}
