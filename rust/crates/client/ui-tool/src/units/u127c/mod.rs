//! Platform-neutral terminal, todo, generic-row, and web-card models.

// The deepened u127a implementation owns these oracle interiors; keep this unit as a
// compatibility projection rather than compiling the narrower duplicate model layer.
pub use crate::units::u127a::*;
