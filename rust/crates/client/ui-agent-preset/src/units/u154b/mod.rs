//! Migration unit `u154b` for `packages/client/ui-agent-preset`: the
//! agent-preset roster state machines, their locale dictionaries, and the
//! plugin body that wires the hero chip, session-header label, Add-plugin
//! menu action, and the Settings › Agent presets section.
//!
//! The GPUI views (`AgentPresetSeat`, `AgentPresetLabel`, `AgentPresetSection`,
//! `CreatePluginMenuItem`, `PresetGuideDialog`) belong to unit `u154a`; they
//! consume the injected faces defined in [`plugin`] and observe the stores
//! through [`gpui_bind::observe_store`]. See `README.md` for the integration
//! contract.
//!
//! All controllers are single-threaded (`Rc`/`RefCell`) like the browser
//! originals and must run on the GPUI foreground executor.

pub mod analytics;
pub mod display;
pub mod gpui_bind;
pub mod locale;
mod locales_data;
pub mod plugin;
pub mod remote;
pub mod seat_store;
pub mod section_store;
pub mod settings_store;
pub mod store;
pub mod types;
pub mod u003_sessions;

pub use locale::{AgentPresetCopy, LOCALE_NAMESPACE, PresetCopy};
pub use plugin::{AgentPresetPlugin, AgentPresetPluginDeps};
pub use seat_store::{AgentPresetApplyOutcome, AgentPresetSeatController, AgentPresetSeatState};
pub use section_store::{AgentPresetSectionController, AgentPresetSectionState, PresetView};
pub use settings_store::{
    AGENT_PRESET_SETTINGS_NS, AgentPresetSettingsController, AgentPresetSettingsState,
    write_default_preset,
};
pub use store::SnapshotStore;
pub use types::*;

#[cfg(test)]
mod tests;
