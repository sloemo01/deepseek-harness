//! Stored-share permission editing and its GPUI presentation model.
//!
//! Native counterpart of `client/ShareEditPanel.tsx`.  The controller keeps host-confirmed
//! values separate from unsaved owner picks and performs the permission/capability writes in
//! the source file's exact order.

use std::collections::VecDeque;

use serde_json::Value;

use crate::units::u049a::liveshare_t;
use crate::units::u049d::{
    AccessMode, CreatedShare, LiveshareError, OwnerShareView, SetShareCapabilitiesRequest,
    ShareAccess, ShareCapabilityGroup, UpdateSharePermissionsRequest, ViewerPluginAccess,
    ViewerPluginPolicy, ViewerPluginPolicyMode, ViewerSessionMode,
};
use crate::units::u058c::OwnerSharesClient;
use dsh_ui_prelude::Locale;

/// Browser-safe summary of the persisted ACL scope for one share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfirmedShareAccess {
    pub mode: AccessMode,
    pub selected_count: usize,
    pub deployment_count: usize,
}

/// Normalize the owner-list access payload into the summary the panel prints.
pub fn read_access(value: Option<&ShareAccess>) -> Option<ConfirmedShareAccess> {
    let access = value?;
    if !matches!(
        access.mode.stored(),
        AccessMode::Open | AccessMode::Selected
    ) {
        return None;
    }
    Some(ConfirmedShareAccess {
        mode: access.mode.stored(),
        selected_count: access.selected.len(),
        deployment_count: access.deployment_allowed_subject_ids.len(),
    })
}

/// Read one tier a host reported, including the withdrawn `fork-readonly` spelling.
pub fn read_session_mode_value(value: &Value) -> Option<ViewerSessionMode> {
    match value.as_str()? {
        "fork-readonly" | "view" => Some(ViewerSessionMode::View),
        "write" => Some(ViewerSessionMode::Write),
        _ => None,
    }
}

/// Endpoints one policy exposes under the currently offered catalog.
pub fn policy_endpoints(
    offered: &[ShareCapabilityGroup],
    policy: &ViewerPluginPolicy,
) -> Vec<String> {
    let endpoints = offered
        .iter()
        .find(|group| group.plugin == policy.plugin)
        .map(|group| &group.endpoints);
    let Some(offered_endpoints) = endpoints else {
        return Vec::new();
    };
    match policy.mode {
        ViewerPluginPolicyMode::All => offered_endpoints.clone(),
        ViewerPluginPolicyMode::None => Vec::new(),
        ViewerPluginPolicyMode::Selected => policy
            .endpoints
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|endpoint| offered_endpoints.contains(endpoint))
            .cloned()
            .collect(),
    }
}

/// Whether one endpoint is exposed by a share's policies.
pub fn endpoint_selected(
    offered: &[ShareCapabilityGroup],
    selection: &[ViewerPluginPolicy],
    plugin: &str,
    endpoint: &str,
) -> bool {
    selection
        .iter()
        .find(|policy| policy.plugin == plugin)
        .is_some_and(|policy| {
            policy_endpoints(offered, policy)
                .iter()
                .any(|item| item == endpoint)
        })
}

fn replace_policy(
    selection: &[ViewerPluginPolicy],
    policy: ViewerPluginPolicy,
) -> Vec<ViewerPluginPolicy> {
    let mut next: Vec<_> = selection
        .iter()
        .filter(|entry| entry.plugin != policy.plugin)
        .cloned()
        .collect();
    next.push(policy);
    next
}

/// Exposure choices of the plugin picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginExposure {
    None,
    All,
    Partial,
}

