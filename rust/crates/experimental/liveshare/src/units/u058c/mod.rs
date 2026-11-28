//! Relay address state for the owner share dialog.
//!
//! This is the native Rust counterpart of `client/share-relay-address.ts`.  The owner
//! host remains authoritative: this controller reads the address it reports, saves the
//! owner's draft through it, and interprets its connectivity and publish-permission probes
//! in exactly the same precedence as the TypeScript hook.

use async_trait::async_trait;

use dsh_ui_prelude::Locale;

use crate::units::u049a::liveshare_t;
use crate::units::u049d::{
    LiveshareError, LiveshareResult, OwnerIdentityRequest, OwnerIdentityStatus, OwnerRelayState,
    OwnerShareList, RelayConnectivityView, RelayPublishView, SetRelayRequest,
    SetShareCapabilitiesRequest, ShareCapabilities, ShareCapabilityOffers, SharePermissions,
    TestPublishRequest, UpdateSharePermissionsRequest,
};

/// The `liveshareShares` Remote namespace as the owner surfaces consume it.
///
/// The TypeScript client carries a `RemoteResult` whose refusal branch is typed.  In the
/// native crate that same branch is `Err(LiveshareError)`; transport failure and host refusal
/// therefore stay distinct through the error code/details while the operation signatures stay
/// idiomatic Rust.
#[async_trait]
pub trait OwnerSharesClient: Send + Sync {
    async fn list(&self) -> LiveshareResult<OwnerShareList>;
    async fn update_permissions(
        &self,
        request: UpdateSharePermissionsRequest,
    ) -> LiveshareResult<SharePermissions>;
    async fn set_capabilities(
        &self,
        request: SetShareCapabilitiesRequest,
    ) -> LiveshareResult<ShareCapabilities>;
    async fn capabilities(&self) -> LiveshareResult<ShareCapabilityOffers>;
    async fn relay(&self) -> LiveshareResult<OwnerRelayState>;
    async fn set_relay(&self, request: SetRelayRequest) -> LiveshareResult<OwnerRelayState>;
    async fn identity(&self, request: OwnerIdentityRequest)
    -> LiveshareResult<OwnerIdentityStatus>;
    async fn test_relay(&self) -> LiveshareResult<RelayConnectivityView>;
    async fn test_publish(&self, request: TestPublishRequest) -> LiveshareResult<RelayPublishView>;
}

/// Relay state read from the mounted share host; both fields are absent until one is saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayState {
    pub override_: Option<String>,
    pub effective: Option<String>,
}

impl RelayState {
    fn from_host(state: &OwnerRelayState) -> Self {
        Self {
            override_: state.override_.clone(),
            effective: state.effective.clone(),
        }
    }
}

/// What the credential-free connectivity step has established for the address in force.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RelayConnectivity {
    #[default]
    Idle,
    Testing,
    Ok,
    Unreachable,
}

/// What the authenticated publish-permission step has established.
///
/// `Blocked` is the Relay's refusal of this host's credential.  `Warn` is an undecided
/// transport/registration failure; creation remains available because the gateway retries it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RelayPermission {
    #[default]
    Idle,
    Checking,
    Ok,
    Blocked,
    Warn,
}

/// Identity facts a relay save needs from the surrounding dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelaySaveIdentity {
    /// Whether the owner was verified at the address that was previously in force.
    pub verified: bool,
}

fn error_is_invalid_relay(error: &LiveshareError) -> bool {
    error.code == "liveshareShares/invalid-relay-url" || error.code == "invalid-relay-url"
}

fn valid_relay_draft(value: &str) -> bool {
    (value.starts_with("http://") || value.starts_with("https://"))
        && value.chars().all(|ch| !ch.is_whitespace())
        && value.len() > "http://".len()
}

