//! The `changes-review` right-Sidebar tab body, ported from
//! `client/ReviewTab.tsx` and `client/ReviewTab.module.css`.
//!
//! Behavior ported in the shared implementation this boundary re-exports:
//!
//! - The selector lists the summary's files with their added/deleted counts
//!   or binary/oversized badges; selecting a row shows that file's
//!   turn-start/turn-end comparison and writes the tab's `selected` index.
//! - The first navigation seeds a side-by-side, unwrapped view; the split and
//!   wrap toggles write the tab bucket and persist per tab.
//! - The header carries the file actions slot owner for the open-in-app
//!   gestures, with the same availability/pending derivation as the delivery
//!   cards, and the resolved path copy line.
//! - Summary and comparison reads mount exactly as the oracle's effects:
//!   the summary once per announcement, the comparison once per selected
//!   file and again after a failure.

pub use crate::units::u167a::review::{
    FileActionOwner, LoadDiff, OpenChanged, OpenResource, PresentedActionInput, ReviewTabState,
    ReviewTabView, changes_review_title,
};
