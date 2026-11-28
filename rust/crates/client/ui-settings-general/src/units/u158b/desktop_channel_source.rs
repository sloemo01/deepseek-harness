//! Shell-owned Desktop update-channel observation (`desktop-channel-source.ts`).
//!
//! The source owns optimistic selection, revision fencing against live shell
//! broadcasts, and transient operation feedback. No Host settings document or
//! configuration file is read in this client layer.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u158a::types::{
    DesktopChannelChangeFailure, DesktopChannelChangeResult, DesktopChannelState,
    DesktopUpdateChannel,
};
use crate::units::u158b::snapshot::SnapshotStore;

/// Future returned by the isolated Desktop bridge. Rejection is deliberately
/// opaque: the oracle discards IPC diagnostics because they have no reliable
/// user-facing detail.
pub type ChannelBridgeFuture<T> = Pin<Box<dyn Future<Output = Result<T, BridgeFailure>> + 'static>>;

/// Opaque bridge/IPC failure carrier.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BridgeFailure;

/// Removes one shell subscription.
pub type ChannelUnsubscribe = Box<dyn FnOnce() + Send>;

/// Narrow native facade for the preload `DesktopChannelBridge`. The state and
/// result wire types remain owned by `u158a::types`; this trait adds the
/// fallible promise boundary that JavaScript encodes as rejection.
pub trait DesktopChannelBridge {
    fn get(&self) -> ChannelBridgeFuture<DesktopChannelState>;
    fn set(&self, channel: DesktopUpdateChannel)
    -> ChannelBridgeFuture<DesktopChannelChangeResult>;
    fn subscribe(
        &self,
        listener: Box<dyn Fn(DesktopChannelState) + Send + Sync + 'static>,
    ) -> ChannelUnsubscribe;
}

/// Transient channel operation feedback shown outside Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ChannelNoticeOutcome {
    Configuration,
    Applied,
    Save,
    Format,
    Permission,
    Apply,
    Uncertain,
}

impl From<DesktopChannelChangeFailure> for ChannelNoticeOutcome {
    fn from(value: DesktopChannelChangeFailure) -> Self {
        match value {
            DesktopChannelChangeFailure::Save => Self::Save,
            DesktopChannelChangeFailure::Format => Self::Format,
            DesktopChannelChangeFailure::Permission => Self::Permission,
            DesktopChannelChangeFailure::Apply => Self::Apply,
            DesktopChannelChangeFailure::Uncertain => Self::Uncertain,
        }
    }
}

/// One toast identity. `sequence` retires exactly the rendered notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ChannelNotice {
    pub sequence: u64,
    pub outcome: ChannelNoticeOutcome,
}

/// Actual shell state, optimistic selection and transient operation feedback.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DesktopChannelSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<DesktopChannelState>,
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<DesktopUpdateChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<ChannelNotice>,
}

struct Inner {
    store: SnapshotStore<DesktopChannelSnapshot>,
    live: AtomicBool,
    revision: AtomicU64,
    sequence: AtomicU64,
}