/// Native owner-dialog relay controller.
///
/// React effects in the source are represented as explicit lifecycle methods (`load_relay`,
/// `sync_draft_from_effective`, and `maybe_test_connectivity`) so a GPUI integration controls
/// task lifetime and cancellation without changing the state machine's externally visible
/// decisions.
pub struct ShareRelayAddressController {
    pub state: Option<RelayState>,
    pub draft: String,
    pub edited: bool,
    pub busy: bool,
    pub error: String,
    pub notice: String,
    pub reverify: bool,
    pub connectivity: RelayConnectivity,
    pub connectivity_error: String,
    pub permission: RelayPermission,
    pub permission_error: String,
    checked_address: Option<String>,
    default_relay: String,
    locale: Locale,
}

impl ShareRelayAddressController {
    pub fn new(default_relay: impl Into<String>, locale: Locale) -> Self {
        let default_relay = default_relay.into();
        Self {
            state: None,
            draft: default_relay.clone(),
            edited: false,
            busy: false,
            error: String::new(),
            notice: String::new(),
            reverify: false,
            connectivity: RelayConnectivity::Idle,
            connectivity_error: String::new(),
            permission: RelayPermission::Idle,
            permission_error: String::new(),
            checked_address: None,
            default_relay,
            locale,
        }
    }

    fn t(&self, key: &str) -> String {
        liveshare_t(self.locale, key, &[])
    }

    /// Address the host itself named as in force, before the header action's earlier probe.
    pub fn effective_relay(&self) -> Option<&str> {
        self.state
            .as_ref()
            .and_then(|state| state.effective.as_deref())
    }

    /// Whether the host's own read named the address in force.
    pub fn named(&self) -> bool {
        self.effective_relay()
            .is_some_and(|relay| !relay.is_empty())
    }

    /// Address this dialog presents as in force before the host's own read lands.
    pub fn effective(&self) -> &str {
        self.effective_relay().unwrap_or(&self.default_relay)
    }

    /// Whether either step's check is in flight.
    pub fn testing(&self) -> bool {
        matches!(self.connectivity, RelayConnectivity::Testing)
            || matches!(self.permission, RelayPermission::Checking)
    }

    /// Whether the permission step is settled enough to create.
    pub fn permission_passed(&self) -> bool {
        matches!(self.permission, RelayPermission::Ok | RelayPermission::Warn)
    }

    /// True only when saving is what puts the field's address in force.
    pub fn draft_unsaved(&self) -> bool {
        let draft = self.draft.trim();
        !draft.is_empty() && draft != self.effective()
    }

    /// Read the host's current relay state.  A failed read deliberately keeps the host-provided
    /// default, matching the source hook.
    pub async fn load_relay(&mut self, shares: &dyn OwnerSharesClient) {
        let Ok(current) = shares.relay().await else {
            return;
        };
        self.state = Some(RelayState::from_host(&current));
    }

    /// Apply the host-follow effect: an untouched field follows a non-empty effective address.
    pub fn sync_draft_from_effective(&mut self) {
        let effective = self.effective().to_owned();
        if self.edited || effective.is_empty() || self.draft == effective {
            return;
        }
        self.draft = effective;
    }

    /// Record an edit to the address field; later host answers no longer replace it.
    pub fn edit_draft(&mut self, value: impl Into<String>) {
        self.edited = true;
        self.draft = value.into();
        self.error.clear();
        self.notice.clear();
        self.reverify = false;
    }

    pub fn set_reverify(&mut self, value: bool) {
        self.reverify = value;
    }

    /// Clear the permission result that belonged to a credential a sign-in replaced.
    pub fn reset_permission(&mut self) {
        self.permission = RelayPermission::Idle;
        self.permission_error.clear();
    }

    /// Ask whether the address in force answers at all.
    pub async fn test_connectivity(&mut self, shares: &dyn OwnerSharesClient) -> bool {
        if self.effective().is_empty() {
            self.connectivity = RelayConnectivity::Idle;
            self.connectivity_error.clear();
            return false;
        }
        self.connectivity = RelayConnectivity::Testing;
        self.connectivity_error.clear();
        match shares.test_relay().await {
            Ok(probe) => {
                let detail = probe.error.unwrap_or_default();
                if probe.ok || probe.http_reachable {
                    self.connectivity = RelayConnectivity::Ok;
                    true
                } else {
                    self.connectivity = RelayConnectivity::Unreachable;
                    self.connectivity_error = if detail.is_empty() {
                        self.t("dialog.testFail")
                    } else {
                        detail
                    };
                    false
                }
            }
            Err(_) => {
                self.connectivity = RelayConnectivity::Unreachable;
                self.connectivity_error = self.t("dialog.hostUnavailable");
                false
            }
        }
    }

