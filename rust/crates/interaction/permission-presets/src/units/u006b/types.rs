//! Pure types of the permission domain: the single home of the wire/persistence
//! vocabulary of `packages/interaction/permission-presets/src/types.ts` plus the
//! preset-table types its host entry declares. Everything here is serialization
//! exact: wire keys are camelCase, event payloads and the projection state use
//! the oracle's literal field names.

use dsh_core::ids::SessionId;
use serde::{Deserialize, Serialize};

// Cross-lane facade: `SandboxMode` is owned by the `dsh-sandbox` migration lane
// (`packages/sandbox/sandbox`) and `ApprovalPolicy` by the `dsh-user-approval`
// lane (`packages/interaction/user-approval`). Neither Rust crate exposes the
// vocabulary yet, so this unit defines the two closed wire enums locally with
// their exact serde spellings; the integration pass is expected to re-export
// the owning crates' types instead.

/// The file-effect sandbox modes, in `SANDBOX_MODES` declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SandboxMode {
    #[serde(rename = "read-only")]
    ReadOnly,
    #[serde(rename = "workspace-write")]
    WorkspaceWrite,
    #[serde(rename = "danger-full-access")]
    DangerFullAccess,
}

impl SandboxMode {
    /// The oracle's `SANDBOX_MODES` constant, in order.
    pub const ALL: [SandboxMode; 3] = [
        SandboxMode::ReadOnly,
        SandboxMode::WorkspaceWrite,
        SandboxMode::DangerFullAccess,
    ];

    /// The exact wire string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }
}

impl std::fmt::Display for SandboxMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The approval policies, in `APPROVAL_POLICIES` declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApprovalPolicy {
    #[serde(rename = "ask")]
    Ask,
    #[serde(rename = "never")]
    Never,
}

impl ApprovalPolicy {
    /// The oracle's `APPROVAL_POLICIES` constant, in order.
    pub const ALL: [ApprovalPolicy; 2] = [ApprovalPolicy::Ask, ApprovalPolicy::Never];

    /// The exact wire string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Never => "never",
        }
    }
}

impl std::fmt::Display for ApprovalPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Presentation for an available preset or the derived `custom` current value.
///
/// `description` is omitted from the wire form when not configured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetOption {
    /// Stable option value: a configured preset key, live `auto`, or derived `custom`.
    pub value: String,
    /// The display label.
    pub name: String,
    /// One user-facing sentence on what the value means; omitted when not configured.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub description: Option<String>,
}

/// Process-level permission catalog. It changes with live contributions and is
/// deliberately separate from Session history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionCatalog {
    /// Every currently selectable preset, in contribution order.
    pub options: Vec<PresetOption>,
    /// Configured presets eligible as defaults for future sessions.
    pub default_options: Vec<PresetOption>,
    /// Effective default when the Config field is omitted.
    pub default_preset: String,
}

/// Whole `permissions` Session projection: current durable selection only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionSelection {
    /// The effective current value: a configured preset key, `auto`, or `custom`.
    pub current_value: String,
}

/// Request of the `permissionPresets.set` Remote: switch one live Session to
/// another preset. The call's `session` resource is the Session named here, so
/// the Gateway decides access before any preset is resolved or written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionPresetSetRequest {
    /// Live Session whose knobs the switch writes.
    pub session_id: SessionId,
    /// Preset name to switch to; an unknown name refuses the call without writing.
    pub preset: String,
}

/// One preset's sandbox/approval bundle and optional client presentation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetSpec {
    /// The `sandbox/mode` value the preset writes through.
    pub sandbox: SandboxMode,
    /// The `approval/policy` value the preset writes through.
    pub approval: ApprovalPolicy,
    /// The display label a client shows for this preset; the raw table key when omitted.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    /// One user-facing sentence on what the preset means; omitted when not configured.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub description: Option<String>,
}

/// Returned when effective knob values match no available preset. Clients may
/// show it as the current value, but it is never a switch target or event payload.
pub const CUSTOM_PRESET: &str = "custom";

/// Canonical identity of the experimental per-call review preset.
pub const AUTO_PRESET: &str = "auto";

/// Fixed execution bundle for the live Auto integration. `ask` routes reviewer
/// denials to the user; a stored Auto identity also matches `never`, which a
/// delegated child pins so its reviewer denials stay final.
pub const AUTO_PRESET_SPEC: PresetSpec = PresetSpec {
    sandbox: SandboxMode::DangerFullAccess,
    approval: ApprovalPolicy::Ask,
    name: None,
    description: None,
};

/// The session event type carrying the durable preset selection.
pub const PERMISSION_PRESET_EVENT: &str = "permission/preset";
/// The session event type carrying the sandbox-mode knob.
pub const SANDBOX_MODE_EVENT: &str = "sandbox/mode";
/// The session event type carrying the approval-policy knob.
pub const APPROVAL_POLICY_EVENT: &str = "approval/policy";
/// The session event type terminating a constructor seed prefix.
pub const SESSION_END_SEED_EVENT: &str = "session/end-seed";
/// The payload-free process event announcing a catalog invalidation.
pub const CATALOG_CHANGED_EVENT: &str = "permission-presets/catalog-changed";
/// The `permissions` projection key of `SessionProjectionMap`.
pub const PERMISSIONS_PROJECTION_KEY: &str = "permissions";
/// The projection unit's durable state version (the oracle's `stateVersion: 2`).
pub const PERMISSIONS_STATE_VERSION: u32 = 2;

/// The `/permission` command's stable definition id, branded in the oracle.
pub const PERMISSION_COMMAND_DEFINITION_ID: &str = "@deepseek-ai/dsh-permission-presets";
/// The `/permission` command name.
pub const PERMISSION_COMMAND_NAME: &str = "permission";
/// The `/permission` command description.
pub const PERMISSION_COMMAND_DESCRIPTION: &str =
    "Switch the permission preset (sandbox mode + approval policy)";
/// The `/permission` command input hint.
pub const PERMISSION_COMMAND_INPUT_HINT: &str = "<preset>";