/// Set one plugin's exposure, keeping the other plugins in their current order.
pub fn set_plugin_exposure(
    offered: &[ShareCapabilityGroup],
    selection: &[ViewerPluginPolicy],
    plugin: &str,
    exposure: PluginExposure,
) -> Vec<ViewerPluginPolicy> {
    match exposure {
        PluginExposure::None => selection
            .iter()
            .filter(|policy| policy.plugin != plugin)
            .cloned()
            .collect(),
        PluginExposure::All => replace_policy(
            selection,
            ViewerPluginPolicy {
                plugin: plugin.to_owned(),
                mode: ViewerPluginPolicyMode::All,
                endpoints: None,
            },
        ),
        PluginExposure::Partial => {
            let endpoints = selection
                .iter()
                .find(|policy| policy.plugin == plugin)
                .map(|policy| policy_endpoints(offered, policy))
                .unwrap_or_default();
            let mut endpoints = endpoints;
            endpoints.sort();
            replace_policy(
                selection,
                ViewerPluginPolicy {
                    plugin: plugin.to_owned(),
                    mode: ViewerPluginPolicyMode::Selected,
                    endpoints: Some(endpoints),
                },
            )
        }
    }
}

/// Select or clear one endpoint for a plugin.
pub fn set_endpoint_selected(
    offered: &[ShareCapabilityGroup],
    selection: &[ViewerPluginPolicy],
    plugin: &str,
    endpoint: &str,
    selected: bool,
) -> Vec<ViewerPluginPolicy> {
    let Some(group) = offered.iter().find(|group| group.plugin == plugin) else {
        return selection.to_vec();
    };
    if !group.endpoints.iter().any(|item| item == endpoint) {
        return selection.to_vec();
    }
    let mut endpoints: Vec<String> = selection
        .iter()
        .find(|policy| policy.plugin == plugin)
        .map(|policy| policy_endpoints(offered, policy))
        .unwrap_or_default();
    endpoints.retain(|item| item != endpoint);
    if selected {
        endpoints.push(endpoint.to_owned());
    }
    endpoints.sort();
    endpoints.dedup();
    replace_policy(
        selection,
        ViewerPluginPolicy {
            plugin: plugin.to_owned(),
            mode: ViewerPluginPolicyMode::Selected,
            endpoints: Some(endpoints),
        },
    )
}

/// Narrow one policy list to what the host currently offers, dropping closed plugins.
pub fn selection_for_offered(
    offered: &[ShareCapabilityGroup],
    selection: &[ViewerPluginPolicy],
) -> Vec<ViewerPluginPolicy> {
    let mut narrowed = Vec::new();
    for group in offered {
        let Some(policy) = selection.iter().find(|entry| entry.plugin == group.plugin) else {
            continue;
        };
        match policy.mode {
            ViewerPluginPolicyMode::None => {}
            ViewerPluginPolicyMode::All => narrowed.push(ViewerPluginPolicy {
                plugin: group.plugin.clone(),
                mode: ViewerPluginPolicyMode::All,
                endpoints: None,
            }),
            ViewerPluginPolicyMode::Selected => {
                let mut endpoints: Vec<String> = policy
                    .endpoints
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .filter(|endpoint| group.endpoints.contains(endpoint))
                    .cloned()
                    .collect();
                endpoints.sort();
                if !endpoints.is_empty() {
                    narrowed.push(ViewerPluginPolicy {
                        plugin: group.plugin.clone(),
                        mode: ViewerPluginPolicyMode::Selected,
                        endpoints: Some(endpoints),
                    });
                }
            }
        }
    }
    narrowed
}

/// The endpoints one policy list exposes, as comparable sorted keys.
pub fn selection_keys(
    offered: &[ShareCapabilityGroup],
    selection: &[ViewerPluginPolicy],
) -> Vec<String> {
    let mut keys = Vec::new();
    for policy in selection {
        for endpoint in policy_endpoints(offered, policy) {
            keys.push(format!("{}\0{endpoint}", policy.plugin));
        }
    }
    keys.sort();
    keys
}

/// Whether two sorted key lists name exactly the same endpoints once each.
pub fn same_keys(left: &[String], right: &[String]) -> bool {
    left == right
}