impl Inner {
    fn next_sequence(&self) -> u64 {
        self.sequence.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn receive(&self, state: DesktopChannelState) {
        if !self.live.load(Ordering::SeqCst) {
            return;
        }
        self.revision.fetch_add(1, Ordering::SeqCst);
        self.apply_receive(state);
    }

    /// Apply one shell broadcast without incrementing the external-change
    /// revision. Initial hydration uses this only while revision zero remains.
    fn apply_receive(&self, state: DesktopChannelState) {
        let previous = self.store.get();
        let own_save_failure = previous.pending.is_some()
            || previous.notice.map(|notice| notice.outcome)
                == Some(ChannelNoticeOutcome::Uncertain);
        let notify = !own_save_failure
            && state.error.is_some()
            && state.error != Some(crate::units::u158a::types::DesktopChannelError::Cleanup)
            && state.error != previous.state.as_ref().and_then(|prior| prior.error);
        let notice = notify.then(|| ChannelNotice {
            sequence: self.next_sequence(),
            outcome: ChannelNoticeOutcome::Configuration,
        });
        self.store.update(|snapshot| {
            snapshot.state = Some(state);
            snapshot.failed = false;
            if let Some(notice) = notice {
                snapshot.notice = Some(notice);
            }
        });
    }
}

/// Client observation shared by mounted General views and the shell toast.
///
/// Constructor-time initial `get()` is exposed as [`Self::hydrate_initial`]
/// because Rust has no ambient browser promise queue. The composition adapter
/// must spawn it immediately after construction; subscription broadcasts are
/// already live from construction, exactly as in the oracle.
pub struct DesktopChannelSource {
    /// Stable observation shared by mounted views.
    pub store: SnapshotStore<DesktopChannelSnapshot>,
    bridge: Arc<dyn DesktopChannelBridge>,
    inner: Arc<Inner>,
    unsubscribe: Mutex<Option<ChannelUnsubscribe>>,
}

impl DesktopChannelSource {
    pub fn new(bridge: Arc<dyn DesktopChannelBridge>) -> Self {
        let store = SnapshotStore::new(DesktopChannelSnapshot {
            state: None,
            failed: false,
            pending: None,
            notice: None,
        });
        let inner = Arc::new(Inner {
            store: store.clone(),
            live: AtomicBool::new(true),
            revision: AtomicU64::new(0),
            sequence: AtomicU64::new(0),
        });
        let weak = Arc::downgrade(&inner);
        let unsubscribe = bridge.subscribe(Box::new(move |state| {
            if let Some(inner) = weak.upgrade() {
                inner.receive(state);
            }
        }));
        Self {
            store,
            bridge,
            inner,
            unsubscribe: Mutex::new(Some(unsubscribe)),
        }
    }

    /// Complete the constructor-time initial read. A subscription broadcast
    /// wins over this late answer through the revision-zero rule.
    pub async fn hydrate_initial(&self) {
        if !self.inner.live.load(Ordering::SeqCst)
            || self.inner.revision.load(Ordering::SeqCst) != 0
        {
            return;
        }
        match self.bridge.get().await {
            Ok(state) => {
                if self.inner.live.load(Ordering::SeqCst)
                    && self.inner.revision.load(Ordering::SeqCst) == 0
                {
                    self.inner.apply_receive(state);
                }
            }
            Err(_) => {
                if self.inner.live.load(Ordering::SeqCst)
                    && self.inner.revision.load(Ordering::SeqCst) == 0
                {
                    self.store.update(|snapshot| snapshot.failed = true);
                }
            }
        }
    }

    /// Show a pending choice until the shell reports its actual selection.
    pub async fn select(&self, channel: DesktopUpdateChannel) {
        if !self.inner.live.load(Ordering::SeqCst) || self.store.get().pending.is_some() {
            return;
        }
        if let Some(state) = &self.store.get().state {
            if state.channel == Some(channel) && state.error.is_none() && !state.changing {
                return;
            }
        }
        let revision = self.inner.revision.load(Ordering::SeqCst);
        self.store.update(|snapshot| {
            snapshot.notice = None;
            snapshot.pending = Some(channel);
        });
        let result = self.bridge.set(channel).await.ok();
        if !self.inner.live.load(Ordering::SeqCst) {
            return;
        }
        let accept = result.is_some() && revision == self.inner.revision.load(Ordering::SeqCst);
        if accept {
            self.inner.revision.fetch_add(1, Ordering::SeqCst);
        }
        let outcome = match &result {
            Some(DesktopChannelChangeResult::Unchanged { .. }) => None,
            Some(DesktopChannelChangeResult::Applied { .. }) => Some(ChannelNoticeOutcome::Applied),
            Some(DesktopChannelChangeResult::Failed { reason, .. }) => {
                Some(ChannelNoticeOutcome::from(*reason))
            }
            None => Some(ChannelNoticeOutcome::Save),
        };
        let sequence = outcome.map(|_| self.inner.next_sequence());
        self.store.update(|snapshot| {
            snapshot.pending = None;
            if accept {
                if let Some(result) = &result {
                    let state = match result {
                        DesktopChannelChangeResult::Applied { state }
                        | DesktopChannelChangeResult::Unchanged { state }
                        | DesktopChannelChangeResult::Failed { state, .. } => state.clone(),
                    };
                    snapshot.state = Some(state);
                    snapshot.failed = false;
                }
            }
            if let (Some(sequence), Some(outcome)) = (sequence, outcome) {
                snapshot.notice = Some(ChannelNotice { sequence, outcome });
            }
        });
    }

