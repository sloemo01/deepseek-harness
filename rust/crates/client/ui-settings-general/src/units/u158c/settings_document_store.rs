//! Optional local settings-document action state (`settings-document-store.ts`).
//!
//! The TypeScript class closes over Cordis and the shared ConfigForm describe
//! mirror. Those services belong to other lanes, so this port defines the two
//! narrow faces it actually uses. All state transitions, error projection and
//! concurrent-open collapsing are owned here.

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};
use dsh_prelude::serde::{Deserialize, Serialize};

/// Future returned by document-mirror and remote facades.
pub type DocumentFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Browser state of the Host-owned settings document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsDocumentState {
    /// Metadata-loading phase; unavailable means the provider has no local
    /// document or the read failed.
    pub status: SettingsDocumentStatus,
    /// Whether one native-open request is in flight.
    pub opening: bool,
    /// Last metadata/native-open diagnostic; UI exposes only localized copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Default for SettingsDocumentStatus {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SettingsDocumentStatus {
    Idle,
    Loading,
    Ready,
    Unavailable,
}

/// Projection of the shared settings describe mirror used by this feature.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsDescribeSnapshot {
    /// `None` while the mirror has no settled answer.
    pub view: Option<SettingsDescribeView>,
    /// Held read failure. A failure without an answer means the document
    /// cannot be located; without a failure the read is still in flight.
    pub error: Option<String>,
}

/// Only the local-document fact is consumed; settings contents never cross here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsDescribeView {
    pub has_document: bool,
}

/// Narrow facade for the ConfigForm describe mirror.
pub trait SettingsDescribeFace: Send + Sync {
    /// Subscribe to mirror invalidation. Dropping/calling the result unsubscribes.
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send>;
    /// Ensure one current describe answer has been requested.
    fn ensure(&self) -> DocumentFuture<Result<(), String>>;
    /// Read the mirror's cached projection.
    fn snapshot(&self) -> SettingsDescribeSnapshot;
}

/// Narrow facade for `remote.settings.openSettingsDocument`.
pub trait SettingsDocumentRemote: Send + Sync {
    /// Open the provider document in the host-native editor/viewer. The error
    /// string is diagnostic only; users see localized copy.
    fn open_settings_document(&self) -> DocumentFuture<Result<(), String>>;
}

type Unsubscribe = Box<dyn FnOnce() + Send>;

/// Derives local-document availability from the shared mirror and invokes the
/// pathless Host-owned open operation.
pub struct SettingsDocumentStore {
    /// Observable state source shared by the registered header action.
    pub store: Arc<SnapshotStore<SettingsDocumentState>>,
    describe: Arc<dyn SettingsDescribeFace>,
    remote: Arc<dyn SettingsDocumentRemote>,
    following: Mutex<Option<Unsubscribe>>,
}

impl SettingsDocumentStore {
    pub fn new(
        describe: Arc<dyn SettingsDescribeFace>,
        remote: Arc<dyn SettingsDocumentRemote>,
    ) -> Self {
        Self {
            store: Arc::new(SnapshotStore::new(
                SettingsDocumentState::default(),
                FlushMode::Sync,
                None,
            )),
            describe,
            remote,
            following: Mutex::new(None),
        }
    }

    /// Current snapshot convenience for non-render callers.
    pub fn snapshot(&self) -> SettingsDocumentState {
        self.store.get_snapshot()
    }

    /// Begin following the mirror (idempotent) and reflect whether the current
    /// provider owns a local document.
    pub async fn load(&self) -> Result<(), String> {
        {
            let mut following = self
                .following
                .lock()
                .expect("settings document follower poisoned");
            if following.is_none() {
                let store = Arc::clone(&self.store);
                let describe = Arc::clone(&self.describe);
                *following = Some(self.describe.subscribe(Box::new(move || {
                    Self::derive_with(&store, describe.snapshot());
                })));
            }
        }
        self.store.update(|state| {
            state.status = SettingsDocumentStatus::Loading;
            state.error = None;
        });
        self.describe.ensure().await?;
        self.derive();
        Ok(())
    }

    /// Open the loaded document once; concurrent gestures collapse behind the
    /// in-flight action.
    pub async fn open(&self) {
        let current = self.snapshot();
        if current.status != SettingsDocumentStatus::Ready || current.opening {
            return;
        }
        self.store.update(|state| {
            state.opening = true;
            state.error = None;
        });
        let result = self.remote.open_settings_document().await;
        if let Err(message) = result {
            self.store.update(|state| {
                state.error = Some(message);
            });
        }
        self.store.update(|state| {
            state.opening = false;
        });
    }

