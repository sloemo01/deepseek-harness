//! Credential-scoped `/models` cache with single-flight loads, background refresh,
//! and last-known-good retention.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::FutureExt;
use futures::future::Shared;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use dsh_llm_llm::units::u085a::LlmError;

use super::listing::ModelListing;
use super::listing_config::{ListingSettings, MAX_TIMER_DELAY_MS};
use super::types::Headers;
use super::upload_index::serialize_auth_headers;

/// Host-owned inputs of one cache instance.
#[async_trait]
pub trait ListingCacheDependencies: Send + Sync {
    fn settings(&self) -> Option<ListingSettings>;
    async fn credential(&self, url: &str) -> Result<Option<Headers>, String>;
    async fn load(
        &self,
        url: &str,
        headers: Headers,
        signal: CancellationToken,
    ) -> Result<ModelListing, LlmError>;
    fn now(&self) -> u64;
    fn info(&self, message: &str);
    fn warn(&self, message: &str);
    fn changed(&self);
}

/// What request resolution reads.
#[derive(Clone, Debug, PartialEq)]
pub struct ListingView {
    pub authenticated: bool,
    pub listing: Option<ModelListing>,
}

type SharedLoad = Shared<futures::future::BoxFuture<'static, ()>>;

struct CacheState {
    scope: Option<String>,
    listing: Option<ModelListing>,
    settled_at: Option<u64>,
    inflight: Option<SharedLoad>,
    request: Option<CancellationToken>,
    timer: Option<CancellationToken>,
    generation: u64,
    failing: bool,
    closed: bool,
    pending_operations: usize,
}

impl Default for CacheState {
    fn default() -> Self {
        Self {
            scope: None,
            listing: None,
            settled_at: None,
            inflight: None,
            request: None,
            timer: None,
            generation: 0,
            failing: false,
            closed: false,
            pending_operations: 0,
        }
    }
}

/// One route's listing cache; each endpoint and credential pair has its own scope.
pub struct ModelListingCache {
    dependencies: Arc<dyn ListingCacheDependencies>,
    state: Mutex<CacheState>,
}

impl ModelListingCache {
    pub fn new(dependencies: Arc<dyn ListingCacheDependencies>) -> Arc<Self> {
        Arc::new(Self {
            dependencies,
            state: Mutex::new(CacheState::default()),
        })
    }

    /// The last published view, without I/O.
    pub fn current(&self) -> ListingView {
        let state = self.state.lock().expect("listing cache state poisoned");
        ListingView {
            authenticated: state.scope.is_some(),
            listing: state.listing.clone(),
        }
    }

