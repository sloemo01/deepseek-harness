//! Native port of the `packages/client/ui-theme/src/styles/` token sheets.
//!
//! The browser cascade is represented as data: raw authored token tables per
//! sheet (`design_platform`, `gradient_shadow`, `onboarding`, `shiki`), the
//! layered composition and `var()` resolution in [`sheet`], the markdown/UI
//! font ladder logic in [`typography`], and the geometry constants every
//! surface shares (radii, motion, focus ring, scrollbar, corner shape,
//! elevation recipes, brand font faces).

pub mod base;
pub mod brand_font;
pub mod corner_shape;
pub mod design_platform;
pub mod elevation;
pub mod focus;
pub mod gradient_shadow;
pub mod onboarding;
pub mod scrollbar;
pub mod sheet;
pub mod shiki;
pub mod typography;

pub use base::*;
pub use brand_font::*;
pub use corner_shape::*;
pub use elevation::*;
pub use focus::*;
pub use scrollbar::{
    SCROLLBAR_THUMB_BORDER, SCROLLBAR_THUMB_RADIUS, SCROLLBAR_TRACK_MARGIN, SCROLLBAR_WIDTH,
    ScrollbarElevation,
};
pub use sheet::{Scheme, compose_sheet, resolve_token, resolve_vars};
pub use typography::{FontLadder, FontSpec, secondary_content_size};
