//! Migration unit `u132a`: the trajectory ledger engine.
//!
//! Native Rust port of the presentation-free behavior of
//! `packages/client/ui-trajectory`: the full locale dictionaries
//! ([`locales`], all 8 languages × 199 keys), record data and formatting
//! ([`types`]), Markdown preview extraction ([`preview`]), the code inspector
//! ([`code_program`]), virtual-row projection ([`virtual_rows`]), the
//! incremental search index ([`search_index`]), timeline projections
//! ([`timeline`]), event-to-view conversion ([`event_projection`]), viewing
//! preferences ([`stores`]), and copy markers ([`copy_codes`]). Cross-lane
//! model types (conversation nodes, request views) arrive through the narrow
//! documented facades in [`facade`].

pub mod code_program;
pub mod copy_codes;
pub mod event_projection;
pub mod facade;
pub mod layout;
pub mod locales;
pub mod model;
pub mod preview;
pub mod search_index;
pub mod stores;
pub mod timeline;
pub mod types;
pub mod virtual_rows;

pub use code_program::{CodeProgram, ProgramLanguage, code_program, is_program_tool};
pub use copy_codes::COMPACTION_INTERRUPTED_ERROR;
pub use locales::{NS, TrajectoryLocale, Translator, translate};
pub use model::{TrajectoryGroupModel, TrajectoryTurnModel};
pub use preview::{MarkdownPlainTextMode, extract_markdown_plain_text, trajectory_preview_text};
pub use search_index::TrajectorySearchIndex;
pub use timeline::{
    TrajectoryTimeRange, TrajectoryTimelineMode, TrajectoryTimelineModel, TrajectoryTimelineSpan,
    TrajectoryTimelineTurnBoundary, derive_trajectory_timeline, format_timeline_offset,
    trajectory_timeline_focus_indexes,
};
pub use types::{
    AssistantMetricDetail, SessionToolResultRequest, SessionToolResultValue, TrajectoryCellKind,
    TrajectoryCellProps, TrajectorySourceBlock, format_duration_millis, format_elapsed_seconds,
    trajectory_record_id,
};
pub use virtual_rows::{
    CollapsedSummaryKind, TrajectoryVirtualRow, TrajectoryVirtualRowEntry,
    VirtualizableTrajectoryRecord, group_trajectory_virtual_rows, trajectory_virtual_record_key,
};

#[cfg(test)]
mod tests;
