//! Client-owned observation of the optional Desktop update preload
//! (`desktop-update-source.ts`).

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use crate::units::u158a::types::{
    DesktopChannelBridge as RootDesktopChannelBridge, DesktopUpdatePhase,
    DesktopUpdatePresentation, DesktopUpdateView,
};
use crate::units::u158b::{desktop_channel_source::BridgeFailure, snapshot::SnapshotStore};

/// Fallible promise returned by the native update bridge.
pub type UpdateBridgeFuture<T> = Pin<Box<dyn Future<Output = Result<T, BridgeFailure>> + 'static>>;
/// Removes one preload subscription.
pub type UpdateUnsubscribe = Box<dyn FnOnce() + Send>;

/// Narrow native facade for the preload `DesktopUpdateBridge`.
///
/// The root unit owns the semantic wire types. This facade keeps promise
/// rejection explicit and exposes the optional channel bridge as the root
/// trait object, exactly as the Electron preload does.
pub trait DesktopUpdateBridge {
    fn channels(&self) -> Option<Arc<dyn RootDesktopChannelBridge>>;
    fn status(&self) -> UpdateBridgeFuture<DesktopUpdatePresentation>;
    fn open(&self) -> UpdateBridgeFuture<()>;
    fn subscribe(
        &self,
        listener: Box<dyn Fn(DesktopUpdatePresentation) + Send + Sync + 'static>,
    ) -> UpdateUnsubscribe;
}

struct Inner {
    store: SnapshotStore<DesktopUpdateView>,
    live: AtomicBool,
    received: AtomicBool,
    opening_operation: AtomicU64,
    next_operation: AtomicU64,
}

impl Inner {
    fn receive(&self, presentation: DesktopUpdatePresentation) {
        if !self.live.load(Ordering::SeqCst) {
            return;
        }
        self.received.store(true, Ordering::SeqCst);
        let previous = self.store.get();
        let started_download = presentation.phase == DesktopUpdatePhase::Downloading
            && previous.presentation.as_ref().map(|prior| prior.phase)
                != Some(DesktopUpdatePhase::Downloading);
        if started_download {
            self.opening_operation.store(0, Ordering::SeqCst);
        }
        self.store.update(|snapshot| {
            snapshot.presentation = Some(presentation);
            snapshot.failed = false;
            if started_download {
                snapshot.opening = false;
            }
        });
    }
}

/// Owns one preload subscription across both sidebar locations.
///
/// As with the channel source, the constructor-time promise is exposed as
/// [`Self::hydrate_status`] because Rust does not provide the browser's ambient
/// microtask queue. Composition must spawn it immediately after construction.
pub struct DesktopUpdateSource {
    /// Framework-observed carrier status shared by both sidebar controls.
    pub store: SnapshotStore<DesktopUpdateView>,
    bridge: Option<Arc<dyn DesktopUpdateBridge>>,
    inner: Arc<Inner>,
    unsubscribe: Mutex<Option<UpdateUnsubscribe>>,
}

impl DesktopUpdateSource {
    pub fn new(bridge: Option<Arc<dyn DesktopUpdateBridge>>) -> Self {
        let store = SnapshotStore::new(DesktopUpdateView {
            presentation: None,
            failed: false,
            opening: false,
        });
        let inner = Arc::new(Inner {
            store: store.clone(),
            live: AtomicBool::new(true),
            received: AtomicBool::new(false),
            opening_operation: AtomicU64::new(0),
            next_operation: AtomicU64::new(1),
        });
        let unsubscribe = bridge.as_ref().map(|bridge| {
            let weak = Arc::downgrade(&inner);
            bridge.subscribe(Box::new(move |presentation| {
                if let Some(inner) = weak.upgrade() {
                    inner.receive(presentation);
                }
            }))
        });
        Self {
            store,
            bridge,
            inner,
            unsubscribe: Mutex::new(unsubscribe),
        }
    }

    /// Complete the constructor-time status read. A pushed presentation wins
    /// over this late answer regardless of whether it was successful.
    pub async fn hydrate_status(&self) {
        let Some(bridge) = &self.bridge else {
            return;
        };
        match bridge.status().await {
            Ok(presentation) => {
                if self.inner.live.load(Ordering::SeqCst)
                    && !self.inner.received.load(Ordering::SeqCst)
                {
                    self.store.update(|snapshot| {
                        snapshot.presentation = Some(presentation);
                    });
                }
            }
            Err(_) => {
                if self.inner.live.load(Ordering::SeqCst)
                    && !self.inner.received.load(Ordering::SeqCst)
                {
                    self.store.update(|snapshot| snapshot.failed = true);
                }
            }
        }
    }

