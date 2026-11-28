//! Owner pairing decisions and shell-wide outcome notices.

use std::sync::{Arc, Mutex as StdMutex};

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};
use dsh_prelude::tokio::{sync::Mutex as AsyncMutex, sync::Notify};

use super::super::u134a::PairingDecisionResult;
use super::super::u134a::{PairingDecision, PairingRequestId};
use super::remote::{PairingConfirmation, PairingDecisionRemote};
use super::types::{ApprovalNotice, ApprovalState, RemoteOutcome};

struct ApprovalInner {
    generation: u64,
    active: bool,
}

/// Serializes owner decisions and ignores results after access is withdrawn.
pub struct PairingApproval {
    /// Framework-observed operation state; it contains no applicant credentials.
    pub state: Arc<SnapshotStore<ApprovalState>>,
    remote: Arc<dyn PairingDecisionRemote>,
    confirmed: Arc<dyn PairingConfirmation>,
    decision_lock: AsyncMutex<()>,
    inner: StdMutex<ApprovalInner>,
    revoke: Notify,
}

impl PairingApproval {
    pub fn new(
        remote: Arc<dyn PairingDecisionRemote>,
        confirmed: Arc<dyn PairingConfirmation>,
    ) -> Self {
        Self {
            state: Arc::new(SnapshotStore::new(
                ApprovalState::default(),
                FlushMode::Sync,
                None,
            )),
            remote,
            confirmed,
            decision_lock: AsyncMutex::new(()),
            inner: StdMutex::new(ApprovalInner {
                generation: 0,
                active: false,
            }),
            revoke: Notify::new(),
        }
    }

    /// Activate approval controls for the current owner-access grant.
    pub fn activate(&self) {
        let mut inner = self.inner.lock().expect("approval state poisoned");
        inner.generation += 1;
        inner.active = true;
        drop(inner);
        self.state.update(|state| state.available = true);
    }

    fn generation(&self) -> Option<u64> {
        let inner = self.inner.lock().expect("approval state poisoned");
        inner.active.then_some(inner.generation)
    }

    fn current(&self, generation: u64) -> bool {
        let inner = self.inner.lock().expect("approval state poisoned");
        inner.active && inner.generation == generation
    }

    /// Submit the owner decision and update active lists before announcing its confirmed outcome.
    /// An unknown outcome retains the request for reconciliation.
    pub async fn decide(&self, id: PairingRequestId, decision: PairingDecision) {
        let Some(generation) = self.generation() else {
            return;
        };
        if self.state.get_snapshot().busy {
            return;
        }
        let Ok(_exclusive) = self.decision_lock.try_lock() else {
            return;
        };
        self.state.update(|state| {
            state.busy = true;
            state.notice = None;
        });

        let remote = Arc::clone(&self.remote);
        let id_for_remote = id.clone();
        let operation = async move { remote.decide_pairing(&id_for_remote, decision).await };
        let result: Option<RemoteOutcome<PairingDecisionResult>> = dsh_prelude::tokio::select! {
            result = operation => result.ok(),
            _ = self.revoke.notified() => None,
        };
        if !self.current(generation) {
            return;
        }

        let mut notice = ApprovalNotice::Failed;
        if let Some(RemoteOutcome::Ok { value }) = result {
            notice = ApprovalNotice::from(value);
        }
        if notice != ApprovalNotice::Failed {
            self.confirmed.confirmed(&id).await;
        }
        if !self.current(generation) {
            return;
        }
        self.state.update(|state| {
            state.available = true;
            state.busy = false;
            state.notice = Some(notice);
            state.sequence += 1;
        });
    }

    /// Dismiss only the notice currently displayed by the shell.
    pub fn dismiss(&self) {
        self.state.update(|state| state.notice = None);
    }

    /// Abort the current operation and discard state when owner access ends.
    pub fn dispose(&self) {
        {
            let mut inner = self.inner.lock().expect("approval state poisoned");
            inner.generation += 1;
            inner.active = false;
        }
        self.revoke.notify_waiters();
        self.state.update(|state| {
            state.available = false;
            state.busy = false;
            state.notice = None;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::async_trait;
    use std::sync::Mutex;

    use crate::units::u134a::PairingDecisionResult;

    struct Remote {
        value: PairingDecisionResult,
    }

    #[async_trait]
    impl PairingDecisionRemote for Remote {
        async fn decide_pairing(
            &self,
            _id: &PairingRequestId,
            _decision: PairingDecision,
        ) -> Result<RemoteOutcome<PairingDecisionResult>, anyhow::Error> {
            Ok(RemoteOutcome::ok(self.value))
        }
    }

    struct Confirmed(Mutex<Vec<String>>);

    #[async_trait]
    impl PairingConfirmation for Confirmed {
        async fn confirmed(&self, id: &PairingRequestId) {
            self.0.lock().unwrap().push(id.clone());
        }
    }

    #[dsh_prelude::tokio::test]
    async fn announces_committed_decision_after_list_confirmation() {
        let confirmed = Arc::new(Confirmed(Mutex::new(Vec::new())));
        let approval = PairingApproval::new(
            Arc::new(Remote {
                value: PairingDecisionResult::Denied,
            }),
            confirmed.clone(),
        );
        approval.activate();
        approval
            .decide("request-one".into(), PairingDecision::Deny)
            .await;
        assert_eq!(
            approval.state.get_snapshot(),
            ApprovalState {
                available: true,
                busy: false,
                notice: Some(ApprovalNotice::Denied),
                sequence: 1,
            }
        );
        assert_eq!(confirmed.0.lock().unwrap().as_slice(), ["request-one"]);
        approval.dismiss();
        assert_eq!(approval.state.get_snapshot().notice, None);
    }

    #[dsh_prelude::tokio::test]
    async fn dispose_discards_access_state() {
        let approval = PairingApproval::new(
            Arc::new(Remote {
                value: PairingDecisionResult::Approved,
            }),
            Arc::new(Confirmed(Mutex::new(Vec::new()))),
        );
        approval.activate();
        approval.dispose();
        assert_eq!(
            approval.state.get_snapshot(),
            ApprovalState {
                available: false,
                busy: false,
                notice: None,
                sequence: 0,
            }
        );
    }
}