/// Stored values, owner picks, and save/poll state of the editable share panel.
pub struct ShareEditController {
    pub access: Option<ConfirmedShareAccess>,
    pub offered: Vec<ShareCapabilityGroup>,
    pub stored_plugin_access: ViewerPluginAccess,
    pub stored_capabilities: Vec<ViewerPluginPolicy>,
    pub stored_expires_at: Option<String>,
    pub stored_mode: Option<ViewerSessionMode>,
    pub stored_fork: bool,
    pub picked_plugin_access: Option<ViewerPluginAccess>,
    pub picked_capabilities: Option<Vec<ViewerPluginPolicy>>,
    pub picked_mode: Option<ViewerSessionMode>,
    pub picked_fork: Option<bool>,
    pub picked_expiry: bool,
    pub save_busy: bool,
    pub save_notice: String,
    pub save_error: String,
    pub discard_warned: bool,
    pub editable_share: Option<String>,
    permission_share: Option<String>,
    link_adoptions: VecDeque<String>,
    locale: Locale,
}

impl ShareEditController {
    pub fn new(locale: Locale) -> Self {
        Self {
            access: None,
            offered: Vec::new(),
            stored_plugin_access: ViewerPluginAccess::None,
            stored_capabilities: Vec::new(),
            stored_expires_at: None,
            stored_mode: None,
            stored_fork: false,
            picked_plugin_access: None,
            picked_capabilities: None,
            picked_mode: None,
            picked_fork: None,
            picked_expiry: false,
            save_busy: false,
            save_notice: String::new(),
            save_error: String::new(),
            discard_warned: false,
            editable_share: None,
            permission_share: None,
            link_adoptions: VecDeque::new(),
            locale,
        }
    }

    fn t(&self, key: &str) -> String {
        liveshare_t(self.locale, key, &[])
    }

    /// Links adopted from host records.  The dialog applies its own "first link wins" rule.
    pub fn take_link_adoption(&mut self) -> Option<String> {
        self.link_adoptions.pop_front()
    }

    /// Apply the stored values one host record carries, leaving owner picks in place.
    pub fn adopt_stored(&mut self, share: &OwnerShareView) {
        self.access = read_access(share.access.as_ref());
        self.stored_mode = Some(share.session_mode);
        self.stored_fork = share.allows_fork;
        self.stored_plugin_access = share.viewer_plugin_access.unwrap_or_default();
        self.stored_capabilities = share.viewer_plugins.clone();
        self.stored_expires_at = share.expires_at.clone();
    }

    /// Apply one host-reported share to every editable field and clear all picks.
    pub fn adopt_share(&mut self, share: &OwnerShareView) {
        self.permission_share = Some(share.share_id.clone());
        self.editable_share = Some(share.share_id.clone());
        self.link_adoptions.push_back(share.link.clone());
        self.adopt_stored(share);
        self.picked_plugin_access = None;
        self.picked_capabilities = None;
        self.picked_mode = None;
        self.picked_fork = None;
        self.picked_expiry = false;
        self.discard_warned = false;
    }

    /// The global switch the control and save act on.
    pub fn plugin_access(&self) -> ViewerPluginAccess {
        self.picked_plugin_access
            .unwrap_or(self.stored_plugin_access)
    }

    /// Endpoint selection the control and save act on.
    pub fn capabilities(&self) -> Vec<ViewerPluginPolicy> {
        self.picked_capabilities
            .clone()
            .unwrap_or_else(|| selection_for_offered(&self.offered, &self.stored_capabilities))
    }

    pub fn share_mode(&self) -> Option<ViewerSessionMode> {
        self.picked_mode.or(self.stored_mode)
    }

    pub fn share_fork(&self) -> bool {
        self.picked_fork.unwrap_or(self.stored_fork)
    }

    /// Whether the share holds anything the owner has picked but not saved.
    pub fn dirty(&self) -> bool {
        self.plugin_access() != self.stored_plugin_access
            || self.picked_capabilities.as_ref().is_some_and(|picked| {
                !same_keys(
                    &selection_keys(&self.offered, &selection_for_offered(&self.offered, picked)),
                    &selection_keys(&self.offered, &self.stored_capabilities),
                )
            })
            || self.share_mode() != self.stored_mode
            || self.share_fork() != self.stored_fork
            || (self.picked_expiry && self.stored_expires_at.is_some())
    }

