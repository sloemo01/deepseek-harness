//! The closing turn's deliverables assembly, ported from
//! `client/Deliverables.tsx` and `client/Deliverables.module.css`.
//!
//! Behavior ported in the shared implementation this boundary re-exports:
//!
//! - `selectDeliverables` claims turns with a change announcement or declared
//!   files and declines both-null turns before mount.
//! - The changed-files card appears only once the Host has served the
//!   announced summary and it lists at least one file; a summary the Host no
//!   longer serves leaves no card. The developer-tools `showCodeDiff` switch
//!   gates the whole changed-files surface.
//! - Declared files render as [`super::presented_file_card`] rows capped at
//!   [`COLLAPSED_PRESENTED_COUNT`] = 4 with the same expand/collapse toggle
//!   semantics as the changed-files fold.
//! - Host metadata errors draw the retry row; an unavailable host draws the
//!   unavailable line; each card's action slot owner carries the exact
//!   `presentedFileUrl` action route, availability, and pending derivation.

pub use crate::units::u167a::cards::DeliveredFilesCard;
pub use crate::units::u167a::cards::{COLLAPSED_PRESENTED_COUNT, DeliverablesTailView};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presented_fold_cap_is_the_oracle_constant() {
        assert_eq!(COLLAPSED_PRESENTED_COUNT, 4);
    }
}