    /// Retire only the toast whose animation completed.
    pub fn dismiss_notice(&self, sequence: u64) {
        self.store.update(|snapshot| {
            if snapshot.notice.map(|notice| notice.sequence) == Some(sequence) {
                snapshot.notice = None;
            }
        });
    }

    pub fn is_live(&self) -> bool {
        self.inner.live.load(Ordering::SeqCst)
    }

    /// Detach the shell subscription and ignore late IPC responses.
    pub fn dispose(&self) {
        self.inner.live.store(false, Ordering::SeqCst);
        let unsubscribe = self
            .unsubscribe
            .lock()
            .expect("desktop channel unsubscribe poisoned")
            .take();
        if let Some(unsubscribe) = unsubscribe {
            unsubscribe();
        }
    }
}

impl Drop for DesktopChannelSource {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures;
    use std::sync::atomic::AtomicUsize;

    fn state(channel: DesktopUpdateChannel) -> DesktopChannelState {
        DesktopChannelState {
            channel: Some(channel),
            packaged_channel: DesktopUpdateChannel::Stable,
            changing: false,
            error: None,
        }
    }

    struct FakeBridge {
        state: DesktopChannelState,
        result: Mutex<Option<DesktopChannelChangeResult>>,
        subscribed: AtomicUsize,
    }

    impl DesktopChannelBridge for FakeBridge {
        fn get(&self) -> ChannelBridgeFuture<DesktopChannelState> {
            let state = self.state.clone();
            Box::pin(async move { Ok(state) })
        }

        fn set(
            &self,
            channel: DesktopUpdateChannel,
        ) -> ChannelBridgeFuture<DesktopChannelChangeResult> {
            let result = self.result.lock().unwrap().take().unwrap_or({
                let state = DesktopChannelState {
                    channel: Some(channel),
                    packaged_channel: DesktopUpdateChannel::Stable,
                    changing: false,
                    error: None,
                };
                DesktopChannelChangeResult::Applied { state }
            });
            Box::pin(async move { Ok(result) })
        }

        fn subscribe(
            &self,
            _: Box<dyn Fn(DesktopChannelState) + Send + Sync + 'static>,
        ) -> ChannelUnsubscribe {
            self.subscribed.fetch_add(1, Ordering::SeqCst);
            Box::new(|| {})
        }
    }

    #[test]
    fn initial_read_hydrates_and_select_reports_applied() {
        let bridge = Arc::new(FakeBridge {
            state: state(DesktopUpdateChannel::Stable),
            result: Mutex::new(None),
            subscribed: AtomicUsize::new(0),
        });
        let source = DesktopChannelSource::new(bridge);
        futures::executor::block_on(source.hydrate_initial());
        assert_eq!(
            source.store.get().state.and_then(|s| s.channel),
            Some(DesktopUpdateChannel::Stable)
        );
        futures::executor::block_on(source.select(DesktopUpdateChannel::Nightly));
        let snapshot = source.store.get();
        assert_eq!(snapshot.pending, None);
        assert_eq!(
            snapshot.state.and_then(|s| s.channel),
            Some(DesktopUpdateChannel::Nightly)
        );
        assert_eq!(
            snapshot.notice.map(|n| n.outcome),
            Some(ChannelNoticeOutcome::Applied)
        );
    }

    #[test]
    fn unchanged_same_channel_is_not_written_and_stale_notice_retires_by_sequence() {
        let bridge = Arc::new(FakeBridge {
            state: state(DesktopUpdateChannel::Stable),
            result: Mutex::new(None),
            subscribed: AtomicUsize::new(0),
        });
        let source = DesktopChannelSource::new(bridge);
        futures::executor::block_on(source.hydrate_initial());
        futures::executor::block_on(source.select(DesktopUpdateChannel::Stable));
        assert!(source.store.get().notice.is_none());
        futures::executor::block_on(source.select(DesktopUpdateChannel::Nightly));
        let sequence = source.store.get().notice.unwrap().sequence;
        source.dismiss_notice(sequence + 1);
        assert!(source.store.get().notice.is_some());
        source.dismiss_notice(sequence);
        assert!(source.store.get().notice.is_none());
    }
}
