//! Migration unit `u128b`: the dockkit embedder contract, measurement rules,
//! pointer-gesture ownership, internal render prop shares, and native style
//! constants.
//!
//! Native Rust port of `packages/client/ui-dockkit`'s `contract/**`,
//! `components/measure.ts`, `components/pointer.ts`, `components/render.ts`,
//! and `components/dockkit.module.css`. The layout model in [`types`] is the
//! canonical contract type set consumed by the engine unit (`u128c`); behavior
//! is platform-neutral except for explicit pointer/measurement adapter
//! facades, which GPUI renderers implement at the event/layout boundary.

pub mod adapter;
pub mod measure;
pub mod pointer;
pub mod render;
pub mod stylesheet;
pub mod types;

pub use adapter::{DockIntents, DockLabels, DropZoneLabels, TabMenuExtras, TabRenderer};
pub use measure::{
    MeasureNode, MeasuredStyle, NO_RECT, UNMEASURED, chip_minimum, divider_size, fit_of,
    measure_pane_fits, pane_elements, px, same_fits, split_control_footprint,
};
pub use pointer::{
    GestureFollowers, GestureOwner, PointerCaptureTarget, PointerEventData, PointerFollowers,
    PointerId, SharedCaptureTarget, capture_pointer,
};
pub use render::{
    GetTabTriggerProps, PaneCallbacks, SplitBlock, TabTriggerHandlers, TriggerContextMenuEvent,
    TriggerKeyEvent,
};
pub use types::*;

#[cfg(test)]
mod tests;