    /// Poll once for a share serving `session_id`.  Polling failures deliberately preserve the
    /// last known record.  Returns true when a matching host record was adopted.
    pub async fn poll_shares_once(
        &mut self,
        shares: &dyn OwnerSharesClient,
        session_id: &str,
    ) -> bool {
        let Ok(listed) = shares.list().await else {
            return false;
        };
        let Some(existing) = listed.shares.iter().find(|share| {
            share.session_id == session_id || share.session_ids.iter().any(|id| id == session_id)
        }) else {
            return false;
        };
        self.link_adoptions.push_back(existing.link.clone());
        self.access = read_access(existing.access.as_ref());
        if self.permission_share.as_deref() != Some(existing.share_id.as_str()) {
            self.save_notice.clear();
            self.save_error.clear();
            self.adopt_share(existing);
        } else if !self.dirty() {
            self.adopt_share(existing);
        }
        true
    }

    /// Read the plugin endpoint offer list once.  An unreadable answer means no endpoint control.
    pub async fn load_offered_once(&mut self, shares: &dyn OwnerSharesClient) {
        if let Ok(offered) = shares.capabilities().await {
            self.offered = offered.capabilities;
        }
    }

    /// Read the host's own record for one share.
    async fn read_share_record(
        &self,
        shares: &dyn OwnerSharesClient,
        share_id: &str,
    ) -> Option<OwnerShareView> {
        let listed = shares.list().await.ok()?;
        listed
            .shares
            .into_iter()
            .find(|share| share.share_id == share_id)
    }

    /// Re-read one share into this dialog after a write.
    pub async fn refresh_share(&mut self, shares: &dyn OwnerSharesClient, share_id: &str) {
        if let Some(fresh) = self.read_share_record(shares, share_id).await {
            self.adopt_share(&fresh);
        }
    }

    fn pick_changed(&mut self) {
        self.save_notice.clear();
        self.save_error.clear();
        self.discard_warned = false;
    }

    pub fn pick_plugin_access(&mut self, access: ViewerPluginAccess) {
        self.pick_changed();
        self.picked_plugin_access = Some(access);
    }

    pub fn pick_capabilities(&mut self, capabilities: Vec<ViewerPluginPolicy>) {
        self.pick_changed();
        self.picked_capabilities = Some(capabilities);
    }

    pub fn pick_mode(&mut self, mode: ViewerSessionMode) {
        self.pick_changed();
        self.picked_mode = Some(mode);
    }

    pub fn pick_fork(&mut self, fork: bool) {
        self.pick_changed();
        self.picked_fork = Some(fork);
    }

    pub fn clear_expiry(&mut self) {
        self.pick_changed();
        self.picked_expiry = true;
    }

    pub fn warn_discard(&mut self) {
        self.discard_warned = true;
    }

