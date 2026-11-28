//! The turn-tail changed-files card, ported from `client/ChangedFiles.tsx`
//! and `client/ChangedFiles.module.css`.
//!
//! Behavior ported in the shared implementation this boundary re-exports:
//!
//! - A single-file turn draws only the header; multi-file turns draw the
//!   header plus a folded row list capped at [`COLLAPSED_ROWS`] = 4 rows with
//!   an expand/collapse toggle carrying the total count in its label and
//!   aria copy.
//! - The header opens the turn's review in the right Sidebar on the row's
//!   original summary index; a single file opens index 0.
//! - Rows and the single-file header preview their comparison after a 500ms
//!   hover dwell inside a width-anchored overlay; moving away cancels the
//!   dwell or dismisses the overlay, and the preview mounts its diff read
//!   only while open.
//! - Binary and oversized files replace the added/deleted counts with their
//!   localized badges; counts use `en-US` grouping.
//! - The hidden resolved-path description spans the oracle uses for
//!   `aria-describedby` are the preview overlay's path line in the native
//!   information structure.
//!
//! CSS-module parity (row height, padding, radius, hover and stat colors,
//! the fold toggle's typography) lives in the shared theme/metric foundation
//! the view reads.

pub use crate::units::u167a::cards::{
    COLLAPSED_ROWS, ChangedFilesCard, DiffStateAt, FileType, LoadChangesDiff, OpenReview,
    classify_file_type,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fold_cap_is_the_oracle_constant() {
        assert_eq!(COLLAPSED_ROWS, 4);
    }

    #[test]
    fn file_type_classification_follows_the_oracle_extension_table() {
        assert_eq!(classify_file_type("/w/x.rs"), FileType::Code);
        assert_eq!(classify_file_type("/w/x.md"), FileType::Markdown);
        assert_eq!(classify_file_type("/w/x.png"), FileType::Image);
        assert_eq!(classify_file_type("/w/x.pdf"), FileType::Pdf);
        assert_eq!(classify_file_type("/w/README"), FileType::Markdown);
        assert_eq!(classify_file_type("/w/x.xyz"), FileType::Other);
    }
}
