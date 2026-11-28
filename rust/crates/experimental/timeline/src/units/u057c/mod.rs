//! Native Timeline client composition and style contract.
//!
//! The TypeScript client entry point composes stores, locale propagation, sidebar and
//! conversation slots, auto-open behavior, and `timeline.css`. GPUI has no CSS cascade;
//! [`style`] carries the exact measurements and semantic-token intent as native values,
//! while [`registration`] exposes the deterministic composition/state-machine behavior
//! for the host integration seam.

pub mod copy;
pub mod registration;
pub mod style;

pub use copy::{TIMELINE_MESSAGES, lookup, translate};
pub use registration::*;
pub use style::*;
