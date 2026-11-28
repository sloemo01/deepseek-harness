//! Optional Remote metadata mirror and Session-bound translation gate.
//!
//! This module is deliberately free of the browser slot registry: it implements
//! the revision, cancellation, refresh, and routing behavior owned by
//! `client/mount.ts`. Registry and event wiring attach to these methods without
//! changing the behavioral state machine.

use std::sync::{Arc, Mutex, Weak};

use dsh_experimental_translator::units::u075b::TranslationRequest;
use dsh_prelude::async_trait;
use tokio::sync::watch;

use super::abort::{AbortController, AbortError, AbortSignal};
use super::form::SnapshotStore;
use super::host::CotTranslationRemoteError;
use super::types::{CotTranslationPreferences, CotTranslationSnapshot, utf16_len};

/// Browser Remote surface generated for the Host controller.
#[async_trait]
pub trait CotTranslationRemote: Send + Sync {
    async fn limits(
        &self,
        signal: AbortSignal,
    ) -> Result<CotTranslationSnapshot, CotTranslationRemoteError>;
    async fn translate(
        &self,
        request: TranslationRequest,
        signal: AbortSignal,
    ) -> Result<String, CotTranslationRemoteError>;
}

/// Errors visible through the injected Session-bound translation callback.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum CotClientError {
    #[error("{0}")]
    Aborted(#[from] AbortError),
    #[error("{0}")]
    Remote(#[from] CotTranslationRemoteError),
    #[error("Translation preferences or limits changed")]
    Changed,
    #[error("cot-translation client is disposed")]
    Disposed,
}

type WarningSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Invalidation callback registered before the authoritative initial metadata read.
pub type InvalidationCallback = Arc<dyn Fn() + Send + Sync>;

fn no_warning(_: &str) {}

#[derive(Debug)]
struct MirrorState {
    revision: u64,
    last_read_revision: i64,
    accepted_revision: i64,
    updating: bool,
    disposed: bool,
}

/// Accepted Host values and request gates shared by every reasoning instance.
pub struct CotTranslationClient {
    remote: Arc<dyn CotTranslationRemote>,
    lifetime: AbortController,
    state: Arc<Mutex<MirrorState>>,
    update_tx: watch::Sender<u64>,
    update_rx: watch::Receiver<u64>,
    pub preferences: SnapshotStore<CotTranslationPreferences>,
    pub translation_limit: SnapshotStore<usize>,
    pub available_providers:
        SnapshotStore<Vec<dsh_experimental_translator::units::u075b::TranslationProvider>>,
    warn: WarningSink,
}

impl CotTranslationClient {
    /// Mount after the authoritative initial metadata read. Like the browser
    /// contribution, no renderer is exposed before this succeeds.
    pub async fn mount(remote: Arc<dyn CotTranslationRemote>) -> Result<Arc<Self>, CotClientError> {
        Self::mount_with_warning_sink(remote, Arc::new(no_warning)).await
    }

    pub async fn mount_with_warning_sink(
        remote: Arc<dyn CotTranslationRemote>,
        warn: WarningSink,
    ) -> Result<Arc<Self>, CotClientError> {
        Self::mount_with_registration(remote, warn, |_| {}).await
    }

    /// Mount with event registration performed before the initial metadata
    /// query, matching `registerUi`. This closes the race in which settings or
    /// credentials change while the first `limits` request is in flight.
    pub async fn mount_with_registration(
        remote: Arc<dyn CotTranslationRemote>,
        warn: WarningSink,
        register_invalidate: impl FnOnce(InvalidationCallback),
    ) -> Result<Arc<Self>, CotClientError> {
        let lifetime = AbortController::new();
        let state = Arc::new(Mutex::new(MirrorState {
            revision: 0,
            last_read_revision: -1,
            accepted_revision: -1,
            updating: false,
            disposed: false,
        }));
        let client_slot = Arc::new(Mutex::new(None::<Weak<Self>>));
        let callback_state = state.clone();
        let callback_slot = client_slot.clone();
        register_invalidate(Arc::new(move || {
            let client = callback_slot
                .lock()
                .expect("translation client slot poisoned")
                .as_ref()
                .and_then(Weak::upgrade);
            if let Some(client) = client {
                client.invalidate();
            } else {
                callback_state
                    .lock()
                    .expect("translation mirror poisoned")
                    .revision += 1;
            }
        }));

        let initial = match read_metadata(remote.clone(), state.clone(), lifetime.signal()).await {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(error)) => {
                lifetime.abort("cot-translation initial metadata rejected");
                return Err(error.into());
            }
            Err(error) => {
                lifetime.abort("cot-translation initial metadata failed");
                return Err(error);
            }
        };
        let last_read_revision = state
            .lock()
            .expect("translation mirror poisoned")
            .last_read_revision;
        state
            .lock()
            .expect("translation mirror poisoned")
            .accepted_revision = last_read_revision;
        let (update_tx, update_rx) = watch::channel(0u64);
        let client = Arc::new(Self {
            remote,
            lifetime,
            state,
            update_tx,
            update_rx,
            preferences: SnapshotStore::new(initial.preferences),
            translation_limit: SnapshotStore::new(initial.max_text_chars),
            available_providers: SnapshotStore::new(initial.available_providers),
            warn,
        });
        *client_slot
            .lock()
            .expect("translation client slot poisoned") = Some(Arc::downgrade(&client));
        if client.accepted_revision() != client.revision() as i64 {
            client.refresh();
        }
        Ok(client)
    }

    /// Metadata invalidation shared by settings, credentials, account, model,
    /// and reconnection notifications.
    pub fn invalidate(self: &Arc<Self>) {
        {
            let mut state = self.state.lock().expect("translation mirror poisoned");
            if state.disposed {
                return;
            }
            state.revision += 1;
        }
        self.refresh();
    }

    /// The six Remote invalidation sources forwarded by `mount.ts`.
    pub fn remote_event(self: &Arc<Self>, event: &str) {
        if matches!(
            event,
            "settings/document-updated"
                | "llm/adapters-updated"
                | "deepseek-account/session-expired"
                | "deepseek-account/model-sign-in-required"
                | "credentials/record-updated"
                | "credentials/reference-updated"
        ) {
            self.invalidate();
        }
    }

    pub fn connection_reset(self: &Arc<Self>) {
        self.invalidate();
    }

    /// Refresh native route eligibility without sending reasoning or starting inference.
    pub fn refresh_providers(self: &Arc<Self>) {
        self.invalidate();
    }

    fn refresh(self: &Arc<Self>) {
        {
            let mut state = self.state.lock().expect("translation mirror poisoned");
            if state.updating || state.accepted_revision < 0 || state.disposed {
                return;
            }
            state.updating = true;
        }
        let this = Arc::downgrade(self);
        let remote = self.remote.clone();
        let shared = self.state.clone();
        let signal = self.lifetime.signal();
        let preferences = self.preferences.clone();
        let translation_limit = self.translation_limit.clone();
        let available_providers = self.available_providers.clone();
        let update_tx = self.update_tx.clone();
        tokio::spawn(async move {
            let result = read_metadata(remote, shared.clone(), signal).await;
            let mut publish_warning: Option<WarningSink> = None;
            if let Some(client) = this.upgrade() {
                let disposed = shared.lock().expect("translation mirror poisoned").disposed;
                match result {
                    Ok(Ok(snapshot)) if !disposed => {
                        preferences.set(snapshot.preferences);
                        translation_limit.set(snapshot.max_text_chars);
                        available_providers.set(snapshot.available_providers);
                        let last = shared
                            .lock()
                            .expect("translation mirror poisoned")
                            .last_read_revision;
                        shared
                            .lock()
                            .expect("translation mirror poisoned")
                            .accepted_revision = last;
                    }
                    Ok(Ok(_)) | Ok(Err(_)) => {}
                    Err(_) => {
                        if !disposed {
                            publish_warning = Some(client.warn.clone());
                        }
                    }
                }
            }
            {
                let mut state = shared.lock().expect("translation mirror poisoned");
                state.updating = false;
            }
            let next_generation = update_tx.borrow().wrapping_add(1);
            let _ = update_tx.send(next_generation);
            if let Some(warn) = publish_warning {
                warn("cot-translation: could not refresh Host preferences and request limits");
            }
            let retry = {
                let state = shared.lock().expect("translation mirror poisoned");
                state.revision as i64 != state.last_read_revision && !state.disposed
            };
            if retry {
                if let Some(client) = this.upgrade() {
                    client.refresh();
                }
            }
        });
    }

    /// Session-bound cancellation-aware translation callback. A caller-supplied
    /// Session id is always replaced by the owning slot Session id.
    pub async fn translate(
        self: &Arc<Self>,
        mut request: TranslationRequest,
        session_id: impl Into<String>,
        signal: AbortSignal,
    ) -> Result<String, CotClientError> {
        if self.accepted_revision() != self.revision() as i64 {
            self.refresh();
        }
        loop {
            let updating = self
                .state
                .lock()
                .expect("translation mirror poisoned")
                .updating;
            if !updating {
                break;
            }
            let mut rx = self.update_rx.clone();
            if rx.changed().await.is_err() {
                break;
            }
        }
        signal.throw_if_aborted()?;
        let accepted = self.preferences.get_snapshot();
        let limit = self.translation_limit.get_snapshot();
        let invalid = {
            let state = self.state.lock().expect("translation mirror poisoned");
            state.disposed || state.accepted_revision != state.revision as i64
        } || request.provider != Some(accepted.provider)
            || (accepted.target_language != "auto"
                && request.target_language != accepted.target_language)
            || utf16_len(&request.text) > limit;
        if invalid {
            return Err(CotClientError::Changed);
        }
        request.session_id = Some(session_id.into());
        Ok(self.remote.translate(request, signal).await?)
    }

    /// Withdraw UI behavior and cancel metadata queries before the generated
    /// Remote contribution is unmounted by the integration layer.
    pub async fn dispose(&self) {
        {
            let mut state = self.state.lock().expect("translation mirror poisoned");
            if state.disposed {
                return;
            }
            state.disposed = true;
        }
        self.lifetime.abort("cot-translation plugin disposed");
        loop {
            let updating = self
                .state
                .lock()
                .expect("translation mirror poisoned")
                .updating;
            if !updating {
                break;
            }
            let mut rx = self.update_rx.clone();
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    pub fn is_disposed(&self) -> bool {
        self.state
            .lock()
            .expect("translation mirror poisoned")
            .disposed
    }

    fn revision(&self) -> u64 {
        self.state
            .lock()
            .expect("translation mirror poisoned")
            .revision
    }

    fn accepted_revision(&self) -> i64 {
        self.state
            .lock()
            .expect("translation mirror poisoned")
            .accepted_revision
    }
}

/// Read until the revision observed before the query is still current when it
/// settles. Outer errors are transport failures; inner Remote errors are kept
/// distinct so initial mount can roll back and refresh can warn and retry later.
async fn read_metadata(
    remote: Arc<dyn CotTranslationRemote>,
    state: Arc<Mutex<MirrorState>>,
    signal: AbortSignal,
) -> Result<Result<CotTranslationSnapshot, CotTranslationRemoteError>, CotClientError> {
    loop {
        let observed = {
            let mut shared = state.lock().expect("translation mirror poisoned");
            let observed = shared.revision;
            shared.last_read_revision = observed as i64;
            observed
        };
        let result = remote.limits(signal.clone()).await;
        let (disposed, current) = {
            let shared = state.lock().expect("translation mirror poisoned");
            (shared.disposed, shared.revision)
        };
        if disposed {
            return Err(CotClientError::Disposed);
        }
        if observed == current {
            return Ok(result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_experimental_translator::units::u075b::TranslationProvider;
    use std::sync::Mutex;

    struct Remote {
        catalog: Mutex<CotTranslationSnapshot>,
        limits_calls: Mutex<usize>,
        translate_calls: Mutex<Vec<TranslationRequest>>,
    }

    impl Remote {
        fn new() -> Self {
            Self {
                catalog: Mutex::new(CotTranslationSnapshot {
                    max_text_chars: 12,
                    preferences: CotTranslationPreferences::default(),
                    available_providers: vec![
                        TranslationProvider::Bing,
                        TranslationProvider::Google,
                    ],
                }),
                limits_calls: Mutex::new(0),
                translate_calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl CotTranslationRemote for Remote {
        async fn limits(
            &self,
            _signal: AbortSignal,
        ) -> Result<CotTranslationSnapshot, CotTranslationRemoteError> {
            *self.limits_calls.lock().unwrap() += 1;
            Ok(self.catalog.lock().unwrap().clone())
        }
        async fn translate(
            &self,
            request: TranslationRequest,
            _signal: AbortSignal,
        ) -> Result<String, CotTranslationRemoteError> {
            self.translate_calls.lock().unwrap().push(request);
            Ok("translated".to_owned())
        }
    }

    fn request(provider: TranslationProvider, target: &str, text: &str) -> TranslationRequest {
        TranslationRequest {
            text: text.to_owned(),
            target_language: target.to_owned(),
            source_language: None,
            provider: Some(provider),
            session_id: Some("forged".to_owned()),
        }
    }

    #[tokio::test]
    async fn invalidation_during_initial_read_rereads_before_mount() {
        struct Gated {
            remote: Remote,
            entered: tokio::sync::Notify,
            release: tokio::sync::Notify,
        }
        #[async_trait]
        impl CotTranslationRemote for Gated {
            async fn limits(
                &self,
                signal: AbortSignal,
            ) -> Result<CotTranslationSnapshot, CotTranslationRemoteError> {
                let call = {
                    let mut calls = self.remote.limits_calls.lock().unwrap();
                    *calls += 1;
                    *calls
                };
                if call == 1 {
                    self.entered.notify_one();
                    self.release.notified().await;
                }
                self.remote.limits(signal).await.map(|snapshot| {
                    // The second read observes the catalog mutation made while
                    // the first request was in flight.
                    if call == 1 {
                        CotTranslationSnapshot {
                            preferences: CotTranslationPreferences::default(),
                            ..snapshot
                        }
                    } else {
                        snapshot
                    }
                })
            }
            async fn translate(
                &self,
                request: TranslationRequest,
                signal: AbortSignal,
            ) -> Result<String, CotTranslationRemoteError> {
                self.remote.translate(request, signal).await
            }
        }

        let gated = Arc::new(Gated {
            remote: Remote::new(),
            entered: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        let callbacks = Arc::new(Mutex::new(Vec::<InvalidationCallback>::new()));
        let registration_callbacks = callbacks.clone();
        let remote: Arc<dyn CotTranslationRemote> = gated.clone();
        let mounting = tokio::spawn(async move {
            CotTranslationClient::mount_with_registration(
                remote,
                Arc::new(no_warning),
                move |callback| registration_callbacks.lock().unwrap().push(callback),
            )
            .await
        });
        gated.entered.notified().await;
        gated.remote.catalog.lock().unwrap().preferences = CotTranslationPreferences {
            provider: TranslationProvider::Google,
            target_language: "ja".into(),
        };
        callbacks.lock().unwrap()[0]();
        gated.release.notify_one();
        let client = mounting.await.unwrap().unwrap();
        assert_eq!(
            client.preferences.get_snapshot().provider,
            TranslationProvider::Google
        );
        assert!(*gated.remote.limits_calls.lock().unwrap() >= 2);
        client.dispose().await;
    }

    #[tokio::test]
    async fn binds_slot_session_and_overrides_forged_source() {
        let remote = Arc::new(Remote::new());
        let client = CotTranslationClient::mount(remote.clone()).await.unwrap();
        let value = client
            .translate(
                request(TranslationProvider::Bing, "ja", "original"),
                "owning-session",
                AbortController::new().signal(),
            )
            .await
            .unwrap();
        assert_eq!(value, "translated");
        assert_eq!(
            remote.translate_calls.lock().unwrap()[0]
                .session_id
                .as_deref(),
            Some("owning-session")
        );
        client.dispose().await;
    }

    #[tokio::test]
    async fn invalidation_refreshes_accepted_values_and_stale_requests_fail() {
        let remote = Arc::new(Remote::new());
        let client = CotTranslationClient::mount(remote.clone()).await.unwrap();
        remote.catalog.lock().unwrap().preferences = CotTranslationPreferences {
            provider: TranslationProvider::Google,
            target_language: "ja".into(),
        };
        remote.catalog.lock().unwrap().max_text_chars = 4;
        client.invalidate();
        for _ in 0..100 {
            if client.preferences.get_snapshot().provider == TranslationProvider::Google {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        assert_eq!(client.translation_limit.get_snapshot(), 4);
        assert!(matches!(
            client
                .translate(
                    request(TranslationProvider::Bing, "zh", "word"),
                    "session",
                    AbortController::new().signal(),
                )
                .await,
            Err(CotClientError::Changed)
        ));
        assert!(matches!(
            client
                .translate(
                    request(TranslationProvider::Google, "ja", "too long"),
                    "session",
                    AbortController::new().signal(),
                )
                .await,
            Err(CotClientError::Changed)
        ));
        assert_eq!(
            client
                .translate(
                    request(TranslationProvider::Google, "ja", "word"),
                    "session",
                    AbortController::new().signal(),
                )
                .await
                .unwrap(),
            "translated"
        );
        client.dispose().await;
    }

    #[tokio::test]
    async fn disposal_prevents_late_submission() {
        let remote = Arc::new(Remote::new());
        let client = CotTranslationClient::mount(remote.clone()).await.unwrap();
        client.dispose().await;
        assert!(matches!(
            client
                .translate(
                    request(TranslationProvider::Bing, "zh", "word"),
                    "session",
                    AbortController::new().signal(),
                )
                .await,
            Err(CotClientError::Changed)
        ));
    }
}
