//! `u120c` — Chat slot contracts and viewport fold-motion ownership.
//!
//! `slots` is the typed native projection of the browser `SlotMap`/inject faces.
//! `motion` is the deterministic platform-neutral fold coordinator; GPUI adapters own
//! measurement, style application, frame scheduling, and hidden-state commits.

pub mod motion;
pub mod slots;

pub use motion::*;
pub use slots::*;
