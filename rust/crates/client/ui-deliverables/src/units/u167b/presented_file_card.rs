//! One declared file's delivery card, ported from
//! `client/PresentedFileCard.tsx`.
//!
//! The oracle draws the file-type tile, the basename title with the full
//! resolved path as its disambiguating tooltip, the open-in-workspace preview
//! gesture, the context-menu trigger props for the file, and the contributed
//! native file actions; gesture status (opening/revealing spinner, error and
//! native-unavailable copy) is published per action URL by the shared open
//! controller. In the native assembly these rows are the items of the
//! delivered-files card the boundary re-exports.

pub use crate::units::u167a::cards::{DeliveredFilesCard, OpenPreview, RenderFileActions};
pub use crate::units::u167a::host::{PresentedOpenOutcome, PresentedOpenPhase};
