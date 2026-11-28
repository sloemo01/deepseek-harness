//! Mounted-only polling for the owner's pending pairing requests.
//!
//! The generated resource registry is owned by another lane. This module exposes
//! the exact polling/reconciliation state machine through a narrow pull stream;
//! integration adapts it to the registry's cancellation and address protocol.

use std::collections::HashSet;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use dsh_prelude::tokio::{sync::Notify, time::sleep};

use super::super::u134a::{PairingRequestId, PairingRequestsValue};
use super::remote::PairingRequestsRemote;
use super::types::{RemoteError, RemoteOutcome};

struct ResourceShared {
    pending: StdMutex<HashSet<PairingRequestId>>,
    active_streams: StdMutex<usize>,
    changed: Notify,
}

/// Provider and confirmation owner returned by `requests_resource`.
pub struct PairingRequestsResource {
    remote: Arc<dyn PairingRequestsRemote>,
    shared: Arc<ResourceShared>,
}

impl PairingRequestsResource {
    pub fn new(remote: Arc<dyn PairingRequestsRemote>) -> Self {
        Self {
            remote,
            shared: Arc::new(ResourceShared {
                pending: StdMutex::new(HashSet::new()),
                active_streams: StdMutex::new(0),
                changed: Notify::new(),
            }),
        }
    }

    /// Mounted-only polling stream. Dropping the stream releases its timer and in-flight read.
    pub fn open(&self) -> PairingRequestsStream {
        *self
            .shared
            .active_streams
            .lock()
            .expect("pairing resource active count poisoned") += 1;
        PairingRequestsStream {
            remote: Arc::clone(&self.remote),
            shared: Arc::clone(&self.shared),
            current: None,
            next_delay_ms: None,
            closed: false,
        }
    }

    /// Remove a confirmed decision from active lists before resolving.
    /// With no mounted streams there is nothing to reconcile, matching the oracle's empty active set.
    pub async fn confirmed(&self, id: &PairingRequestId) {
        {
            self.shared
                .pending
                .lock()
                .expect("pairing confirmations poisoned")
                .insert(id.clone());
        }
        self.shared.changed.notify_waiters();
        loop {
            let still_pending = self
                .shared
                .pending
                .lock()
                .expect("pairing confirmations poisoned")
                .contains(id);
            let active = *self
                .shared
                .active_streams
                .lock()
                .expect("pairing resource active count poisoned");
            if !still_pending || active == 0 {
                return;
            }
            self.shared.changed.notified().await;
        }
    }
}

/// Pull stream of resource values. Each `next` corresponds to one resource-frame emission;
/// confirmation wakes an in-flight read and supersedes stale responses exactly like the oracle.
pub struct PairingRequestsStream {
    remote: Arc<dyn PairingRequestsRemote>,
    shared: Arc<ResourceShared>,
    current: Option<PairingRequestsValue>,
    next_delay_ms: Option<u64>,
    closed: bool,
}

