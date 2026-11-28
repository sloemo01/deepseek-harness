//! Migration unit `u051c`: the forge panel client mount and the review page's
//! list column (`packages/experimental/client-ui-forge/src/client/mount.ts` and
//! `client/review-page/ReviewList.tsx`).
//!
//! `mount` carries the platform-neutral decisions of the client contribution —
//! injected services, worktree constants, toast mapping, the stale-refresh gate,
//! quote numbering, and archive-cleanup notices. `review_lists` derives what the
//! list column shows from the Host's frames. `review_list_ui` is the native GPUI
//! render adapter of the column.

pub mod mount;
pub mod review_list_ui;
pub mod review_lists;
