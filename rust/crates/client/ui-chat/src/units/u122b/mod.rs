//! `u122b` — turn-aware Chat viewport geometry and fold motion.
//!
//! Native port of `packages/client/ui-chat/src/client/chat/use-chat-viewport.ts`
//! and the platform-neutral math of `flow-motion.ts` /
//! `use-scroll-follow.ts`.
//!
//! ## Architecture
//!
//! The TypeScript oracle is built directly on the DOM: `scrollTop` writes with
//! native clamping, `getBoundingClientRect` reads, `hidden`/`data-*`
//! attributes, CSS transitions, and `requestAnimationFrame`. The native port
//! keeps every policy and geometry decision exact and platform-neutral:
//!
//! - [`surface::ChatSurface`] is the adapter facade for every DOM primitive
//!   the oracle reads or writes. The GPUI chat-flow view implements it over
//!   its scroll handle and row layout index.
//! - [`viewport::ChatViewport`] ports the oracle's attribution, paging,
//!   closing-shrink compensation, capture/navigation, and history
//!   classification logic method-for-method.
//! - [`fold_driver::FoldDriver`] ports the input fold batch driver: the tail
//!   and reader landings, fold-room reserves, and per-frame scroll writes.
//! - [`motion`] ports the batch timing and per-box frame math
//!   (`batch_progress`, `fold_box_frames`, `revealed_share`) with the exact
//!   user-visible timing constants.
//!
//! ## Integration obligations
//!
//! - The GPUI adapter owns the frame clock (animation frames), the row-write
//!   mechanics (applying `FoldBoxFrame` sizes/opacities/translates), the
//!   `inputFold` sibling-spacing marker, and the event plumbing that feeds
//!   `history_*` input state and `on_scroll`-equivalent invalidation.
//! - `useChatViewport`'s React binding (`attach` in a layout effect) becomes
//!   the adapter's view lifecycle: construct on mount, `detach` on unmount.
//! - Reduced-motion detection (`matchMedia('(prefers-reduced-motion: reduce)')`)
//!   is a platform setting the adapter supplies; the batch math treats it as
//!   an input exactly as the oracle does.
//! - Browser scroll anchoring does not exist in GPUI; `supports_scroll_anchoring`
//!   defaults to `false`, so `historyConsumption` selects `unavailable` where
//!   the oracle would use native anchoring. This is the correct native
//!   behavior: the compensation the browser provided implicitly is already
//!   performed explicitly by `preserve`/`applyPaging`.

pub mod fold_driver;
pub mod motion;
pub mod surface;
pub mod viewport;

pub use fold_driver::{FoldBeginInput, FoldDriver};
pub use motion::{
    CLOSE_DELAY_MS, CLOSE_MS, FADE_OUT_MS, FoldBoxFrame, InputFoldBox, REDUCED_MOTION_ELAPSED_MS,
    SETTLE_SLACK_MS, batch_progress, fold_box_frames, revealed_share,
};
pub use surface::{ChatSurface, Rect, ViewportMetrics, scroll_metrics};
pub use viewport::{
    ChatViewport, FoldReader, HistoryConsumption, MotionState, PagingGroup, PagingPosition,
    ShrinkAnchor, ViewportEvents, ViewportIntent, ViewportLanding, ViewportScroll,
    ViewportScrollEvent, ViewportTurnItem, find_anchor, write_spacer,
};
