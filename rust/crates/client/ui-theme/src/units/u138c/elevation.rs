//! Elevation, shadow and gradient constants from `gradient-shadow-text.css`.
//!
//! The elevation recipe is the stroke+shadow trio consumed by floating
//! surfaces: a 0.5px hairline stroke painted as a box-shadow (components use
//! `border: 0`, so it takes no layout), layered with two soft-light shadows.
//! The stroke color rides the `--dsw-elevation-stroke-color` indirection so a
//! surface can rebind it (menus rebind the lightest l1, inputs l2).

/// One parsed box shadow: offsets, blur, spread and color as authored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLayer {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    /// Authored color literal (rgba/hex), unresolved.
    pub color: &'static str,
}

/// `--dsw-shadow-lv1`: `0 2px 4px 0 rgba(0, 0, 0, 0.05)`.
pub const SHADOW_LV1: &[ShadowLayer] = &[ShadowLayer {
    x: 0.0,
    y: 2.0,
    blur: 4.0,
    spread: 0.0,
    color: "rgba(0, 0, 0, 0.05)",
}];

/// `--dsw-shadow-lv1-blur`: `0 4px 12px 0 rgba(0, 0, 0, 0.02)`.
pub const SHADOW_LV1_BLUR: &[ShadowLayer] = &[ShadowLayer {
    x: 0.0,
    y: 4.0,
    blur: 12.0,
    spread: 0.0,
    color: "rgba(0, 0, 0, 0.02)",
}];

/// `--dsw-shadow-lv2`.
pub const SHADOW_LV2: &[ShadowLayer] = &[
    ShadowLayer {
        x: 0.0,
        y: 4.0,
        blur: 12.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.02)",
    },
    ShadowLayer {
        x: 0.0,
        y: 2.0,
        blur: 8.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.04)",
    },
];

/// `--dsw-shadow-lv3`.
pub const SHADOW_LV3: &[ShadowLayer] = &[
    ShadowLayer {
        x: 0.0,
        y: 0.0,
        blur: 1.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.2)",
    },
    ShadowLayer {
        x: 0.0,
        y: 0.0,
        blur: 4.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.02)",
    },
    ShadowLayer {
        x: 0.0,
        y: 12.0,
        blur: 32.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.08)",
    },
];

/// `--dsw-elevation-stroke`: the hairline ring width painted as a shadow.
pub const ELEVATION_STROKE_WIDTH: f32 = 0.5;

/// Soft-light layers of `--dsw-elevation-panel` (after the stroke).
pub const ELEVATION_PANEL_SOFT: &[ShadowLayer] = &[
    ShadowLayer {
        x: 0.0,
        y: 3.0,
        blur: 8.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.03)",
    },
    ShadowLayer {
        x: 0.0,
        y: 0.0,
        blur: 16.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.02)",
    },
];

/// Soft-light layers of `--dsw-elevation-prominent`.
pub const ELEVATION_PROMINENT_SOFT: &[ShadowLayer] = &[
    ShadowLayer {
        x: 0.0,
        y: 3.0,
        blur: 8.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.04)",
    },
    ShadowLayer {
        x: 0.0,
        y: 0.0,
        blur: 20.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.05)",
    },
];

/// Soft-light layers of `--dsw-elevation-soft` (input fields: larger blur,
/// lower opacity).
pub const ELEVATION_SOFT_SOFT: &[ShadowLayer] = &[
    ShadowLayer {
        x: 0.0,
        y: 4.0,
        blur: 16.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.03)",
    },
    ShadowLayer {
        x: 0.0,
        y: 0.0,
        blur: 24.0,
        spread: 0.0,
        color: "rgba(0, 0, 0, 0.03)",
    },
];

/// `--dsw-menu-backdrop-filter`: blur + saturate behind menu surfaces.
pub const MENU_BACKDROP_BLUR: f32 = 40.0;
pub const MENU_BACKDROP_SATURATE: f32 = 1.5;

/// `--dsw-mask-blur`: blocking masks dim the page without a blur.
pub const MASK_BLUR: f32 = 0.0;

/// One authored linear gradient: angle in degrees and its stops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearGradient {
    pub degrees: f32,
    /// `(color, position percent)` stops; the trailing repeat stop carries no position.
    pub stops: &'static [(&'static str, Option<f32>)],
}

/// `--dsw-linear-gradient-think`, light: fade of the page surface over thinking output.
pub const THINK_GRADIENT_LIGHT: LinearGradient = LinearGradient {
    degrees: 180.0,
    stops: &[
        ("#fff", Some(20.19)),
        ("rgba(255, 255, 255, 0)", Some(100.0)),
    ],
};

/// `--dsw-linear-gradient-think`, dark.
pub const THINK_GRADIENT_DARK: LinearGradient = LinearGradient {
    degrees: 180.0,
    stops: &[
        ("#151517", Some(20.19)),
        ("rgba(21, 21, 23, 0)", Some(100.0)),
    ],
};

/// `--dsw-linear-think-select`, light.
pub const THINK_SELECT_GRADIENT_LIGHT: LinearGradient = LinearGradient {
    degrees: 180.0,
    stops: &[
        ("#f5f6f7", Some(20.19)),
        ("rgba(245, 246, 247, 0)", Some(100.0)),
    ],
};

/// `--dsw-linear-think-select`, dark.
pub const THINK_SELECT_GRADIENT_DARK: LinearGradient = LinearGradient {
    degrees: 180.0,
    stops: &[
        ("#232325", Some(20.19)),
        ("rgba(35, 35, 37, 0)", Some(100.0)),
    ],
};
