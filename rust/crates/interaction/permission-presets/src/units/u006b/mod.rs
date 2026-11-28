//! Migration unit `u006b`: user-facing permission presets over the independent
//! sandbox-mode and approval-policy knobs.
//!
//! Port of `packages/interaction/permission-presets` (`src/index.ts`,
//! `src/types.ts`, `src/client.ts` — the client namespace is a pure re-export
//! of the types outlet, so this module tree serves both consumers):
//!
//! - [`types`]: the wire/persistence vocabulary — the `permissions`
//!   projection payload types, the catalog Remote shapes, the preset table
//!   types, and the reserved preset constants.
//! - [`projection`]: the `permissions` Session projection unit (key
//!   `permissions`, state version 2) — the knob fold and its strict persisted
//!   state.
//! - [`session`]: narrow cross-lane facades for the live Session log and the
//!   live-session registry, plus an in-memory implementation.
//! - [`service`]: the [`service::PermissionPresetService`] — write paths
//!   (`set`, the `set` Remote, the `/permission` command handler), the Auto
//!   integration hook, the process catalog, and new-session pinning.
//!
//! Cross-lane facades an integration pass must wire (each documented at its
//! definition): the real `dsh-session` Session implements
//! [`session::PermissionSession`]; `ctx.sessions` implements
//! [`session::LiveSessions`]; the session-projection registry registers the
//! [`projection`] fold; `agent/created` invokes
//! [`service::PermissionPresetService::pin_initial_permission`] before
//! creation completes; the commands registry binds
//! [`service::PermissionPresetService::handle_permission_command`] under the
//! `/permission` definition constants in [`types`].

pub mod projection;
pub mod service;
pub mod session;
pub mod types;

pub use projection::{
    EMPTY_KNOBS, KnobState, PermissionProjectionState, apply_permission_event, fold_events,
    is_permission_event, wire_view,
};
pub use service::{
    AutoRegistration, BAD_REQUEST, CommandOutcome, PermissionError, PermissionPresetService,
    PermissionPresetsConfig, PermissionPresetsConfigFile, PermissionSettings, PresetTable,
    RemoteError, SERVICE_KEY, VolatileString, set_approval_policy, set_sandbox_mode,
    volatile_constant,
};
pub use session::{LiveSessions, MemorySession, PermissionSession, SessionEventView};
pub use types::{
    APPROVAL_POLICY_EVENT, AUTO_PRESET, AUTO_PRESET_SPEC, ApprovalPolicy, CATALOG_CHANGED_EVENT,
    CUSTOM_PRESET, PERMISSION_COMMAND_DEFINITION_ID, PERMISSION_COMMAND_DESCRIPTION,
    PERMISSION_COMMAND_INPUT_HINT, PERMISSION_COMMAND_NAME, PERMISSION_PRESET_EVENT,
    PERMISSIONS_PROJECTION_KEY, PERMISSIONS_STATE_VERSION, PermissionCatalog,
    PermissionPresetSetRequest, PermissionSelection, PresetOption, PresetSpec, SANDBOX_MODE_EVENT,
    SESSION_END_SEED_EVENT, SandboxMode,
};
