//! Migration unit `u154a` for `packages/client/ui-agent-preset`: the presentation
//! components (`AgentPresetLabel`, `AgentPresetSeat`, `AgentPresetSection`,
//! `CreatePluginMenuItem`, `PresetGuideDialog`), `analytics.ts`, and the
//! `settings.agentPreset` dictionaries they render. See `README.md` for the
//! integration contract with the controller unit.

pub mod copy;
mod locales_data;
pub mod model;
pub mod style;
pub mod views;

pub use copy::{AgentPresetCopy, NAMESPACE};
pub use model::*;
pub use views::{
    Action, AgentPresetSeatView, AgentPresetSectionView, GuideClosed, IdAction, PresetGuideDialog,
    SeatActions, SectionActions, create_plugin_menu_item, header_label,
};

/// Host plugin body (`src/index.ts`): the node half has no behavior.
pub fn apply() {}