    /// Ask whether this host may publish a share at the address in force.
    pub async fn test_permission(
        &mut self,
        shares: &dyn OwnerSharesClient,
        session_id: &str,
    ) -> bool {
        self.permission = RelayPermission::Checking;
        self.permission_error.clear();
        match shares
            .test_publish(TestPublishRequest {
                session_id: session_id.to_owned(),
            })
            .await
        {
            Ok(probe) => {
                let detail = probe.error.unwrap_or_default();
                if probe.ok {
                    self.permission = RelayPermission::Ok;
                    true
                } else if probe.blocking {
                    self.permission = RelayPermission::Blocked;
                    self.permission_error = if detail.is_empty() {
                        self.t("dialog.permissionFailed")
                    } else {
                        detail
                    };
                    false
                } else {
                    self.permission = RelayPermission::Warn;
                    self.permission_error = if detail.is_empty() {
                        self.t("dialog.testWarn")
                    } else {
                        detail
                    };
                    true
                }
            }
            Err(_) => {
                // The page could not reach its own Host, so the Relay decided nothing.  This is a
                // transient warning rather than a credential refusal.
                self.permission = RelayPermission::Warn;
                self.permission_error = self.t("dialog.hostUnavailable");
                true
            }
        }
    }

    /// Save the address the owner typed, adopt the host's answer, refresh identity through the
    /// supplied callback, and start the new address's connectivity probe.
    pub async fn save(
        &mut self,
        shares: &dyn OwnerSharesClient,
        relay_url: &str,
        identity: RelaySaveIdentity,
        refresh_identity: impl FnOnce(),
    ) {
        if self.busy {
            return;
        }
        let value = relay_url.trim().to_owned();
        if !valid_relay_draft(&value) {
            self.error = self.t("dialog.relayInvalid");
            return;
        }
        let previous = self.effective().to_owned();
        self.busy = true;
        self.error.clear();
        self.notice.clear();
        match shares
            .set_relay(SetRelayRequest {
                relay_url: Some(value.clone()),
            })
            .await
        {
            Ok(saved) => {
                let saved_address = saved.effective.clone().unwrap_or(value);
                self.state = Some(RelayState {
                    override_: saved.override_.clone(),
                    effective: Some(saved_address.clone()),
                });
                self.draft = saved_address.clone();
                self.edited = false;
                self.notice = self.t("dialog.relaySaved");
                self.checked_address = Some(saved_address.clone());
                self.connectivity = RelayConnectivity::Idle;
                self.connectivity_error.clear();
                self.permission = RelayPermission::Idle;
                self.permission_error.clear();
                self.reverify = saved_address != previous && identity.verified;
                refresh_identity();
                self.test_connectivity(shares).await;
            }
            Err(error) => {
                self.error = if error_is_invalid_relay(&error) {
                    self.t("dialog.relayInvalid")
                } else {
                    self.t("dialog.hostUnavailable")
                };
            }
        }
        self.busy = false;
    }