    fn scope(settings: &ListingSettings, headers: &Headers) -> String {
        let digest = Sha256::digest(serialize_auth_headers(headers).as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        format!("{}\n{digest}", settings.url)
    }

    fn rescope(&self, scope: Option<String>) {
        let mut state = self.state.lock().expect("listing cache state poisoned");
        if let Some(timer) = state.timer.take() {
            timer.cancel();
        }
        if let Some(request) = state.request.take() {
            request.cancel();
        }
        state.scope = scope;
        state.listing = None;
        state.settled_at = None;
        state.inflight = None;
        state.failing = false;
        state.generation += 1;
    }

    /// Discard the listing and abort any in-flight load.
    pub fn invalidate(&self) {
        let scope = self
            .state
            .lock()
            .expect("listing cache state poisoned")
            .scope
            .clone();
        self.rescope(scope);
    }

    fn notify(&self) {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dependencies.changed())) {
            Ok(()) => {}
            Err(_) => self.dependencies.warn(
                "model listing change notification failed (unknown panic); reload the model catalog",
            ),
        }
    }

    fn start(self: &Arc<Self>, settings: ListingSettings, headers: Headers) -> SharedLoad {
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let shared = async move {
            let _ = done_rx.await;
        }
        .boxed()
        .shared();
        let request = CancellationToken::new();
        let limit = request.child_token();
        let generation = {
            let mut state = self.state.lock().expect("listing cache state poisoned");
            if let Some(inflight) = &state.inflight {
                return inflight.clone();
            }
            if let Some(timer) = state.timer.take() {
                timer.cancel();
            }
            state.generation += 1;
            state.request = Some(request.clone());
            state.inflight = Some(shared.clone());
            state.pending_operations += 1;
            state.generation
        };
        let timeout_signal = limit.clone();
        let timeout_ms = settings.timeout_ms();
        tokio::spawn(async move {
            tokio::select! {
                _ = timeout_signal.cancelled() => {}
                _ = tokio::time::sleep(Duration::from_secs_f64(timeout_ms / 1000.0)) => timeout_signal.cancel(),
            }
        });
        let this = Arc::clone(self);
        let task_settings = settings.clone();
        tokio::spawn(async move {
            let result = this
                .dependencies
                .load(&task_settings.url, headers, limit.clone())
                .await;
            limit.cancel();
            let mut changed = false;
            let mut info_message = None;
            let mut warn_message = None;
            {
                let mut state = this.state.lock().expect("listing cache state poisoned");
                if generation == state.generation {
                    match result {
                        Ok(listing) => {
                            changed = state.listing.as_ref() != Some(&listing);
                            info_message = Some(format!(
                                "model listing from {} loaded {} model(s), skipped {} row(s)",
                                task_settings.url,
                                listing.entries.len(),
                                listing.skipped
                            ));
                            state.listing = Some(listing);
                            state.settled_at = Some(this.dependencies.now());
                            state.failing = false;
                        }
                        Err(error) => {
                            if !state.failing {
                                let fallback = if state.listing.is_none() {
                                    "using the bundled catalog"
                                } else {
                                    "keeping the previous catalog"
                                };
                                warn_message = Some(format!(
                                    "model listing from {} failed (LlmError: {}); {fallback}",
                                    task_settings.url, error.failure.message
                                ));
                            }
                            state.settled_at = Some(this.dependencies.now());
                            state.failing = true;
                        }
                    }
                    state.inflight = None;
                    state.request = None;
                }
            }
            if let Some(message) = info_message {
                this.dependencies.info(&message);
            }
            if let Some(message) = warn_message {
                this.dependencies.warn(&message);
            }
            if changed {
                this.notify();
            }
            this.schedule(&task_settings, generation);
            this.finish_operation();
            let _ = done_tx.send(());
        });
        shared
    }

    /// Resolve the view for the current credential. The first access waits for
    /// its load; later accesses return at once and refresh stale listings in background.
    pub async fn view(
        self: &Arc<Self>,
        settings: ListingSettings,
        signal: Option<CancellationToken>,
    ) -> Result<ListingView, String> {
        let headers = self.dependencies.credential(&settings.url).await?;
        if signal.as_ref().is_some_and(CancellationToken::is_cancelled) {
            return Err("aborted".into());
        }
        if self
            .state
            .lock()
            .expect("listing cache state poisoned")
            .closed
        {
            return Ok(self.current());
        }
        let scope = headers
            .as_ref()
            .map(|headers| Self::scope(&settings, headers));
        let rescope = {
            let state = self.state.lock().expect("listing cache state poisoned");
            state.scope != scope
        };
        if rescope {
            self.rescope(scope);
        }
        if let Some(headers) = headers {
            let first_or_inflight = {
                let state = self.state.lock().expect("listing cache state poisoned");
                state.settled_at.is_none()
            };
            if first_or_inflight {
                let load = self.start(settings.clone(), headers);
                if let Some(signal) = signal {
                    tokio::select! {
                        _ = signal.cancelled() => return Err("aborted".into()),
                        _ = load => {}
                    }
                } else {
                    load.await;
                }
            } else {
                let stale = {
                    let state = self.state.lock().expect("listing cache state poisoned");
                    state.settled_at.is_some_and(|settled| {
                        self.dependencies.now().saturating_sub(settled) >= settings.max_age_ms()
                    })
                };
                if stale {
                    let _ = self.start(settings, headers);
                }
            }
        }
        Ok(self.current())
    }

    /// Stop automatic refresh and abort loads; later results and accesses change nothing.
    pub async fn dispose(&self) {
        let request = {
            let mut state = self.state.lock().expect("listing cache state poisoned");
            state.closed = true;
            state.generation += 1;
            if let Some(timer) = state.timer.take() {
                timer.cancel();
            }
            state.request.take()
        };
        if let Some(request) = request {
            request.cancel();
        }
        loop {
            let pending = self
                .state
                .lock()
                .expect("listing cache state poisoned")
                .pending_operations;
            if pending == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    fn finish_operation(&self) {
        let mut state = self.state.lock().expect("listing cache state poisoned");
        state.pending_operations = state.pending_operations.saturating_sub(1);
    }

    fn schedule(self: &Arc<Self>, settings: &ListingSettings, generation: u64) {
        let (closed, settled_at) = {
            let mut state = self.state.lock().expect("listing cache state poisoned");
            if let Some(timer) = state.timer.take() {
                timer.cancel();
            }
            (state.closed, state.settled_at)
        };
        if closed || settings.max_age_ms() == 0 || generation != self.generation() {
            return;
        }
        let age = settled_at
            .map(|settled| self.dependencies.now().saturating_sub(settled))
            .unwrap_or(0);
        let delay = settings
            .max_age_ms()
            .saturating_sub(age)
            .max(1)
            .min(MAX_TIMER_DELAY_MS);
        let token = CancellationToken::new();
        {
            let mut state = self.state.lock().expect("listing cache state poisoned");
            if state.closed || state.generation != generation {
                return;
            }
            state.timer = Some(token.clone());
        }
        let this = Arc::clone(self);
        let previous = settings.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = token.cancelled() => {}
                _ = tokio::time::sleep(Duration::from_millis(delay)) => {
                    {
                        let mut state = this.state.lock().expect("listing cache state poisoned");
                        state.pending_operations += 1;
                    }
                    this.refresh(previous, generation).await;
                    this.finish_operation();
                }
            }
        });
    }

    fn generation(&self) -> u64 {
        self.state
            .lock()
            .expect("listing cache state poisoned")
            .generation
    }

    async fn refresh(self: &Arc<Self>, previous: ListingSettings, generation: u64) {
        let mut settings = previous;
        let mut failed = None;
        let next = self.dependencies.settings();
        if next.is_none() {
            self.invalidate();
            self.notify();
            return;
        }
        if let Some(next) = next {
            settings = next;
            let was_authenticated = self.current().authenticated;
            if let Err(error) = self.view(settings.clone(), None).await {
                failed = Some(error);
            }
            if self.closed() {
                return;
            }
            if was_authenticated && !self.current().authenticated {
                self.notify();
            }
        }
        if let Some(error) = failed {
            let mut state = self.state.lock().expect("listing cache state poisoned");
            if !state.failing {
                drop(state);
                self.dependencies.warn(&format!(
                    "model listing refresh failed ({error}); keeping the previous catalog; check listing configuration and credentials"
                ));
                let mut state = self.state.lock().expect("listing cache state poisoned");
                state.failing = true;
                state.settled_at = Some(self.dependencies.now());
            } else {
                state.failing = true;
                state.settled_at = Some(self.dependencies.now());
            }
        }
        if !self.closed() && self.generation() == generation {
            let inflight = self
                .state
                .lock()
                .expect("listing cache state poisoned")
                .inflight
                .is_some();
            if !inflight {
                self.schedule(&settings, generation);
            }
        }
    }

    fn closed(&self) -> bool {
        self.state
            .lock()
            .expect("listing cache state poisoned")
            .closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::units::u087b::listing::{
        ClientRequirement, ListedCapabilities, ListedFacts, ListingEntry,
    };

    struct Deps {
        settings: ListingSettings,
        loads: AtomicUsize,
        now_ms: AtomicUsize,
        listing: ModelListing,
    }

    impl Deps {
        fn new(max_age_ms: u64) -> Self {
            Self {
                settings: ListingSettings::new(100.0, max_age_ms, "https://api.example.com/models"),
                loads: AtomicUsize::new(0),
                now_ms: AtomicUsize::new(0),
                listing: ModelListing {
                    entries: vec![ListingEntry {
                        id: "m".into(),
                        name: None,
                        requirement: ClientRequirement::None,
                        capabilities: ListedCapabilities::usable(ListedFacts {
                            input_modalities: vec![dsh_llm_llm::units::u085a::ModelModality::Text],
                            ..ListedFacts::default()
                        }),
                        badge: None,
                    }],
                    skipped: 0,
                },
            }
        }
    }

    #[async_trait]
    impl ListingCacheDependencies for Deps {
        fn settings(&self) -> Option<ListingSettings> {
            Some(self.settings.clone())
        }
        async fn credential(&self, _url: &str) -> Result<Option<Headers>, String> {
            Ok(Some(BTreeMap::from([(
                "authorization".to_owned(),
                "Bearer x".to_owned(),
            )])))
        }
        async fn load(
            &self,
            _url: &str,
            _headers: Headers,
            _signal: CancellationToken,
        ) -> Result<ModelListing, LlmError> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            Ok(self.listing.clone())
        }
        fn now(&self) -> u64 {
            self.now_ms.load(Ordering::SeqCst) as u64
        }
        fn info(&self, _message: &str) {}
        fn warn(&self, _message: &str) {}
        fn changed(&self) {}
    }

    #[tokio::test]
    async fn first_view_waits_and_fresh_views_reuse_single_load() {
        let deps = Arc::new(Deps::new(600_000));
        let cache = ModelListingCache::new(deps.clone());
        let first = cache.view(deps.settings.clone(), None).await.unwrap();
        assert!(first.authenticated);
        assert_eq!(first.listing.unwrap().entries[0].id, "m");
        let second = cache.view(deps.settings.clone(), None).await.unwrap();
        assert!(second.listing.is_some());
        assert_eq!(deps.loads.load(Ordering::SeqCst), 1);
        cache.dispose().await;
    }

    #[tokio::test]
    async fn stale_access_starts_background_refresh_without_waiting() {
        let deps = Arc::new(Deps::new(1));
        let cache = ModelListingCache::new(deps.clone());
        cache.view(deps.settings.clone(), None).await.unwrap();
        deps.now_ms.store(10, Ordering::SeqCst);
        cache.view(deps.settings.clone(), None).await.unwrap();
        for _ in 0..20 {
            if deps.loads.load(Ordering::SeqCst) == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(deps.loads.load(Ordering::SeqCst), 2);
        cache.dispose().await;
    }
}
