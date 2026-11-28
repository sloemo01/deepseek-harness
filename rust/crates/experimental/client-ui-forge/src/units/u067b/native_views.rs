//! Native composite GPUI surfaces already ported in the crate's deep migration unit.
//!
//! These re-exports are intentional integration facades: `u048a` owns the large interactive diff,
//! panel, review, and settings render trees, while this unit owns exact per-component state
//! machines and small chrome adapters. Keeping composite surfaces visible here avoids duplicating
//! thousands of lines of render code while preserving one native integration surface.

pub use crate::units::u048a::ui::{
    ChangesTabView, DiffFileView, DiffMode, ForgePanelView, ReviewPageView, WorktreeSettingsView,
    change_request_card, change_request_glyph, check_glyph, review_thread_row, worktree_progress,
};
