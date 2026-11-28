//! The `permissions` Session projection unit: the fold over the three
//! whole-value knob events (`permission/preset`, `sandbox/mode`,
//! `approval/policy`) plus the constructor-seed boundary, and the
//! current-value-only wire view. This module is the unit the cross-lane
//! session-projection registry (`dsh-session-projection`, still a migration
//! placeholder) is expected to register under key `permissions` with
//! `stateVersion` 2; the service folds the same events through the identical
//! function, so both readers can never diverge.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u006b::types::{
    APPROVAL_POLICY_EVENT, ApprovalPolicy, PERMISSION_PRESET_EVENT, PermissionSelection,
    SANDBOX_MODE_EVENT, SESSION_END_SEED_EVENT, SandboxMode,
};

/// The projection unit's knob state: the last seen value of each knob event,
/// `None` before an override (composition defaults apply at view time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnobState {
    /// Last `permission/preset` payload, or `None`.
    pub preset: Option<String>,
    /// Last `sandbox/mode` payload, or `None`.
    pub sandbox: Option<SandboxMode>,
    /// Last `approval/policy` payload, or `None`.
    pub approval: Option<ApprovalPolicy>,
}

/// State for the empty log: every knob at its composition default.
pub const EMPTY_KNOBS: KnobState = KnobState {
    preset: None,
    sandbox: None,
    approval: None,
};

/// Projection state for permission overrides and constructor-seed status.
///
/// Serialization is exact against the oracle's strict zod schema: the keys
/// `preset`, `sandbox`, `approval`, `seeded`, no more, with null for absent
/// knob values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionProjectionState {
    pub preset: Option<String>,
    pub sandbox: Option<SandboxMode>,
    pub approval: Option<ApprovalPolicy>,
    /// Whether the log contains a constructor-seed boundary.
    pub seeded: bool,
}

impl PermissionProjectionState {
    /// The oracle's `init`: every knob at its composition default, unseeded.
    pub fn init() -> Self {
        Self {
            preset: None,
            sandbox: None,
            approval: None,
            seeded: false,
        }
    }

    /// Read the knob half of the state.
    pub fn knobs(&self) -> KnobState {
        KnobState {
            preset: self.preset.clone(),
            sandbox: self.sandbox,
            approval: self.approval,
        }
    }
}

/// One-event permission-state transition (the projection unit's `apply`).
///
/// Unrelated events return the same state unchanged — the registry's change
/// gate relies on value equality, so this function never touches unrelated
/// fields.
pub fn apply_permission_event(
    state: &PermissionProjectionState,
    kind: &str,
    data: &Value,
) -> PermissionProjectionState {
    match kind {
        k if k == PERMISSION_PRESET_EVENT => {
            let mut next = state.clone();
            if let Some(preset) = data.get("preset").and_then(Value::as_str) {
                next.preset = Some(preset.to_owned());
            }
            next
        }
        k if k == SANDBOX_MODE_EVENT => {
            let mut next = state.clone();
            if let Some(mode) = data
                .get("mode")
                .and_then(|v| serde_json::from_value::<SandboxMode>(v.clone()).ok())
            {
                next.sandbox = Some(mode);
            }
            next
        }
        k if k == APPROVAL_POLICY_EVENT => {
            let mut next = state.clone();
            if let Some(policy) = data
                .get("policy")
                .and_then(|v| serde_json::from_value::<ApprovalPolicy>(v.clone()).ok())
            {
                next.approval = Some(policy);
            }
            next
        }
        k if k == SESSION_END_SEED_EVENT => {
            let mut next = state.clone();
            next.seeded = true;
            next
        }
        _ => state.clone(),
    }
}

/// Fold one ordered event prefix into the permission projection state.
pub fn fold_events<'a>(
    events: impl IntoIterator<Item = (&'a str, &'a Value)>,
) -> PermissionProjectionState {
    let mut state = PermissionProjectionState::init();
    for (kind, data) in events {
        state = apply_permission_event(&state, kind, data);
    }
    state
}

/// Whether one committed event kind is permission-relevant: unrelated events
/// must not notify the change feed.
pub fn is_permission_event(kind: &str) -> bool {
    kind == PERMISSION_PRESET_EVENT
        || kind == SANDBOX_MODE_EVENT
        || kind == APPROVAL_POLICY_EVENT
        || kind == SESSION_END_SEED_EVENT
}

/// The oracle's wire `view`: only the effective current value reaches the
/// client; options come from the process-level catalog Remote.
pub fn wire_view(current_value: String) -> PermissionSelection {
    PermissionSelection { current_value }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn folds_latest_preset_and_steps_over_unrelated_events() {
        let mut state = PermissionProjectionState::init();
        assert_eq!(state.knobs(), EMPTY_KNOBS);
        state = apply_permission_event(
            &state,
            "permission/preset",
            &json!({"preset": "danger-full-access"}),
        );
        state = apply_permission_event(
            &state,
            "permission/preset",
            &json!({"preset": "workspace-write"}),
        );
        assert_eq!(state.preset.as_deref(), Some("workspace-write"));
        // Non-preset events never disturb the recorded selection.
        state = apply_permission_event(&state, "sandbox/mode", &json!({"mode": "read-only"}));
        assert_eq!(state.preset.as_deref(), Some("workspace-write"));
        assert_eq!(state.sandbox, Some(SandboxMode::ReadOnly));
    }

    #[test]
    fn unrelated_events_change_nothing() {
        let state = PermissionProjectionState::init();
        let next = apply_permission_event(&state, "turn/start", &json!({"turn": 1}));
        assert_eq!(state, next);
    }

    #[test]
    fn end_seed_marks_seeded() {
        let state = PermissionProjectionState::init();
        let next = apply_permission_event(&state, "session/end-seed", &json!({}));
        assert!(next.seeded);
    }

    #[test]
    fn persisted_state_matches_the_strict_oracle_schema() {
        let state = PermissionProjectionState {
            preset: Some("workspace-write".to_owned()),
            sandbox: Some(SandboxMode::WorkspaceWrite),
            approval: Some(ApprovalPolicy::Ask),
            seeded: false,
        };
        let value = serde_json::to_value(&state).unwrap();
        assert_eq!(
            value,
            json!({
                "preset": "workspace-write",
                "sandbox": "workspace-write",
                "approval": "ask",
                "seeded": false,
            })
        );
        let roundtrip: PermissionProjectionState = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, state);

        let empty = serde_json::to_value(PermissionProjectionState::init()).unwrap();
        assert_eq!(
            empty,
            json!({"preset": null, "sandbox": null, "approval": null, "seeded": false})
        );
    }
}
