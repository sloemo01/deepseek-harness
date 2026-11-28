//! Migration unit `u107a`: native filesystem tool behavior.
//!
//! The unit intentionally separates pure model-facing rendering/parsing from
//! provider execution so replay, UI presentation, and remote filesystem
//! backends can share the same contracts without a JavaScript bridge.

pub mod diff;
pub mod executor;
pub mod image;
pub mod patch;
pub mod text;

pub use diff::*;
pub use executor::*;
pub use image::*;
pub use patch::*;
pub use text::*;