    /// Save session tier, fork switch, and endpoint exposure through the host in the source's
    /// exact order.  A partial save keeps every owner pick visible for retry.
    pub async fn save_permissions(&mut self, shares: &dyn OwnerSharesClient) {
        if self.save_busy || self.editable_share.is_none() {
            return;
        }
        let share_id = self.editable_share.clone().unwrap_or_default();
        self.save_busy = true;
        self.save_notice.clear();
        self.save_error.clear();
        let mut permission_saved = false;
        let result: Result<Vec<ViewerPluginPolicy>, LiveshareError> = async {
            shares
                .update_permissions(UpdateSharePermissionsRequest {
                    share_id: share_id.clone(),
                    session_mode: self.share_mode(),
                    allows_fork: Some(self.share_fork()),
                    ttl_minutes: if self.picked_expiry { Some(None) } else { None },
                })
                .await?;
            permission_saved = true;
            let selected = selection_for_offered(&self.offered, &self.capabilities());
            if !self.offered.is_empty() || self.plugin_access() != self.stored_plugin_access {
                shares
                    .set_capabilities(SetShareCapabilitiesRequest {
                        share_id: share_id.clone(),
                        viewer_plugin_access: Some(self.plugin_access()),
                        viewer_plugins: Some(selected.clone()),
                    })
                    .await?;
            }
            Ok(selected)
        }
        .await;

        match result {
            Ok(selected) => {
                self.stored_mode = self.share_mode();
                self.stored_fork = self.share_fork();
                self.stored_plugin_access = self.plugin_access();
                self.stored_capabilities = selected;
                self.picked_plugin_access = None;
                self.picked_capabilities = None;
                self.picked_mode = None;
                self.picked_fork = None;
                self.picked_expiry = false;
                self.discard_warned = false;
                self.save_notice = self.t("dialog.permissions.saved");
                self.refresh_share(shares, &share_id).await;
            }
            Err(_) if !permission_saved => {
                self.save_error = self.t("dialog.permissions.failed");
            }
            Err(_) => {
                self.save_error = self.t("dialog.permissions.partial");
                if let Some(fresh) = self.read_share_record(shares, &share_id).await {
                    self.adopt_stored(&fresh);
                }
            }
        }
        self.save_busy = false;
    }

    /// Adopt the record the host answered a create with, then confirm it by reading the host.
    pub async fn adopt_created(
        &mut self,
        shares: &dyn OwnerSharesClient,
        created: &CreatedShare,
        reported_mode: Option<ViewerSessionMode>,
        allows_fork: bool,
    ) {
        self.access = read_access(Some(&created.access));
        self.stored_mode = reported_mode;
        self.stored_fork = allows_fork;
        self.stored_plugin_access = ViewerPluginAccess::None;
        self.stored_capabilities = Vec::new();
        self.stored_expires_at = None;
        self.picked_plugin_access = None;
        self.picked_capabilities = None;
        self.picked_mode = None;
        self.picked_fork = None;
        self.picked_expiry = false;
        self.save_notice.clear();
        self.save_error.clear();
        self.refresh_share(shares, &created.share_id).await;
    }

    /// ISO date-only expiry copy exactly as the source's `toISOString().slice(0, 10)` produces
    /// for a valid stored timestamp.
    pub fn expiry_date(&self) -> Option<String> {
        let value = self.stored_expires_at.as_deref()?;
        chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|date| date.format("%Y-%m-%d").to_string())
            .or_else(|| Some(value.chars().take(10).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn offered() -> Vec<ShareCapabilityGroup> {
        vec![ShareCapabilityGroup {
            plugin: "alpha".into(),
            package: None,
            titles: None,
            endpoints: vec!["b".into(), "a".into()],
            descriptions: None,
        }]
    }

    #[test]
    fn selection_is_narrowed_to_current_offers_and_sorted() {
        let selected = vec![ViewerPluginPolicy {
            plugin: "alpha".into(),
            mode: ViewerPluginPolicyMode::Selected,
            endpoints: Some(vec!["b".into(), "gone".into(), "a".into()]),
        }];
        assert_eq!(
            selection_for_offered(&offered(), &selected),
            vec![ViewerPluginPolicy {
                plugin: "alpha".into(),
                mode: ViewerPluginPolicyMode::Selected,
                endpoints: Some(vec!["a".into(), "b".into()]),
            }]
        );
    }

    #[test]
    fn legacy_fork_readonly_mode_reads_as_view() {
        assert_eq!(
            read_session_mode_value(&json!("fork-readonly")),
            Some(ViewerSessionMode::View)
        );
        assert_eq!(read_session_mode_value(&json!("future")), None);
    }

    #[test]
    fn picking_the_existing_value_is_not_dirty() {
        let mut edit = ShareEditController::new(Locale::En);
        edit.stored_mode = Some(ViewerSessionMode::View);
        edit.pick_mode(ViewerSessionMode::View);
        assert!(!edit.dirty());
        edit.pick_mode(ViewerSessionMode::Write);
        assert!(edit.dirty());
    }
}
