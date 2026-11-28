//! Platform-neutral tool-card models for ask/user receipts, compact detail
//! cards, entity/control output, inspections, and read/search/diff/image cards.
//!
//! These modules port the TypeScript model layer exactly as pure data logic.
//! They intentionally do not depend on GPUI; render adapters consume these
//! models from the UI units above them.

// The deepened u127a implementation owns these oracle interiors; keep this unit as a
// compatibility projection rather than compiling the narrower duplicate model layer.
pub use crate::units::u127a::*;