impl PairingRequestsStream {
    pub async fn next(&mut self) -> Option<RemoteOutcome<PairingRequestsValue>> {
        if self.closed {
            return None;
        }
        loop {
            if let Some(delay) = self.next_delay_ms.take() {
                dsh_prelude::tokio::select! {
                    _ = sleep(Duration::from_millis(delay)) => {},
                    _ = self.shared.changed.notified() => {},
                }
            }

            let pending: HashSet<PairingRequestId> = self
                .shared
                .pending
                .lock()
                .expect("pairing confirmations poisoned")
                .iter()
                .cloned()
                .collect();
            if !pending.is_empty() {
                if let Some(current) = &self.current {
                    let mut filtered = current.clone();
                    filtered.requests.retain(|row| !pending.contains(&row.id));
                    self.shared
                        .pending
                        .lock()
                        .expect("pairing confirmations poisoned")
                        .clear();
                    self.shared.changed.notify_waiters();
                    self.current = Some(filtered.clone());
                    self.next_delay_ms = Some(0);
                    return Some(RemoteOutcome::ok(filtered));
                }
                self.shared
                    .pending
                    .lock()
                    .expect("pairing confirmations poisoned")
                    .clear();
                self.shared.changed.notify_waiters();
            }

            let read = self.remote.pairing_requests();
            let result = dsh_prelude::tokio::select! {
                result = read => Some(result),
                _ = self.shared.changed.notified() => None,
            };
            let Some(result) = result else {
                continue;
            };
            if !self
                .shared
                .pending
                .lock()
                .expect("pairing confirmations poisoned")
                .is_empty()
            {
                // A confirmed decision supersedes any read already in flight, even if its
                // transport ignores cancellation.
                continue;
            }
            let outcome = match result {
                Ok(outcome) => outcome,
                Err(error) => {
                    let _transport = error;
                    RemoteOutcome::err(RemoteError::read_failed())
                }
            };
            self.current = match &outcome {
                RemoteOutcome::Ok { value } => Some(value.clone()),
                RemoteOutcome::Err { .. } => None,
            };
            self.next_delay_ms = match &outcome {
                RemoteOutcome::Ok { value } => Some(value.poll_interval_ms),
                // Failed reads wait for a confirmation or a newly opened retry. In this pull
                // adapter the next explicit pull is that retry, so no timer is owned here.
                RemoteOutcome::Err { .. } => None,
            };
            return Some(outcome);
        }
    }

    pub fn close(&mut self) {
        self.closed = true;
    }
}

impl Drop for PairingRequestsStream {
    fn drop(&mut self) {
        let mut active = self
            .shared
            .active_streams
            .lock()
            .expect("pairing resource active count poisoned");
        *active = active.saturating_sub(1);
        drop(active);
        self.shared.changed.notify_waiters();
    }
}

/// Construct the provider facade and its confirmation callback owner.
pub fn requests_resource(remote: Arc<dyn PairingRequestsRemote>) -> Arc<PairingRequestsResource> {
    Arc::new(PairingRequestsResource::new(remote))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::async_trait;
    use std::sync::Mutex;

    use crate::units::u134a::PendingPairingRequest;

    struct Remote {
        values: Mutex<Vec<PairingRequestsValue>>,
    }

    #[async_trait]
    impl PairingRequestsRemote for Remote {
        async fn pairing_requests(
            &self,
        ) -> Result<RemoteOutcome<PairingRequestsValue>, anyhow::Error> {
            let value = self.values.lock().unwrap().remove(0);
            Ok(RemoteOutcome::ok(value))
        }
    }

    fn row(id: &str) -> PendingPairingRequest {
        PendingPairingRequest {
            id: id.into(),
            code: "ABCD2345".into(),
            authority: "https://host.example".into(),
            source_ip: Some("192.0.2.17".into()),
            expires_in_ms: 60_000,
        }
    }

    fn value(rows: Vec<PendingPairingRequest>) -> PairingRequestsValue {
        PairingRequestsValue {
            requests: rows,
            poll_interval_ms: 1,
        }
    }

    #[dsh_prelude::tokio::test]
    async fn confirmed_rows_are_removed_from_live_list_before_confirmation_resolves() {
        let remote = Arc::new(Remote {
            values: Mutex::new(vec![value(vec![row("one"), row("two")]), value(vec![])]),
        });
        let resource = requests_resource(remote);
        let mut stream = resource.open();
        let first = stream.next().await.expect("first frame");
        assert_eq!(
            first.value().unwrap().requests.len(),
            2,
            "initial list is published"
        );
        let confirmation = dsh_prelude::tokio::spawn({
            let resource = Arc::clone(&resource);
            async move { resource.confirmed(&"one".to_owned()).await }
        });
        let filtered = stream
            .next()
            .await
            .expect("filtered frame")
            .value()
            .unwrap();
        confirmation.await.unwrap();
        assert_eq!(filtered.requests.len(), 1);
        assert_eq!(filtered.requests[0].id, "two");
    }
}
