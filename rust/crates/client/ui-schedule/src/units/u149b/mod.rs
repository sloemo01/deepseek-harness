//! Migration unit `u149b`: the catalog client surface of
//! `packages/client/ui-schedule` — the `TaskMenu` dropdown as a native GPUI
//! view, the `schedule_create` transcript card model, the Turn-level
//! created-task projection, the catalog/manager namespace copy lookup, and the
//! client entry's composition contract.
//!
//! File-by-file ownership of the oracle sources:
//!
//! | Oracle file | Native port |
//! | --- | --- |
//! | `TaskMenu.tsx` + `TaskMenu.module.css` | [`task_menu`], [`menu_geometry`] |
//! | `catalog-source.ts` | [`catalog`] |
//! | `editor-timing.ts` | `crate::units::u148a::editor_timing` (re-exported) |
//! | `index.ts` (client entry) | [`composition`] |
//! | `locales.ts` / `recommendation-locales.ts` | `crate::units::u148a::locales_data` tables + [`copy`] lookup |
//! | `schedule-create-card.ts` | [`create_card`] |
//! | `schedule-turn.ts` | [`schedule_turn`] |
//!
//! The editor timing projections were already ported inside this crate by the
//! schedule surface unit; it is the same oracle file, so this unit re-exports
//! rather than duplicates it. The catalog source in that unit is a partial,
//! divergent reduction of `catalog-source.ts` (its deletion handling removes
//! ids at the confirming read rather than at the acknowledgement, and it lacks
//! the unsubscribe reset, commit batching, and `retainCreated`), so this unit
//! owns the complete port in [`catalog`], sharing the snapshot types.
//!
//! Cross-lane facades, documented in place:
//!
//! - [`tool_block`]: the ui-tool lane's call/result block types, narrowed to
//!   the fields the card reads.
//! - [`schedule_turn::SessionSurfaceEvent`]: the conversation engine's session
//!   events, narrowed to the fields the Turn projection reads.
//! - [`composition::ScheduleRemote`]: the API lane's `remote.schedule`
//!   service, narrowed to the operations the catalog wiring consumes.
//! - The slot registrations of the oracle `apply` are data constants in
//!   [`composition::SLOT_CONTRIBUTIONS`]; the native shell performs them.

pub mod catalog;
pub mod composition;
pub mod copy;
pub mod create_card;
pub mod menu_geometry;
pub mod schedule_turn;
pub mod task_menu;
pub mod tool_block;

pub use crate::units::u148a::catalog_source::{
    CatalogDeleteOutcome, CatalogSnapshot, CatalogStatus,
};
pub use crate::units::u148a::editor_timing::{
    FrequencyPreset, TimingDraft, default_timing, default_timing_at, rrule_from_draft,
    start_in_zone, system_time_zone, timing_from_draft, timing_from_record, timing_from_record_at,
};
pub use catalog::{CatalogEffect, CatalogInput, CatalogSource, Reduction};
pub use composition::{
    INJECT, InputCorrection, PANEL_ID, SCHEDULE_CATALOG_ACCESS, SCHEDULE_TASK_ID,
    SCHEDULE_TASK_KIND, SLOT_CONTRIBUTIONS, SlotContribution, edit_outcome, input_correction,
    run_outcome,
};
pub use copy::{NS_CATALOG, NS_MANAGER, ScheduleCopy, lookup, lookup_with};
pub use create_card::{
    ScheduleCreateCardModel, narrow_schedule_record, schedule_create_card_model,
};
pub use schedule_turn::{
    SCHEDULE_CREATE_TOOL, ScheduleTurnData, ScheduleTurnState, ScheduleTurnTracker,
    SessionSurfaceEvent, schedule_tasks_for_closing, select_schedule_tasks,
};
pub use task_menu::{
    MenuAlign, TaskMenu, TaskMenuEntry, TaskMenuEvent, TaskMenuItem, TaskMenuLabel,
    TaskMenuSeparator, WalkKey, walk_step,
};
pub use tool_block::{CallHead, ResultContent, ToolBlock, ToolResultBlock, narrow_content_block};