    /// The automatic connectivity effect: once a host-named, saved address is present, probe it
    /// exactly once until the effective address changes.
    pub async fn maybe_test_connectivity(&mut self, shares: &dyn OwnerSharesClient) -> bool {
        let effective = self.effective().to_owned();
        if !self.named()
            || self.draft_unsaved()
            || self.checked_address.as_deref() == Some(effective.as_str())
        {
            return false;
        }
        self.checked_address = Some(effective);
        self.test_connectivity(shares).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct MockShares {
        relay_state: Mutex<OwnerRelayState>,
        connectivity: Mutex<RelayConnectivityView>,
        publish: Mutex<RelayPublishView>,
    }

    impl Default for MockShares {
        fn default() -> Self {
            Self {
                relay_state: Mutex::new(OwnerRelayState::default()),
                connectivity: Mutex::new(RelayConnectivityView {
                    ok: false,
                    http_reachable: false,
                    blocking: false,
                    error: None,
                }),
                publish: Mutex::new(RelayPublishView {
                    ok: false,
                    blocking: false,
                    error: None,
                }),
            }
        }
    }

    #[async_trait]
    impl OwnerSharesClient for MockShares {
        async fn list(&self) -> LiveshareResult<OwnerShareList> {
            Ok(OwnerShareList::default())
        }
        async fn update_permissions(
            &self,
            _request: UpdateSharePermissionsRequest,
        ) -> LiveshareResult<SharePermissions> {
            unreachable!()
        }
        async fn set_capabilities(
            &self,
            _request: SetShareCapabilitiesRequest,
        ) -> LiveshareResult<ShareCapabilities> {
            unreachable!()
        }
        async fn capabilities(&self) -> LiveshareResult<ShareCapabilityOffers> {
            Ok(ShareCapabilityOffers::default())
        }
        async fn relay(&self) -> LiveshareResult<OwnerRelayState> {
            Ok(self.relay_state.lock().expect("relay").clone())
        }
        async fn set_relay(&self, request: SetRelayRequest) -> LiveshareResult<OwnerRelayState> {
            let state = OwnerRelayState {
                configured: None,
                override_: request.relay_url.clone(),
                effective: request.relay_url,
            };
            *self.relay_state.lock().expect("relay") = state.clone();
            Ok(state)
        }
        async fn identity(
            &self,
            _request: OwnerIdentityRequest,
        ) -> LiveshareResult<OwnerIdentityStatus> {
            unreachable!()
        }
        async fn test_relay(&self) -> LiveshareResult<RelayConnectivityView> {
            Ok(self.connectivity.lock().expect("connectivity").clone())
        }
        async fn test_publish(
            &self,
            _request: TestPublishRequest,
        ) -> LiveshareResult<RelayPublishView> {
            Ok(self.publish.lock().expect("publish").clone())
        }
    }

    #[test]
    fn validates_the_exact_draft_shape() {
        assert!(valid_relay_draft("https://relay.example"));
        assert!(valid_relay_draft("http://relay.example/a?b=c"));
        assert!(!valid_relay_draft("wss://relay.example"));
        assert!(!valid_relay_draft("https://relay.example/with space"));
        assert!(!valid_relay_draft("https://"));
    }

    #[tokio::test]
    async fn save_adopts_host_answer_and_resets_prior_probe_results() {
        let shares = MockShares::default();
        *shares.connectivity.lock().expect("connectivity") = RelayConnectivityView {
            ok: true,
            http_reachable: true,
            blocking: false,
            error: None,
        };
        let mut controller = ShareRelayAddressController::new("", Locale::En);
        controller.permission = RelayPermission::Ok;
        controller.connectivity_error = "old".into();
        let mut refreshed = false;
        controller
            .save(
                &shares,
                " https://relay.example/base/ ",
                RelaySaveIdentity { verified: true },
                || refreshed = true,
            )
            .await;
        assert_eq!(controller.effective(), "https://relay.example/base/");
        assert_eq!(controller.draft, "https://relay.example/base/");
        assert!(!controller.edited);
        assert!(!controller.reverify);
        assert!(refreshed);
        assert_eq!(controller.connectivity, RelayConnectivity::Ok);
        assert_eq!(controller.permission, RelayPermission::Idle);
        assert_eq!(controller.notice, "Saved. New shares use this address.");
    }

    #[tokio::test]
    async fn publish_probe_distinguishes_refusal_from_transient_warning() {
        let shares = MockShares::default();
        *shares.publish.lock().expect("publish") = RelayPublishView {
            ok: false,
            blocking: true,
            error: Some("credential refused".into()),
        };
        let mut controller = ShareRelayAddressController::new("", Locale::En);
        assert!(!controller.test_permission(&shares, "session-1").await);
        assert_eq!(controller.permission, RelayPermission::Blocked);
        assert_eq!(controller.permission_error, "credential refused");
    }
}