    /// Whether one user action may start. Downloading remains clickable because
    /// opening the updater is also the progress/details entry.
    pub fn can_open(&self) -> bool {
        if !self.inner.live.load(Ordering::SeqCst) || self.bridge.is_none() {
            return false;
        }
        let state = self.store.get();
        if state.opening {
            return false;
        }
        if let Some(presentation) = &state.presentation {
            if presentation.configuration_error.is_none()
                && matches!(
                    presentation.phase,
                    DesktopUpdatePhase::Checking
                        | DesktopUpdatePhase::Verifying
                        | DesktopUpdatePhase::Installing
                )
            {
                return false;
            }
        }
        true
    }

    /// Invoke one user action; subsequent clicks join the shell-owned operation.
    pub async fn open(&self) {
        if !self.can_open() {
            return;
        }
        let Some(bridge) = self.bridge.clone() else {
            return;
        };
        let operation = self.inner.next_operation.fetch_add(1, Ordering::SeqCst);
        self.inner
            .opening_operation
            .store(operation, Ordering::SeqCst);
        self.store.update(|snapshot| snapshot.opening = true);
        let result = bridge.open().await;
        if result.is_err()
            && self.inner.live.load(Ordering::SeqCst)
            && self.inner.opening_operation.load(Ordering::SeqCst) == operation
        {
            self.store.update(|snapshot| snapshot.failed = true);
        }
        if self.inner.live.load(Ordering::SeqCst)
            && self.inner.opening_operation.load(Ordering::SeqCst) == operation
        {
            self.inner.opening_operation.store(0, Ordering::SeqCst);
            self.store.update(|snapshot| snapshot.opening = false);
        }
    }

    /// Detach the carrier and ignore any pending status or action completion.
    pub fn dispose(&self) {
        self.inner.live.store(false, Ordering::SeqCst);
        let unsubscribe = self
            .unsubscribe
            .lock()
            .expect("desktop update unsubscribe poisoned")
            .take();
        if let Some(unsubscribe) = unsubscribe {
            unsubscribe();
        }
    }

    pub fn is_live(&self) -> bool {
        self.inner.live.load(Ordering::SeqCst)
    }
}

impl Drop for DesktopUpdateSource {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures;
    use std::sync::atomic::AtomicUsize;

    struct FakeBridge {
        presentation: DesktopUpdatePresentation,
        open_result: Mutex<Result<(), BridgeFailure>>,
        opens: AtomicUsize,
    }

    impl DesktopUpdateBridge for FakeBridge {
        fn channels(&self) -> Option<Arc<dyn RootDesktopChannelBridge>> {
            None
        }

        fn status(&self) -> UpdateBridgeFuture<DesktopUpdatePresentation> {
            let presentation = self.presentation.clone();
            Box::pin(async move { Ok(presentation) })
        }

        fn open(&self) -> UpdateBridgeFuture<()> {
            self.opens.fetch_add(1, Ordering::SeqCst);
            let result = *self.open_result.lock().unwrap();
            Box::pin(async move { result })
        }

        fn subscribe(
            &self,
            _: Box<dyn Fn(DesktopUpdatePresentation) + Send + Sync + 'static>,
        ) -> UpdateUnsubscribe {
            Box::new(|| {})
        }
    }

    fn presentation(phase: DesktopUpdatePhase) -> DesktopUpdatePresentation {
        DesktopUpdatePresentation {
            phase,
            version: None,
            percent: None,
            failure: None,
            configuration_error: None,
        }
    }

    #[test]
    fn busy_phases_block_open_while_downloading_remains_actionable() {
        let bridge = Arc::new(FakeBridge {
            presentation: presentation(DesktopUpdatePhase::Checking),
            open_result: Mutex::new(Ok(())),
            opens: AtomicUsize::new(0),
        });
        let source = DesktopUpdateSource::new(Some(bridge.clone()));
        futures::executor::block_on(source.hydrate_status());
        futures::executor::block_on(source.open());
        assert_eq!(bridge.opens.load(Ordering::SeqCst), 0);

        source.store.update(|snapshot| {
            snapshot.presentation = Some(presentation(DesktopUpdatePhase::Downloading));
        });
        futures::executor::block_on(source.open());
        assert_eq!(bridge.opens.load(Ordering::SeqCst), 1);
        assert!(!source.store.get().opening);
    }

    #[test]
    fn rejected_open_sets_failed_then_clears_opening() {
        let bridge = Arc::new(FakeBridge {
            presentation: presentation(DesktopUpdatePhase::Ready),
            open_result: Mutex::new(Err(BridgeFailure)),
            opens: AtomicUsize::new(0),
        });
        let source = DesktopUpdateSource::new(Some(bridge));
        futures::executor::block_on(source.hydrate_status());
        futures::executor::block_on(source.open());
        let snapshot = source.store.get();
        assert!(snapshot.failed);
        assert!(!snapshot.opening);
    }
}
