//! `u115b` — Chat snapshot contracts, native text interaction, reading state,
//! scroll-follow ownership, and history navigation policy.
//!
//! DOM-dependent behavior is split into a platform-neutral text/geometry core
//! (this unit) and narrow render-adapter facades. GPUI adapters supply hit-test
//! trees, offsets, and scroll commands; the policy and wire data remain exact.

pub mod scroll;
pub mod snapshot;
pub mod text_interaction;
pub mod text_selection;

pub use scroll::*;
pub use snapshot::*;
pub use text_interaction::*;
pub use text_selection::*;
