//! Native GPUI client components migrated from `ReviewThreads.tsx` and
//! `WorktreeProgress.tsx`.
//!
//! Platform-neutral state derivation, copy interpolation, write models, and
//! markdown projection live beside the render adapters so a future browser UI
//! can reuse them without depending on GPUI.

pub mod copy;
pub mod markdown;
pub mod review_threads;
pub mod worktree_progress;
