//! Feature-composition owner corresponding to the TypeScript client `apply` closure.
//!
//! Cordis scope, slot registration, access gating, and clipboard integration are host
//! integration concerns owned outside this unit. This type wires exactly the objects
//! that `apply` owned: QR invitation state, login-link invalidation, pairing polling,
//! owner decisions, and their teardown ordering.

use std::sync::{Arc, Mutex as StdMutex};

use dsh_client_store::units::u139b::ObservableSnapshot;
use dsh_prelude::async_trait;

use super::super::u134a::PairingRequestId;
use super::approval::PairingApproval;
use super::connection_controller::RemoteConnectionController;
use super::login_link::LoginLinkController;
use super::pairing_resource::{self, PairingRequestsResource};
use super::remote::{
    ClipboardWriter, LoginLinkRemote, PairingConfirmation, PairingDecisionRemote,
    PairingRequestsRemote, RemoteConnectionRemote,
};

/// Generated-remote adapters consumed by the feature composition.
#[derive(Clone)]
pub struct RemoteConnectionRemotes {
    pub connection: Arc<dyn RemoteConnectionRemote>,
    pub login_link: Arc<dyn LoginLinkRemote>,
    pub pairing_decisions: Arc<dyn PairingDecisionRemote>,
    pub pairing_requests: Arc<dyn PairingRequestsRemote>,
}

struct ResourceConfirmation {
    resource: Arc<PairingRequestsResource>,
}

#[async_trait]
impl PairingConfirmation for ResourceConfirmation {
    async fn confirmed(&self, id: &PairingRequestId) {
        self.resource.confirmed(id).await;
    }
}

/// Owned object graph whose public stores feed every settings and shell-overlay adapter.
pub struct RemoteConnectionComposition {
    pub connection: Arc<RemoteConnectionController>,
    pub login_link: Arc<LoginLinkController>,
    pub pairing_requests: Arc<PairingRequestsResource>,
    pub approval: Arc<PairingApproval>,
    login_address: Arc<StdMutex<Option<String>>>,
    unsubscribe_login_address: Option<Box<dyn Fn() + Send + Sync>>,
}

impl RemoteConnectionComposition {
    /// Construct and wire the object graph. `can_use_browser_client` mirrors the oracle's
    /// `dshDesktop` guard: desktop-native hosts may construct objects for tests but must not
    /// register browser-only settings/shell surfaces.
    pub fn new(
        remotes: RemoteConnectionRemotes,
        clipboard: Arc<dyn ClipboardWriter>,
        can_use_browser_client: bool,
    ) -> Arc<Self> {
        let connection = Arc::new(RemoteConnectionController::new(remotes.connection));
        let login_address = Arc::new(StdMutex::new(None));
        let access_address = {
            let connection = Arc::clone(&connection);
            Arc::new(move || {
                connection
                    .store
                    .get_snapshot()
                    .deployment
                    .map(|deployment| deployment.url)
            })
        };
        let can_copy_credential = {
            let login_address = Arc::clone(&login_address);
            Arc::new(move || {
                login_address
                    .lock()
                    .expect("login address poisoned")
                    .is_some()
            })
        };
        let login_link = Arc::new(LoginLinkController::new(
            remotes.login_link,
            clipboard,
            access_address,
            can_copy_credential,
        ));
        let pairing_requests = pairing_resource::requests_resource(remotes.pairing_requests);
        let approval = Arc::new(PairingApproval::new(
            remotes.pairing_decisions,
            Arc::new(ResourceConfirmation {
                resource: Arc::clone(&pairing_requests),
            }),
        ));

        let unsubscribe_login_address = if can_use_browser_client {
            let link = Arc::clone(&login_link);
            let login_address = Arc::clone(&login_address);
            let connection_for_subscription = Arc::clone(&connection);
            Some(connection.store.subscribe(Box::new(move || {
                let deployment = link_copy_deployment(&connection_for_subscription);
                let address = deployment
                    .and_then(|deployment| deployment.login_url_allowed.then_some(deployment.url));
                let changed = {
                    let mut held = login_address.lock().expect("login address poisoned");
                    if *held == address {
                        false
                    } else {
                        *held = address.clone();
                        true
                    }
                };
                if changed {
                    link.invalidate();
                    if address.is_some() {
                        let link = Arc::clone(&link);
                        dsh_prelude::tokio::spawn(async move { link.load().await });
                    }
                }
            })))
        } else {
            None
        };

        Arc::new(Self {
            connection,
            login_link,
            pairing_requests,
            approval,
            login_address,
            unsubscribe_login_address,
        })
    }

    /// Whether a tokenized login address is currently allowed for clipboard copy.
    pub fn login_address_allowed(&self) -> bool {
        self.login_address
            .lock()
            .expect("login address poisoned")
            .is_some()
    }

    /// Activate owner approvals for the current owner-access grant.
    pub fn activate_pairing_approval(&self) {
        self.approval.activate();
    }

    /// Connection-reset hook: withdraw the old login address until deployment is confirmed.
    pub async fn connection_reset(&self) {
        self.connection.reconnect().await;
    }

    /// Settings-page leave hook: clear only the credential warning.
    pub fn settings_leave(&self) {
        self.login_link.reset_copy_warning();
    }

    /// Dispose in the oracle's reverse ownership order and drain admitted async work.
    pub async fn dispose(&mut self) {
        if let Some(unsubscribe) = self.unsubscribe_login_address.take() {
            unsubscribe();
        }
        self.approval.dispose();
        self.login_link.dispose().await;
        self.connection.dispose().await;
    }
}

fn link_copy_deployment(
    connection: &Arc<RemoteConnectionController>,
) -> Option<super::super::u134a::RemoteConnectionStatus> {
    connection.store.get_snapshot().deployment
}
