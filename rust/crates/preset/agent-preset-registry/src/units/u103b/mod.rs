//! Migration unit `u103b`: declarative Agent preset registry.
//!
//! This unit implements the portable registry semantics: validation, roster
//! ordering and localization selection, composition inventory, revision
//! retention, remote error shapes, document rendering, and the durable
//! `agentPreset` projection. Live Loader/fiber mounting is intentionally behind
//! the documented `PresetMountDriver` seam supplied by the Cordis integration.

pub mod composition;
pub mod definition;
pub mod display;
pub mod registry;
pub mod types;

pub use composition::{
    ActiveCompositionModule, AgentPresetComposition, AgentPresetCompositionRow,
    AgentPresetInspection, CompositionRowEnablement, DefinitionComposition, FiberState,
    MountedEntry, RowAudit, active_composition_modules, definition_composition,
    inactive_definition_composition, mount_detail, mounted_composition_rows,
};
pub use definition::{PresetDefinition, entry_list_problem, validate_definition};
pub use display::{
    BuiltInPresetCopyKey, PresetDisplaySource, PresetDisplayText, is_built_in_preset,
    preset_display_text,
};
pub use registry::{
    AgentPreset, AgentPresetRegistry, AgentPresetRegistryConfig, MountedRevision, PresetGeneration,
    PresetMountDriver, RegistrationHandle, duplicate_definition_ids, selection_event_data,
    stringify_entry_yaml,
};
pub use types::{
    AgentPresetDocument, AgentPresetErrorCode, AgentPresetProjectionState, AgentPresetRemoteError,
    AgentPresetRoster, AgentPresetRow, PROJECTION_KEY, PROJECTION_STATE_VERSION, projection_apply,
    projection_init,
};
