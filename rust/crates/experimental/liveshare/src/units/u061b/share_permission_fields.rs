//! Platform-neutral ordering and payload for the owner permission rows.
use crate::units::u049d::{
    ShareCapabilityGroup, ViewerPluginAccess, ViewerPluginPolicy, ViewerPluginPolicyMode,
    ViewerSessionMode,
};
use serde_json::Value;
#[derive(Clone, Debug, PartialEq)]
pub struct SharePermissionDraft {
    pub mode: ViewerSessionMode,
    pub allows_fork: bool,
    pub access: ViewerPluginAccess,
    pub plugins: Vec<ViewerPluginPolicy>,
    pub write_capabilities_supported: bool,
    pub offered: Vec<ShareCapabilityGroup>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharePermissionRow {
    SessionMode,
    UnsupportedNotice,
    ModeHint,
    PtcWarning,
    Fork,
    ForkHint,
    CapabilityPicker,
    EmptyCapabilitiesHint,
}
pub fn permission_rows(draft: &SharePermissionDraft) -> Vec<SharePermissionRow> {
    let mut rows = vec![SharePermissionRow::SessionMode];
    if draft.mode == ViewerSessionMode::Write && !draft.write_capabilities_supported {
        rows.push(SharePermissionRow::UnsupportedNotice)
    }
    rows.push(SharePermissionRow::ModeHint);
    if draft.mode == ViewerSessionMode::Write {
        rows.push(SharePermissionRow::PtcWarning)
    }
    rows.extend([SharePermissionRow::Fork, SharePermissionRow::ForkHint]);
    rows.push(if draft.offered.is_empty() {
        SharePermissionRow::EmptyCapabilitiesHint
    } else {
        SharePermissionRow::CapabilityPicker
    });
    rows
}
pub fn endpoint_enabled(policy: Option<&ViewerPluginPolicy>, endpoint: &str) -> bool {
    policy.is_some_and(|p| {
        matches!(p.mode, ViewerPluginPolicyMode::All)
            || matches!(p.mode, ViewerPluginPolicyMode::Selected)
                && p.endpoints
                    .as_ref()
                    .is_some_and(|eps| eps.iter().any(|ep| ep == endpoint))
    })
}
pub fn plugin_policy_payload(
    plugin: &str,
    mode: ViewerPluginPolicyMode,
    endpoints: Option<Vec<String>>,
) -> Value {
    serde_json::json!({"plugin":plugin,"mode":mode,"endpoints":endpoints})
}
