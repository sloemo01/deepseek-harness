//! Theme stylesheet installation ported from `styles.ts`. The token sheets
//! are data in `u138c`; what remains of the browser installer is the
//! DPR-aware hairline stroke width published for the plugin lifetime.

/// `--dsh-hairline-width`: positive borders round down to whole device
/// pixels, with a one-pixel minimum.
pub fn hairline_width(device_pixel_ratio: f32) -> f32 {
    (0.5 * device_pixel_ratio).floor().max(1.0) / device_pixel_ratio
}

/// The token sheets the theme plugin installs, in cascade order
/// (`styles.ts` import order).
pub const STYLESHEETS: &[&str] = &[
    "base.css",
    "corner-shape.css",
    "design-platform.css",
    "focus.css",
    "onboarding.css",
    "scrollbar.css",
    "gradient-shadow-text.css",
    "shiki.css",
];

/// HAIRLINE custom property name.
pub const HAIRLINE_WIDTH_PROPERTY: &str = "--dsh-hairline-width";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retina_displays_get_a_half_point_hairline() {
        assert_eq!(hairline_width(2.0), 0.5);
    }

    #[test]
    fn standard_displays_get_a_full_pixel() {
        assert_eq!(hairline_width(1.0), 1.0);
    }

    #[test]
    fn fractional_dpr_rounds_down_to_whole_device_pixels() {
        // 1.5 dpr: floor(0.75) = 0 → clamped to one device pixel.
        assert_eq!(hairline_width(1.5), 1.0 / 1.5);
        // 2.75 dpr: floor(1.375) = 1 device pixel.
        assert_eq!(hairline_width(2.75), 1.0 / 2.75);
        // 3.0 dpr: floor(1.5) = 1 device pixel.
        assert_eq!(hairline_width(3.0), 1.0 / 3.0);
        // 4.0 dpr: floor(2.0) = 2 device pixels.
        assert_eq!(hairline_width(4.0), 0.5);
    }
}
