//! Migration unit `u148b`: the native-style oracle of
//! `packages/client/ui-schedule/src/client/TaskManagerPage.module.css`.
//!
//! The CSS module is the complete visual contract for the task manager page:
//! geometry, responsive breakpoints, focus/hover/selected/disabled/ended
//! states, scroll-rail dimensions, line clamps and palette-token routing.  The
//! GPUI renderers in the neighboring units consume this platform-neutral style
//! model instead of re-encoding pixel values at each paint site.

pub mod style;

pub use style::*;