    /// Stop following the mirror.
    pub fn dispose(&self) {
        let unsubscribe = self
            .following
            .lock()
            .expect("settings document follower poisoned")
            .take();
        if let Some(unsubscribe) = unsubscribe {
            unsubscribe();
        }
    }

    /// Reflect the current mirror snapshot.
    pub fn derive(&self) {
        Self::derive_with(&self.store, self.describe.snapshot());
    }

    fn derive_with(
        store: &Arc<SnapshotStore<SettingsDocumentState>>,
        mirrored: SettingsDescribeSnapshot,
    ) {
        let Some(view) = mirrored.view else {
            if let Some(error) = mirrored.error {
                store.update(|state| {
                    state.status = SettingsDocumentStatus::Unavailable;
                    state.error = Some(error);
                });
            }
            return;
        };
        store.update(|state| {
            state.status = if view.has_document {
                SettingsDocumentStatus::Ready
            } else {
                SettingsDocumentStatus::Unavailable
            };
            state.error = None;
        });
    }
}

impl Drop for SettingsDocumentStore {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures;

    struct FakeDescribe {
        snapshot: Mutex<SettingsDescribeSnapshot>,
        subscribed: Mutex<bool>,
    }

    impl FakeDescribe {
        fn new(snapshot: SettingsDescribeSnapshot) -> Self {
            Self {
                snapshot: Mutex::new(snapshot),
                subscribed: Mutex::new(false),
            }
        }
    }

    impl SettingsDescribeFace for FakeDescribe {
        fn subscribe(&self, _: Box<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send> {
            *self.subscribed.lock().unwrap() = true;
            Box::new(|| {})
        }

        fn ensure(&self) -> DocumentFuture<Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn snapshot(&self) -> SettingsDescribeSnapshot {
            self.snapshot.lock().unwrap().clone()
        }
    }

    struct FakeRemote {
        result: Mutex<Option<Result<(), String>>>,
    }

    impl SettingsDocumentRemote for FakeRemote {
        fn open_settings_document(&self) -> DocumentFuture<Result<(), String>> {
            let result = self.result.lock().unwrap().take().unwrap_or(Ok(()));
            Box::pin(async move { result })
        }
    }

    fn harness(view: Option<SettingsDescribeView>, error: Option<String>) -> SettingsDocumentStore {
        SettingsDocumentStore::new(
            Arc::new(FakeDescribe::new(SettingsDescribeSnapshot { view, error })),
            Arc::new(FakeRemote {
                result: Mutex::new(Some(Err("denied".into()))),
            }),
        )
    }

    #[test]
    fn load_derives_ready_and_unavailable_states() {
        let ready = harness(Some(SettingsDescribeView { has_document: true }), None);
        futures::executor::block_on(ready.load()).unwrap();
        assert_eq!(ready.snapshot().status, SettingsDocumentStatus::Ready);
        assert_eq!(ready.snapshot().error, None);

        let missing = harness(
            Some(SettingsDescribeView {
                has_document: false,
            }),
            None,
        );
        futures::executor::block_on(missing.load()).unwrap();
        assert_eq!(
            missing.snapshot().status,
            SettingsDocumentStatus::Unavailable
        );

        let failed = harness(None, Some("mirror failed".into()));
        futures::executor::block_on(failed.load()).unwrap();
        let state = failed.snapshot();
        assert_eq!(state.status, SettingsDocumentStatus::Unavailable);
        assert_eq!(state.error.as_deref(), Some("mirror failed"));
    }

    #[test]
    fn open_collapses_unavailable_and_records_only_diagnostic_error() {
        let unavailable = harness(
            Some(SettingsDescribeView {
                has_document: false,
            }),
            None,
        );
        futures::executor::block_on(unavailable.load()).unwrap();
        futures::executor::block_on(unavailable.open());
        assert!(!unavailable.snapshot().opening);
        assert_eq!(unavailable.snapshot().error, None);

        let ready = harness(Some(SettingsDescribeView { has_document: true }), None);
        futures::executor::block_on(ready.load()).unwrap();
        futures::executor::block_on(ready.open());
        let state = ready.snapshot();
        assert!(!state.opening);
        assert_eq!(state.error.as_deref(), Some("denied"));
    }
}
