//! Migration unit `u136b`: turn-aware trajectory ledger and inspector.
//!
//! `model.rs` is the platform-neutral exact derivation layer ported from
//! `TrajectoryTable.tsx`; `view.rs` is its native GPUI render adapter.

pub mod model;
pub mod view;

pub use model::{
    DetailTab, DetailTabItem, ParentRecords, ParsedToolSchema, PromptDiffLine, PromptDiffLineKind,
    RecordPresentationValue, RecordState, RequestPurpose, TableRecord, ToolCallTextParts,
    TrajectoryRequestNumber, TrajectoryUsage,
};
pub use view::{RecordTarget, TrajectoryTable, TrajectoryTableEvent, TrajectoryTableSnapshot};

#[cfg(test)]
mod tests;
