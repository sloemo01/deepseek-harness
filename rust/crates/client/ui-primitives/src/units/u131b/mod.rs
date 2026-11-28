//! Shared control primitives, interaction state machines, placement arithmetic,
//! artwork, and platform facades migrated from `ui-primitives` part 4.
//!
//! Browser-only services are intentionally split: pure state, geometry, copy and
//! artwork live in this unit, while GPUI render adapters use native elements.
//! Drag preparation, menu row construction, and DOM clipboard fallback are narrow
//! documented facades owned by their integration lanes.

pub mod artwork;
pub mod controls;
pub mod overlays;
pub mod platform;
pub mod user_text;

pub use artwork::*;
pub use controls::*;
pub use overlays::*;
pub use platform::*;
pub use user_text::*;
