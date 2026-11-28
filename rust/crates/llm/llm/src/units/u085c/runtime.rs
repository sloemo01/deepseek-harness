//! Provider adapter registry, exact-route validation, streaming preparation, and topology events.
//!
//! Contract decision: this module is the single production LLM runtime
//! ownership plane. It owns adapter registration, configurable-provider topology,
//! call preparation, canonical stream projection, replay stripping, and terminal
//! stream-error normalization, matching oracle `index.ts`. The canonical data
//! vocabulary is `u085b`, matching oracle `types.ts` and `message.ts`; legacy
//! `u085a` serializer internals are not a second public runtime plane.
//!
//! The Cordis waterfall and attachment/filesystem services are represented by
//! narrow native facades (`LlmStreamInterceptor` and `FileReadPathResolver`)
//! until the integrating host wires the cross-lane services.

use std::collections::HashSet;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use async_stream::stream;
use async_trait::async_trait;
use dsh_prelude::tracing;
use futures::FutureExt;
use futures::stream::BoxStream;
use tokio_util::sync::CancellationToken;

use crate::units::u085b::message::{Message, MessageSource, RequestMessage};
use crate::units::u085b::retry_policy::{ResolvedRetryPolicy, resolve_retry_policy};
use crate::units::u085b::types::*;

use super::content::{
    content_has_file, content_has_image, file_handle_text, project_files_to_text,
    project_images_for_text_model, project_tool_updates,
};
use super::error::LlmError;

pub type LlmStream = BoxStream<'static, Result<StreamChunk, LlmError>>;
pub type DispatchFn = Arc<dyn Fn(GenerateOptions) -> LlmStream + Send + Sync>;
pub type BoxFutureSend<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// One adapter-owned model-resolution generation bound to its eventual stream call.
pub struct PreparedAdapterCall {
    pub model: LlmResolvedModelInfo,
    pub dispatch: DispatchFn,
}

/// Provider-wire adapter for the harness message and stream vocabulary.
#[async_trait]
pub trait LlmAdapter: Send + Sync + 'static {
    /// Describe one provider route owned by this adapter.
    fn provider_info(&self, provider: &str) -> LlmProviderInfo {
        LlmProviderInfo {
            id: provider.to_owned(),
            name: provider.to_owned(),
        }
    }

    /// Provider-owned retry policy captured with this route, when configured.
    fn provider_retry_policy(&self, _provider: &str) -> Option<ResolvedRetryPolicy> {
        None
    }

    /// Exact image pricing for one route; implementations must not perform I/O.
    fn image_request_pricing(
        &self,
        _provider: &str,
        _model: &str,
    ) -> Option<Arc<dyn LlmImageRequestPricing>> {
        None
    }

    /// Maximum dimensions and byte budgets used by request serialization.
    fn image_request_target(
        &self,
        _provider: &str,
        _model: &str,
        image: &ImageAttachmentRef,
    ) -> ImageRequestTarget {
        ImageRequestTarget {
            width: image.width,
            height: image.height,
            max_image_bytes: image.bytes,
            image_target_bytes: image.bytes,
        }
    }

    /// Advisory catalog in adapter-preferred order.
    async fn list_models(&self, _provider: &str) -> Result<Vec<LlmModelInfo>, LlmError> {
        Ok(Vec::new())
    }

    /// Resolve all metadata available for one exact model.
    async fn resolve_model(
        &self,
        provider: &str,
        model: &str,
        _signal: Option<CancellationToken>,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        Ok(LlmResolvedModelInfo {
            provider: provider.to_owned(),
            id: model.to_owned(),
            name: model.to_owned(),
            description: None,
            input_modalities: None,
            badge: None,
            context: None,
            default_max_tokens: None,
            reasoning: None,
            system_prompt_update: None,
            tool_update: None,
        })
    }

    /// Stream one exact model call. Iteration failures are represented as
    /// `Err` items and are normalized by the runtime's terminal adapter boundary.
    fn stream(&self, options: GenerateOptions) -> LlmStream;

    /// Bind exact model metadata and dispatch to one adapter generation. The
    /// default mirrors the oracle's `resolveModel` + instance `stream` pairing.
    fn prepare_call(
        self: Arc<Self>,
        provider: String,
        model: String,
        signal: Option<CancellationToken>,
    ) -> BoxFutureSend<Result<PreparedAdapterCall, LlmError>> {
        Box::pin(async move {
            let resolved = self.resolve_model(&provider, &model, signal).await?;
            let dispatcher = self.clone();
            Ok(PreparedAdapterCall {
                model: resolved,
                dispatch: Arc::new(move |options| dispatcher.stream(options)),
            })
        })
    }
}

#[derive(Clone)]
struct AdapterRegistrationEntry {
    adapter: Arc<dyn LlmAdapter>,
    provider: LlmProviderInfo,
    retry_policy: ResolvedRetryPolicy,
}

#[derive(Clone)]
struct PreparedDispatch {
    registration: AdapterRegistrationEntry,
    config: LlmCallConfig,
    model_info: LlmResolvedModelInfo,
    dispatch: DispatchFn,
}

pub type ModelDiscoveryFuture = BoxFutureSend<Result<Vec<LlmDiscoveredModel>, LlmError>>;
pub type ModelDiscoveryFn = Arc<
    dyn Fn(LlmModelDiscoveryRequest, Option<CancellationToken>) -> ModelDiscoveryFuture
        + Send
        + Sync,
>;

#[derive(Default)]
struct RuntimeState {
    adapters: Vec<(String, AdapterRegistrationEntry)>,
    directory: Vec<(String, LlmConfigurableProvider)>,
    discoveries: Vec<(String, ModelDiscoveryFn)>,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

struct RuntimeInner {
    state: RwLock<RuntimeState>,
    topology_listeners: RwLock<Vec<(u64, Listener)>>,
    stream_interceptors: RwLock<Vec<(u64, Arc<dyn LlmStreamInterceptor>)>>,
    next_listener_id: AtomicU64,
    file_path_resolver: Mutex<Option<Arc<dyn FileReadPathResolver>>>,
}

impl RuntimeInner {
    fn adapter_registration(&self, provider: &str) -> Result<AdapterRegistrationEntry, LlmError> {
        self.state
            .read()
            .expect("llm runtime state poisoned")
            .adapters
            .iter()
            .find(|(id, _)| id == provider)
            .map(|(_, registration)| registration.clone())
            .ok_or_else(|| {
                LlmError::new(
                    format!("no adapter registered for provider \"{provider}\""),
                    "NO_ADAPTER",
                )
            })
    }
}

/// Narrow native facade for the attachment+filesystem path composition used
/// by the oracle. Implementations compose `attachments.fileHostPath(ref)` with
/// `fs.processPathFromHostPath(hostPath)` in the integrating host.
pub trait FileReadPathResolver: Send + Sync {
    fn file_read_path(&self, reference: &FileAttachmentRef) -> Option<String>;
}

/// One-shot continuation in the native `llm/stream` waterfall.
pub type StreamNext = Box<dyn FnOnce() -> LlmStream + Send>;

/// Native waterfall listener around every streaming model call. A listener
/// either invokes `next` (possibly zero or one times at its own timing) or
/// returns a replacement stream to short-circuit dispatch.
pub trait LlmStreamInterceptor: Send + Sync {
    fn intercept(&self, options: GenerateOptions, next: StreamNext) -> LlmStream;
}

/// Subscription/disposer for runtime event and waterfall registrations.
pub struct RuntimeSubscription {
    inner: Weak<RuntimeInner>,
    id: u64,
    kind: SubscriptionKind,
    disposed: AtomicBool,
}

#[derive(Clone, Copy)]
enum SubscriptionKind {
    Topology,
    StreamInterceptor,
}

impl RuntimeSubscription {
    pub fn dispose(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        match self.kind {
            SubscriptionKind::Topology => inner
                .topology_listeners
                .write()
                .expect("topology listeners poisoned")
                .retain(|(id, _)| *id != self.id),
            SubscriptionKind::StreamInterceptor => inner
                .stream_interceptors
                .write()
                .expect("stream interceptors poisoned")
                .retain(|(id, _)| *id != self.id),
        }
    }
}

impl Drop for RuntimeSubscription {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn emit_adapters_updated(inner: &Arc<RuntimeInner>) {
    let listeners = inner
        .topology_listeners
        .read()
        .expect("topology listeners poisoned")
        .clone();
    for (_, listener) in listeners {
        if catch_unwind(AssertUnwindSafe(|| listener())).is_err() {
            tracing::warn!("llm: an llm/adapters-updated listener failed");
        }
    }
}

/// The native `llm` service: adapter registry plus interceptable streaming calls.
#[derive(Clone, Default)]
pub struct LlmRuntime {
    inner: Arc<RuntimeInner>,
}

impl Default for RuntimeInner {
    fn default() -> Self {
        Self {
            state: RwLock::new(RuntimeState::default()),
            topology_listeners: RwLock::new(Vec::new()),
            stream_interceptors: RwLock::new(Vec::new()),
            next_listener_id: AtomicU64::new(1),
            file_path_resolver: Mutex::new(None),
        }
    }
}

struct AdapterOwnership {
    owned: Mutex<HashSet<String>>,
    released: AtomicBool,
}

/// Disposable, atomically replaceable adapter route registration.
pub struct AdapterRegistrationHandle {
    inner: Arc<RuntimeInner>,
    ownership: Arc<AdapterOwnership>,
    adapter: Arc<dyn LlmAdapter>,
}

impl AdapterRegistrationHandle {
    pub fn dispose(&self) {
        if self.ownership.released.swap(true, Ordering::SeqCst) {
            return;
        }
        let owned = std::mem::take(
            &mut *self
                .ownership
                .owned
                .lock()
                .expect("adapter ownership poisoned"),
        );
        {
            let mut state = self
                .inner
                .state
                .write()
                .expect("llm runtime state poisoned");
            state
                .adapters
                .retain(|(provider, _)| !owned.contains(provider));
        }
        emit_adapters_updated(&self.inner);
    }

    /// Atomically replace this registration's complete route set. Validation
    /// is all-or-nothing; an empty replacement is legal while registration is live.
    pub fn replace(&self, providers: &[String]) -> Result<(), LlmError> {
        let mut owned_guard = self
            .ownership
            .owned
            .lock()
            .expect("adapter ownership poisoned");
        if self.ownership.released.load(Ordering::SeqCst) {
            return Err(LlmError::new(
                "a disposed adapter registration cannot replace its routes",
                "REGISTRATION_DISPOSED",
            ));
        }
        let owned_snapshot = owned_guard.clone();
        let new_owned: HashSet<String>;
        {
            let mut state = self
                .inner
                .state
                .write()
                .expect("llm runtime state poisoned");
            let registrations =
                prepare_routes(&state, providers, self.adapter.clone(), &owned_snapshot)?;
            new_owned = registrations
                .iter()
                .map(|registration| registration.provider.id.clone())
                .collect();
            state
                .adapters
                .retain(|(provider, _)| !owned_snapshot.contains(provider));
            for registration in registrations {
                state
                    .adapters
                    .push((registration.provider.id.clone(), registration));
            }
        }
        *owned_guard = new_owned;
        drop(owned_guard);
        emit_adapters_updated(&self.inner);
        Ok(())
    }
}

impl Drop for AdapterRegistrationHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn prepare_routes(
    state: &RuntimeState,
    providers: &[String],
    adapter: Arc<dyn LlmAdapter>,
    owned: &HashSet<String>,
) -> Result<Vec<AdapterRegistrationEntry>, LlmError> {
    let mut unique = HashSet::new();
    let mut registrations = Vec::new();
    for provider in providers {
        if provider.is_empty() {
            return Err(LlmError::new(
                "adapter provider names must be non-empty",
                "INVALID_ADAPTER",
            ));
        }
        let occupied =
            state.adapters.iter().any(|(id, _)| id == provider) && !owned.contains(provider);
        if !unique.insert(provider.clone()) || occupied {
            return Err(LlmError::new(
                format!("an adapter for provider \"{provider}\" is already registered"),
                "DUPLICATE_ADAPTER",
            ));
        }
        let info = adapter.provider_info(provider);
        if info.id != *provider || info.name.is_empty() {
            return Err(LlmError::new(
                format!(
                    "adapter metadata for provider \"{provider}\" must preserve its id and have a non-empty name"
                ),
                "INVALID_ADAPTER",
            ));
        }
        let retry_policy = match adapter.provider_retry_policy(provider) {
            Some(policy) => policy,
            None => {
                resolve_retry_policy(None, &format!("llm: provider \"{provider}\" retryPolicy"))
                    .map_err(|error| LlmError::new(error.to_string(), "INVALID_CONFIG"))?
            }
        };
        registrations.push(AdapterRegistrationEntry {
            adapter: adapter.clone(),
            provider: info,
            retry_policy,
        });
    }
    Ok(registrations)
}

struct DirectoryOwnership {
    held: Mutex<Vec<LlmConfigurableProvider>>,
    released: AtomicBool,
}

/// Live configurable-provider registration, disposable and atomically replaceable.
pub struct DirectoryRegistrationHandle {
    inner: Arc<RuntimeInner>,
    ownership: Arc<DirectoryOwnership>,
}

impl DirectoryRegistrationHandle {
    pub fn dispose(&self) {
        if self.ownership.released.swap(true, Ordering::SeqCst) {
            return;
        }
        let held = std::mem::take(
            &mut *self
                .ownership
                .held
                .lock()
                .expect("directory ownership poisoned"),
        );
        let ids: HashSet<_> = held.iter().map(|entry| entry.provider.clone()).collect();
        {
            let mut state = self
                .inner
                .state
                .write()
                .expect("llm runtime state poisoned");
            state
                .directory
                .retain(|(provider, _)| !ids.contains(provider));
        }
        emit_adapters_updated(&self.inner);
    }

    /// Atomically replace this registration's entries. Empty replacement is legal.
    pub fn replace(&self, entries: &[LlmConfigurableProvider]) -> Result<(), LlmError> {
        let mut held_guard = self
            .ownership
            .held
            .lock()
            .expect("directory ownership poisoned");
        if self.ownership.released.load(Ordering::SeqCst) {
            return Err(LlmError::new(
                "this configurable-provider registration was disposed",
                "REGISTRATION_DISPOSED",
            ));
        }
        let held = held_guard.clone();
        let old: HashSet<_> = held.iter().map(|entry| entry.provider.clone()).collect();
        let detached = {
            let mut state = self
                .inner
                .state
                .write()
                .expect("llm runtime state poisoned");
            let detached = prepare_directory_entries(&state, entries, &held)?;
            state
                .directory
                .retain(|(provider, _)| !old.contains(provider));
            for entry in &detached {
                state
                    .directory
                    .push((entry.provider.clone(), entry.clone()));
            }
            detached
        };
        *held_guard = detached;
        drop(held_guard);
        emit_adapters_updated(&self.inner);
        Ok(())
    }
}

impl Drop for DirectoryRegistrationHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn prepare_directory_entries(
    state: &RuntimeState,
    candidates: &[LlmConfigurableProvider],
    held: &[LlmConfigurableProvider],
) -> Result<Vec<LlmConfigurableProvider>, LlmError> {
    let own: HashSet<_> = held.iter().map(|entry| entry.provider.as_str()).collect();
    let mut detached = Vec::new();
    for entry in candidates {
        if entry.provider.is_empty()
            || entry.display_name.is_empty()
            || entry.settings_ns.is_empty()
        {
            return Err(LlmError::new(
                "configurable providers need a non-empty provider, displayName, and settingsNs",
                "INVALID_DIRECTORY",
            ));
        }
        if entry.settings_path.iter().any(|segment| segment.is_empty()) {
            return Err(LlmError::new(
                format!(
                    "configurable provider \"{}\" has an empty settingsPath segment",
                    entry.provider
                ),
                "INVALID_DIRECTORY",
            ));
        }
        let occupied = state
            .directory
            .iter()
            .any(|(provider, _)| provider == &entry.provider)
            && !own.contains(entry.provider.as_str());
        if occupied
            || detached
                .iter()
                .any(|seen: &LlmConfigurableProvider| seen.provider == entry.provider)
        {
            return Err(LlmError::new(
                format!(
                    "configurable provider \"{}\" is already declared",
                    entry.provider
                ),
                "DUPLICATE_DIRECTORY",
            ));
        }
        detached.push(entry.clone());
    }
    Ok(detached)
}

/// Disposable model-discovery offer.
pub struct DiscoveryRegistrationHandle {
    inner: Arc<RuntimeInner>,
    settings_ns: String,
    disposed: AtomicBool,
}

impl DiscoveryRegistrationHandle {
    pub fn dispose(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.inner
            .state
            .write()
            .expect("llm runtime state poisoned")
            .discoveries
            .retain(|(settings_ns, _)| settings_ns != &self.settings_ns);
    }
}

impl Drop for DiscoveryRegistrationHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Remote carrier error for draft provider interrogation.
#[derive(Clone, Debug)]
pub struct RemoteError {
    pub code: &'static str,
    pub message: String,
    pub settings_ns: String,
    pub base_url: Option<String>,
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for RemoteError {}

fn panic_failure(payload: Box<dyn std::any::Any + Send>) -> LlmError {
    let message = if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "LLM adapter failed".to_owned()
    };
    LlmError::new(message, "UNKNOWN")
}

fn cancellation_failure() -> LlmError {
    LlmError::new("LLM request aborted", "ABORTED")
}

fn throw_if_aborted(signal: &Option<CancellationToken>) -> Result<(), LlmError> {
    if signal.as_ref().is_some_and(CancellationToken::is_cancelled) {
        Err(cancellation_failure())
    } else {
        Ok(())
    }
}

fn detached_modalities(modalities: &Option<Vec<ModelModality>>) -> Option<Vec<ModelModality>> {
    modalities.clone()
}

fn validate_model_info(
    provider: &str,
    model: &str,
    resolved: &LlmResolvedModelInfo,
) -> Result<(), LlmError> {
    if resolved.provider != provider || resolved.id != model || resolved.name.is_empty() {
        return Err(LlmError::new(
            format!(
                "adapter returned invalid exact model metadata for provider \"{provider}\" model \"{model}\""
            ),
            "INVALID_MODEL_INFO",
        ));
    }
    if let Some(context) = &resolved.context {
        if context.context_window.fract() != 0.0 || context.context_window <= 0.0 {
            return Err(LlmError::new(
                format!(
                    "adapter returned invalid context metadata for provider \"{provider}\" model \"{model}\""
                ),
                "INVALID_MODEL_CONTEXT",
            ));
        }
    }
    if let Some(default_max_tokens) = resolved.default_max_tokens {
        if default_max_tokens.fract() != 0.0
            || default_max_tokens <= 0.0
            || default_max_tokens > crate::units::u085b::retry_policy::MAX_SAFE_INTEGER
        {
            return Err(LlmError::new(
                format!(
                    "adapter returned invalid default maxTokens for provider \"{provider}\" model \"{model}\""
                ),
                "INVALID_MODEL_MAX_TOKENS",
            ));
        }
    }
    if let Some(reasoning) = &resolved.reasoning {
        if reasoning.efforts.is_empty() {
            return Err(LlmError::new(
                format!(
                    "adapter returned invalid reasoning metadata for provider \"{provider}\" model \"{model}\""
                ),
                "INVALID_MODEL_REASONING",
            ));
        }
        let mut seen = HashSet::new();
        for effort in &reasoning.efforts {
            if effort.id.is_empty() || effort.name.is_empty() || !seen.insert(effort.id.clone()) {
                return Err(LlmError::new(
                    format!(
                        "adapter returned invalid or duplicate reasoning effort metadata for provider \"{provider}\" model \"{model}\""
                    ),
                    "INVALID_MODEL_REASONING",
                ));
            }
        }
        if reasoning
            .default_effort
            .as_ref()
            .is_some_and(|default| !seen.contains(default))
        {
            return Err(LlmError::new(
                format!(
                    "adapter returned an unknown default reasoning effort for provider \"{provider}\" model \"{model}\""
                ),
                "INVALID_MODEL_REASONING",
            ));
        }
    }
    Ok(())
}

struct ResolvedCall {
    config: LlmCallConfig,
    context: Option<LlmModelContext>,
}

fn resolve_call_with_info(
    config: LlmCallConfig,
    info: LlmResolvedModelInfo,
) -> Result<ResolvedCall, LlmError> {
    let mut resolved_config = config.clone();
    if resolved_config.max_tokens.is_none() && info.default_max_tokens.is_some() {
        resolved_config.max_tokens = info.default_max_tokens;
    }
    let requested = resolved_config.reasoning_effort.clone();
    match &info.reasoning {
        None => {
            if let Some(requested) = requested {
                return Err(LlmError::new(
                    format!(
                        "provider \"{}\" model \"{}\" does not support reasoning effort \"{requested}\"",
                        config.provider, config.model
                    ),
                    "UNSUPPORTED_REASONING_EFFORT",
                ));
            }
        }
        Some(reasoning) => {
            let effective = requested
                .clone()
                .or_else(|| reasoning.default_effort.clone());
            if let Some(effective) = effective {
                if !reasoning
                    .efforts
                    .iter()
                    .any(|effort| effort.id == effective)
                {
                    return Err(LlmError::new(
                        format!(
                            "provider \"{}\" model \"{}\" does not support reasoning effort \"{effective}\"",
                            config.provider, config.model
                        ),
                        "UNSUPPORTED_REASONING_EFFORT",
                    ));
                }
                if requested.as_ref() != Some(&effective) {
                    resolved_config.reasoning_effort = Some(effective);
                }
            }
        }
    }
    Ok(ResolvedCall {
        config: resolved_config,
        context: info.context,
    })
}

/// One model call whose config and adapter registration were resolved together.
pub struct PreparedLlmCall {
    pub config: LlmCallConfig,
    pub retry_policy: ResolvedRetryPolicy,
    pub context: Option<LlmModelContext>,
    pub input_modalities: Option<Vec<ModelModality>>,
    pub system_prompt_update: Option<SystemPromptUpdate>,
    pub tool_update: Option<ToolUpdate>,
    pub adapter_defaults: LlmCallConfigAdapterDefaults,
    dispatch: PreparedDispatch,
    runtime: LlmRuntime,
    dispatched: AtomicBool,
}

impl PreparedLlmCall {
    /// Dispatch once through the registration captured during preparation.
    pub fn stream(&self, options: GenerateOptions) -> Result<LlmStream, LlmError> {
        if self.dispatched.load(Ordering::SeqCst) {
            return Err(LlmError::new(
                "a prepared LLM call can only be dispatched once",
                "INVALID_PREPARED_CALL",
            ));
        }
        if !call_config_equals(&options.call_config(), &self.config) {
            return Err(LlmError::new(
                "prepared LLM call config changed before adapter dispatch",
                "INVALID_PREPARED_CALL",
            ));
        }
        if self
            .dispatched
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(LlmError::new(
                "a prepared LLM call can only be dispatched once",
                "INVALID_PREPARED_CALL",
            ));
        }
        Ok(self
            .runtime
            .stream_with_registration(options, Some(self.dispatch.clone())))
    }
}

fn controls_from(config: &LlmCallConfig) -> LlmCallControls {
    LlmCallControls {
        reasoning_effort: config.reasoning_effort.clone(),
        temperature: config.temperature,
        max_tokens: config.max_tokens,
        stop: config.stop.clone(),
    }
}

impl LlmRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// Install the host-owned attachment/filesystem path facade.
    pub fn set_file_read_path_resolver(&self, resolver: Arc<dyn FileReadPathResolver>) {
        *self
            .inner
            .file_path_resolver
            .lock()
            .expect("file path resolver poisoned") = Some(resolver);
    }

    /// Subscribe to payload-free provider topology notifications.
    pub fn on_adapters_updated(&self, listener: Listener) -> RuntimeSubscription {
        let id = self.inner.next_listener_id.fetch_add(1, Ordering::SeqCst);
        self.inner
            .topology_listeners
            .write()
            .expect("topology listeners poisoned")
            .push((id, listener));
        RuntimeSubscription {
            inner: Arc::downgrade(&self.inner),
            id,
            kind: SubscriptionKind::Topology,
            disposed: AtomicBool::new(false),
        }
    }

    /// Append one `llm/stream` waterfall interceptor.
    pub fn on_stream_interceptor(
        &self,
        interceptor: Arc<dyn LlmStreamInterceptor>,
    ) -> RuntimeSubscription {
        let id = self.inner.next_listener_id.fetch_add(1, Ordering::SeqCst);
        self.inner
            .stream_interceptors
            .write()
            .expect("stream interceptors poisoned")
            .push((id, interceptor));
        RuntimeSubscription {
            inner: Arc::downgrade(&self.inner),
            id,
            kind: SubscriptionKind::StreamInterceptor,
            disposed: AtomicBool::new(false),
        }
    }

    /// Register an adapter for the given provider routes, all-or-nothing.
    pub fn register_adapter(
        &self,
        providers: &[String],
        adapter: Arc<dyn LlmAdapter>,
    ) -> Result<AdapterRegistrationHandle, LlmError> {
        if providers.is_empty() {
            return Err(LlmError::new(
                "an adapter must register at least one provider",
                "INVALID_ADAPTER",
            ));
        }
        let ownership = Arc::new(AdapterOwnership {
            owned: Mutex::new(HashSet::new()),
            released: AtomicBool::new(false),
        });
        let owned: HashSet<String> = providers.iter().cloned().collect();
        {
            let mut state = self
                .inner
                .state
                .write()
                .expect("llm runtime state poisoned");
            let registrations =
                prepare_routes(&state, providers, adapter.clone(), &HashSet::new())?;
            for registration in registrations {
                state
                    .adapters
                    .push((registration.provider.id.clone(), registration));
            }
        }
        *ownership.owned.lock().expect("adapter ownership poisoned") = owned;
        emit_adapters_updated(&self.inner);
        Ok(AdapterRegistrationHandle {
            inner: self.inner.clone(),
            ownership,
            adapter,
        })
    }

    /// Provider routes with a registered adapter, in registration order.
    pub fn list_providers(&self) -> Vec<LlmProviderInfo> {
        self.inner
            .state
            .read()
            .expect("llm runtime state poisoned")
            .adapters
            .iter()
            .map(|(_, registration)| registration.provider.clone())
            .collect()
    }

    /// Declare provider routes an adapter plugin can activate through configuration.
    pub fn register_configurable_providers(
        &self,
        entries: &[LlmConfigurableProvider],
    ) -> Result<DirectoryRegistrationHandle, LlmError> {
        if entries.is_empty() {
            return Err(LlmError::new(
                "a configurable-provider registration must declare at least one provider",
                "INVALID_DIRECTORY",
            ));
        }
        let detached = {
            let mut state = self
                .inner
                .state
                .write()
                .expect("llm runtime state poisoned");
            let detached = prepare_directory_entries(&state, entries, &[])?;
            for entry in &detached {
                state
                    .directory
                    .push((entry.provider.clone(), entry.clone()));
            }
            detached
        };
        emit_adapters_updated(&self.inner);
        Ok(DirectoryRegistrationHandle {
            inner: self.inner.clone(),
            ownership: Arc::new(DirectoryOwnership {
                held: Mutex::new(detached),
                released: AtomicBool::new(false),
            }),
        })
    }

    /// Every declared configurable provider in declaration order.
    pub fn list_configurable_providers(&self) -> Vec<LlmConfigurableProvider> {
        self.inner
            .state
            .read()
            .expect("llm runtime state poisoned")
            .directory
            .iter()
            .map(|(_, entry)| entry.clone())
            .collect()
    }

    /// Offer endpoint interrogation for one settings namespace.
    pub fn register_model_discovery(
        &self,
        settings_ns: impl Into<String>,
        discover: ModelDiscoveryFn,
    ) -> Result<DiscoveryRegistrationHandle, LlmError> {
        let settings_ns = settings_ns.into();
        if settings_ns.is_empty() {
            return Err(LlmError::new(
                "model discovery needs a non-empty settings namespace",
                "INVALID_DISCOVERY",
            ));
        }
        let mut state = self
            .inner
            .state
            .write()
            .expect("llm runtime state poisoned");
        if state.discoveries.iter().any(|(key, _)| key == &settings_ns) {
            return Err(LlmError::new(
                format!("model discovery for \"{settings_ns}\" is already registered"),
                "DUPLICATE_DISCOVERY",
            ));
        }
        state.discoveries.push((settings_ns.clone(), discover));
        drop(state);
        Ok(DiscoveryRegistrationHandle {
            inner: self.inner.clone(),
            settings_ns,
            disposed: AtomicBool::new(false),
        })
    }

    /// Interrogate one provider endpoint for the models it advertises.
    pub async fn discover_models(
        &self,
        settings_ns: &str,
        request: LlmModelDiscoveryRequest,
        signal: Option<CancellationToken>,
    ) -> Result<Vec<LlmDiscoveredModel>, LlmError> {
        let discover = self
            .inner
            .state
            .read()
            .expect("llm runtime state poisoned")
            .discoveries
            .iter()
            .find(|(key, _)| key == settings_ns)
            .map(|(_, discover)| discover.clone())
            .ok_or_else(|| {
                LlmError::new(
                    format!("no model discovery is registered for \"{settings_ns}\""),
                    "NO_DISCOVERY",
                )
            })?;
        if request.provider.as_deref().unwrap_or("").is_empty()
            && request.base_url.as_deref().unwrap_or("").is_empty()
        {
            return Err(LlmError::new(
                "model discovery needs a provider route or a baseURL",
                "INVALID_DISCOVERY",
            ));
        }
        let discovered = discover(request, signal).await?;
        let mut seen = HashSet::new();
        let mut models = Vec::new();
        for model in discovered {
            if model.id.is_empty() || !seen.insert(model.id.clone()) {
                continue;
            }
            models.push(model);
        }
        Ok(models)
    }

    /// Remote adapter for one draft provider interrogation.
    pub async fn remote_discover_models(
        &self,
        settings_ns: &str,
        request: LlmModelDiscoveryRequest,
        signal: CancellationToken,
    ) -> Result<Vec<LlmDiscoveredModel>, RemoteError> {
        self.discover_models(settings_ns, request.clone(), Some(signal))
            .await
            .map_err(|error| RemoteError {
                code: "llm/model-discovery-rejected",
                message: error.failure.message.clone(),
                settings_ns: settings_ns.to_owned(),
                base_url: request.base_url,
            })
    }

    /// Retry policy captured when one provider route was registered.
    pub fn provider_retry_policy(&self, provider: &str) -> Result<ResolvedRetryPolicy, LlmError> {
        Ok(self.inner.adapter_registration(provider)?.retry_policy)
    }

    /// Exact provider-side image pricing, degrading to `None` for unknown routes.
    pub fn image_request_pricing(
        &self,
        provider: &str,
        model: &str,
    ) -> Option<Arc<dyn LlmImageRequestPricing>> {
        self.inner
            .state
            .read()
            .expect("llm runtime state poisoned")
            .adapters
            .iter()
            .find(|(id, _)| id == provider)
            .and_then(|(_, registration)| {
                registration.adapter.image_request_pricing(provider, model)
            })
    }

    /// Exact image projection target for one registered model route.
    pub fn image_request_target(
        &self,
        provider: &str,
        model: &str,
        image: &ImageAttachmentRef,
    ) -> Result<ImageRequestTarget, LlmError> {
        Ok(self
            .inner
            .adapter_registration(provider)?
            .adapter
            .image_request_target(provider, model, image))
    }

    /// Exact text one durable file occurrence contributes to provider requests.
    pub fn file_request_text(&self, reference: &FileAttachmentRef) -> String {
        file_handle_text(reference, self.file_read_path(reference).as_deref())
    }

    fn file_read_path(&self, reference: &FileAttachmentRef) -> Option<String> {
        self.inner
            .file_path_resolver
            .lock()
            .expect("file path resolver poisoned")
            .as_ref()
            .and_then(|resolver| resolver.file_read_path(reference))
    }

    /// Discover models advertised by one registered provider.
    pub async fn list_models(&self, provider: &str) -> Result<Vec<LlmModelInfo>, LlmError> {
        let registration = self.inner.adapter_registration(provider)?;
        let models = registration.adapter.list_models(provider).await?;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for model in models {
            if model.provider != provider
                || model.id.is_empty()
                || model.name.is_empty()
                || !seen.insert(model.id.clone())
            {
                return Err(LlmError::new(
                    format!(
                        "adapter returned invalid or duplicate model metadata for provider \"{provider}\""
                    ),
                    "INVALID_CATALOG",
                ));
            }
            out.push(model);
        }
        Ok(out)
    }

    /// Resolve and validate all metadata from the adapter owning one exact route.
    pub async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
        signal: Option<CancellationToken>,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        let registration = self.inner.adapter_registration(provider)?;
        self.resolve_model_info_for(registration, model, signal)
            .await
    }

    async fn resolve_model_info_for(
        &self,
        registration: AdapterRegistrationEntry,
        model: &str,
        signal: Option<CancellationToken>,
    ) -> Result<LlmResolvedModelInfo, LlmError> {
        let resolved = registration
            .adapter
            .resolve_model(&registration.provider.id, model, signal)
            .await?;
        validate_model_info(&registration.provider.id, model, &resolved)?;
        Ok(LlmResolvedModelInfo {
            badge: None,
            input_modalities: detached_modalities(&resolved.input_modalities),
            ..resolved
        })
    }

    /// Validate one call config against exact model capabilities and materialize defaults.
    pub async fn resolve_call_config(
        &self,
        config: LlmCallConfig,
        signal: Option<CancellationToken>,
    ) -> Result<LlmCallConfig, LlmError> {
        let registration = self.inner.adapter_registration(&config.provider)?;
        let info = self
            .resolve_model_info_for(registration, &config.model, signal)
            .await?;
        Ok(resolve_call_with_info(config, info)?.config)
    }

    /// Resolve one call under its current adapter registration.
    pub async fn prepare_call(
        &self,
        config: LlmCallConfig,
        signal: Option<CancellationToken>,
    ) -> Result<PreparedLlmCall, LlmError> {
        self.prepare_call_with(config, signal, None::<fn(&LlmCallControls, &LlmResolvedModelInfo) -> Result<LlmCallControls, LlmError>>)
            .await
    }

    /// Resolve one call with synchronous control composition before defaults.
    pub async fn prepare_call_with<F>(
        &self,
        config: LlmCallConfig,
        signal: Option<CancellationToken>,
        configure: Option<F>,
    ) -> Result<PreparedLlmCall, LlmError>
    where
        F: FnOnce(&LlmCallControls, &LlmResolvedModelInfo) -> Result<LlmCallControls, LlmError>,
    {
        throw_if_aborted(&signal)?;
        let provider = config.provider.clone();
        let model = config.model.clone();
        let registration = self.inner.adapter_registration(&provider)?;
        let adapter_call = registration
            .adapter
            .clone()
            .prepare_call(provider.clone(), model.clone(), signal.clone())
            .await?;
        throw_if_aborted(&signal)?;
        validate_model_info(&provider, &model, &adapter_call.model)?;
        let model_info = adapter_call.model;
        let controls = controls_from(&config);
        let proposed_controls = match configure {
            Some(configure) => configure(&controls, &model_info)?,
            None => controls,
        };
        throw_if_aborted(&signal)?;
        let proposed = LlmCallConfig {
            provider: provider.clone(),
            model: model.clone(),
            reasoning_effort: proposed_controls.reasoning_effort,
            temperature: proposed_controls.temperature,
            max_tokens: proposed_controls.max_tokens,
            stop: proposed_controls.stop,
        };
        let resolved = resolve_call_with_info(proposed.clone(), model_info.clone())?;
        let adapter_defaults = LlmCallConfigAdapterDefaults {
            reasoning_effort: (proposed.reasoning_effort.is_none()
                && resolved.config.reasoning_effort.is_some())
            .then_some(true),
            max_tokens: (proposed.max_tokens.is_none() && resolved.config.max_tokens.is_some())
                .then_some(true),
        };
        Ok(PreparedLlmCall {
            config: resolved.config.clone(),
            retry_policy: registration.retry_policy.clone(),
            context: resolved.context,
            input_modalities: model_info.input_modalities.clone(),
            system_prompt_update: model_info.system_prompt_update,
            tool_update: model_info.tool_update,
            adapter_defaults,
            dispatch: PreparedDispatch {
                registration,
                config: resolved.config,
                model_info,
                dispatch: adapter_call.dispatch,
            },
            runtime: self.clone(),
            dispatched: AtomicBool::new(false),
        })
    }

    /// Strip replay state whose historical route is owned by another adapter instance.
    fn for_adapter(
        &self,
        options: &GenerateOptions,
        adapter: &Arc<dyn LlmAdapter>,
    ) -> GenerateOptions {
        let mut changed = false;
        let messages: Vec<RequestMessage> = options
            .messages
            .iter()
            .map(|message| {
                let Some(Message::Assistant {
                    id,
                    content,
                    source,
                }) = message.message()
                else {
                    return message.clone();
                };
                let MessageSource::Model {
                    provider,
                    model,
                    replay_state: Some(_),
                    ..
                } = source
                else {
                    return message.clone();
                };
                let same_adapter = self
                    .inner
                    .state
                    .read()
                    .expect("llm runtime state poisoned")
                    .adapters
                    .iter()
                    .find(|(route, _)| route == provider)
                    .is_some_and(|(_, registration)| Arc::ptr_eq(&registration.adapter, adapter));
                if same_adapter {
                    return message.clone();
                }
                changed = true;
                let stripped_source = MessageSource::Model {
                    provider: provider.clone(),
                    model: model.clone(),
                    replay_state: None,
                    extra: Default::default(),
                };
                RequestMessage::Message(Message::Assistant {
                    id: id.clone(),
                    content: content.clone(),
                    source: stripped_source,
                })
            })
            .collect();
        if !changed {
            options.clone()
        } else {
            GenerateOptions {
                messages,
                ..options.clone()
            }
        }
    }

    /// Stream one model call as raw chunks through the `llm/stream` waterfall.
    pub fn stream(&self, options: GenerateOptions) -> LlmStream {
        self.stream_with_registration(options, None)
    }

    fn stream_with_registration(
        &self,
        options: GenerateOptions,
        prepared: Option<PreparedDispatch>,
    ) -> LlmStream {
        let interceptors: Vec<_> = self
            .inner
            .stream_interceptors
            .read()
            .expect("stream interceptors poisoned")
            .iter()
            .map(|(_, interceptor)| interceptor.clone())
            .collect();
        let runtime = self.clone();
        let fallback_options = options.clone();
        let mut next: StreamNext =
            Box::new(move || runtime.adapter_stream(fallback_options, prepared));
        for interceptor in interceptors.into_iter().rev() {
            let previous = next;
            let listener_options = options.clone();
            next = Box::new(move || interceptor.intercept(listener_options, previous));
        }
        next()
    }

    fn adapter_stream(
        &self,
        options: GenerateOptions,
        prepared: Option<PreparedDispatch>,
    ) -> LlmStream {
        let runtime = self.clone();
        Box::pin(stream! {
            let setup: Result<(AdapterRegistrationEntry, LlmResolvedModelInfo, LlmCallConfig, DispatchFn), LlmError> = async {
                let registration = match &prepared {
                    Some(prepared) => prepared.registration.clone(),
                    None => runtime.inner.adapter_registration(&options.provider)?,
                };
                let adapter = registration.adapter.clone();
                let (model_info, resolved_config, dispatch) = match &prepared {
                    None => {
                        let adapter_call = match AssertUnwindSafe(adapter.clone().prepare_call(
                            options.provider.clone(),
                            options.model.clone(),
                            options.signal.clone(),
                        )).catch_unwind().await {
                            Ok(adapter_call) => adapter_call?,
                            Err(panic) => return Err(panic_failure(panic)),
                        };
                        validate_model_info(&options.provider, &options.model, &adapter_call.model)?;
                        let resolved = resolve_call_with_info(options.call_config(), adapter_call.model.clone())?;
                        (adapter_call.model, resolved.config, adapter_call.dispatch)
                    }
                    Some(prepared) => (
                        prepared.model_info.clone(),
                        prepared.config.clone(),
                        prepared.dispatch.clone(),
                    ),
                };
                if prepared.is_some() && !call_config_equals(&options.call_config(), &resolved_config) {
                    return Err(LlmError::new(
                        "prepared LLM call config changed before adapter dispatch",
                        "INVALID_PREPARED_CALL",
                    ));
                }
                Ok((registration, model_info, resolved_config, dispatch))
            }.await;

            let (registration, model_info, resolved_config, dispatch) = match setup {
                Ok(parts) => parts,
                Err(error) => {
                    yield Ok(adapter_failure_chunk(&error, &options.signal));
                    return;
                }
            };

            let mut resolved_options = if call_config_equals(&options.call_config(), &resolved_config) {
                options.clone()
            } else {
                GenerateOptions {
                    reasoning_effort: resolved_config.reasoning_effort.clone(),
                    temperature: resolved_config.temperature,
                    max_tokens: resolved_config.max_tokens,
                    stop: resolved_config.stop.clone(),
                    ..options.clone()
                }
            };

            let mut projected_messages: Vec<RequestMessage> = resolved_options.messages.clone();
            if projected_messages.iter().any(|message| content_has_file(message.content())) {
                projected_messages = project_files_to_text(&projected_messages, |reference| {
                    runtime.file_read_path(reference)
                });
            }
            if model_info.input_modalities.as_ref().is_some_and(|modalities| !modalities.contains(&ModelModality::Image))
                && projected_messages.iter().any(|message| content_has_image(message.content()))
            {
                projected_messages = project_images_for_text_model(&projected_messages);
            }
            let projected_tools = project_tool_updates(
                &projected_messages,
                resolved_options.tools.as_deref(),
                model_info.tool_update,
                resolved_options.tool_history.as_ref(),
            );
            projected_messages = projected_tools.messages;
            if projected_messages != resolved_options.messages || projected_tools.tools != resolved_options.tools {
                resolved_options.messages = projected_messages;
                resolved_options.tools = projected_tools.tools;
            }

            let adapter = registration.adapter.clone();
            let dispatch_options = runtime.for_adapter(&resolved_options, &adapter);
            let mut provider_stream = match catch_unwind(AssertUnwindSafe(|| dispatch(dispatch_options))) {
                Ok(stream) => stream,
                Err(panic) => {
                    yield Ok(adapter_failure_chunk(&panic_failure(panic), &options.signal));
                    return;
                }
            };
            use futures::StreamExt;
            loop {
                let item = match AssertUnwindSafe(provider_stream.next()).catch_unwind().await {
                    Ok(Some(item)) => item,
                    Ok(None) => break,
                    Err(panic) => {
                        yield Ok(adapter_failure_chunk(&panic_failure(panic), &options.signal));
                        return;
                    }
                };
                match item {
                    Ok(chunk) => yield Ok(chunk),
                    Err(error) => {
                        yield Ok(adapter_failure_chunk(&error, &options.signal));
                        return;
                    }
                }
            }
        })
    }
}

/// Convert one adapter throw into the stream protocol's terminal outcome.
pub fn adapter_failure_chunk(error: &LlmError, signal: &Option<CancellationToken>) -> StreamChunk {
    let failure = error.failure.clone();
    StreamChunk::Finish {
        reason: if signal.as_ref().is_some_and(CancellationToken::is_cancelled)
            || failure.code == "ABORTED"
        {
            FinishReason::Aborted { failure }
        } else {
            FinishReason::Error { failure }
        },
        replay_state: None,
    }
}

/// Canonical service key for the production LLM runtime. This is the native
/// counterpart of the oracle's `@deepseek-ai/dsh-llm` service contribution.
pub const LLM_RUNTIME_SERVICE_KEY: &str = "llm";

/// Cordis plugin that publishes the canonical `LlmRuntime` ownership plane.
/// Provider plugins consume this service and register adapters against it; the
/// runtime itself remains the sole owner of adapter routes, model resolution,
/// stream projection, and terminal stream-error normalization.
#[derive(Clone)]
pub struct LlmServicePlugin {
    runtime: LlmRuntime,
}

impl LlmServicePlugin {
    pub fn new(runtime: LlmRuntime) -> Self {
        Self { runtime }
    }

    pub fn runtime(&self) -> LlmRuntime {
        self.runtime.clone()
    }
}

#[async_trait]
impl dsh_cordis::Plugin for LlmServicePlugin {
    fn name(&self) -> &'static str {
        "llm"
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
        ctx.provide(LLM_RUNTIME_SERVICE_KEY, Arc::new(self.runtime.clone()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    struct TestAdapter;

    #[async_trait]
    impl LlmAdapter for TestAdapter {
        fn stream(&self, _options: GenerateOptions) -> LlmStream {
            Box::pin(futures::stream::iter(vec![Ok(StreamChunk::Finish {
                reason: FinishReason::Stop,
                replay_state: None,
            })]))
        }
    }

    fn options() -> GenerateOptions {
        GenerateOptions {
            provider: "test".into(),
            model: "model".into(),
            reasoning_effort: None,
            messages: Vec::new(),
            system: None,
            tools: None,
            tool_history: None,
            temperature: None,
            max_tokens: None,
            stop: None,
            signal: None,
            session_id: None,
            purpose: None,
        }
    }

    #[tokio::test]
    async fn routes_streams_and_rejects_duplicates() {
        let runtime = LlmRuntime::new();
        let handle = runtime
            .register_adapter(&["test".to_owned()], Arc::new(TestAdapter))
            .unwrap();
        assert_eq!(runtime.list_providers()[0].id, "test");
        assert!(
            runtime
                .register_adapter(&["test".to_owned()], Arc::new(TestAdapter))
                .is_err()
        );
        let chunks: Vec<_> = runtime.stream(options()).collect().await;
        assert_eq!(chunks.len(), 1);
        drop(handle);
        assert!(runtime.list_providers().is_empty());
    }

    #[tokio::test]
    async fn prepared_calls_are_one_shot_and_validate_drift() {
        let runtime = LlmRuntime::new();
        let _handle = runtime
            .register_adapter(&["test".to_owned()], Arc::new(TestAdapter))
            .unwrap();
        let prepared = runtime
            .prepare_call(
                LlmCallConfig {
                    provider: "test".into(),
                    model: "model".into(),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        let stream = prepared.stream(options()).unwrap();
        drop(stream);
        assert!(prepared.stream(options()).is_err());
    }

    #[tokio::test]
    async fn adapter_errors_become_terminal_finish_chunks() {
        struct Failing;
        #[async_trait]
        impl LlmAdapter for Failing {
            async fn resolve_model(
                &self,
                _provider: &str,
                _model: &str,
                _signal: Option<CancellationToken>,
            ) -> Result<LlmResolvedModelInfo, LlmError> {
                Err(LlmError::new("stopped", "TRANSPORT"))
            }
            fn stream(&self, _options: GenerateOptions) -> LlmStream {
                Box::pin(futures::stream::empty())
            }
        }
        let runtime = LlmRuntime::new();
        let _handle = runtime
            .register_adapter(&["test".to_owned()], Arc::new(Failing))
            .unwrap();
        let chunks: Vec<_> = runtime.stream(options()).collect().await;
        let [Ok(StreamChunk::Finish { reason, .. })] = chunks.as_slice() else {
            panic!("expected one terminal finish chunk: {chunks:?}");
        };
        assert!(matches!(reason, FinishReason::Error { .. }));
    }

    fn configurable(provider: &str) -> LlmConfigurableProvider {
        LlmConfigurableProvider {
            provider: provider.into(),
            display_name: provider.into(),
            settings_ns: format!("{provider}.settings"),
            settings_path: vec![provider.into()],
            declared: None,
            default_base_url: None,
            base_url_env: None,
            native_auth: None,
            error: None,
        }
    }

    #[test]
    fn configurable_directory_replaces_atomically_and_emits_at_commits() {
        let runtime = LlmRuntime::new();
        let events = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let events_clone = events.clone();
        let _subscription = runtime.on_adapters_updated(Arc::new(move || {
            events_clone.fetch_add(1, Ordering::SeqCst);
        }));
        let handle = runtime
            .register_configurable_providers(&[configurable("one")])
            .unwrap();
        assert_eq!(events.load(Ordering::SeqCst), 1);
        assert_eq!(runtime.list_configurable_providers()[0].provider, "one");
        assert!(
            runtime
                .register_configurable_providers(&[configurable("one")])
                .is_err()
        );

        let mut invalid = configurable("bad");
        invalid.settings_path.push(String::new());
        assert!(handle.replace(&[invalid]).is_err());
        assert_eq!(runtime.list_configurable_providers()[0].provider, "one");
        assert_eq!(events.load(Ordering::SeqCst), 1);

        handle.replace(&[configurable("two")]).unwrap();
        assert_eq!(events.load(Ordering::SeqCst), 2);
        assert_eq!(runtime.list_configurable_providers()[0].provider, "two");
        handle.replace(&[]).unwrap();
        assert!(runtime.list_configurable_providers().is_empty());
        assert_eq!(events.load(Ordering::SeqCst), 3);
        handle.replace(&[configurable("three")]).unwrap();
        drop(handle);
        assert!(runtime.list_configurable_providers().is_empty());
        assert_eq!(events.load(Ordering::SeqCst), 5);
    }

    #[tokio::test]
    async fn model_discovery_validates_requests_and_deduplicates_endpoint_order() {
        let runtime = LlmRuntime::new();
        let discover: ModelDiscoveryFn = Arc::new(|_request, _signal| {
            Box::pin(async move {
                Ok(vec![
                    LlmDiscoveredModel {
                        id: "first".into(),
                        name: None,
                        context_window: None,
                        max_tokens: None,
                        input_modalities: None,
                    },
                    LlmDiscoveredModel {
                        id: "first".into(),
                        name: Some("duplicate".into()),
                        context_window: None,
                        max_tokens: None,
                        input_modalities: None,
                    },
                    LlmDiscoveredModel {
                        id: String::new(),
                        name: None,
                        context_window: None,
                        max_tokens: None,
                        input_modalities: None,
                    },
                    LlmDiscoveredModel {
                        id: "second".into(),
                        name: None,
                        context_window: None,
                        max_tokens: None,
                        input_modalities: None,
                    },
                ])
            })
        });
        let handle = runtime.register_model_discovery("demo", discover).unwrap();
        let empty = runtime
            .discover_models("demo", LlmModelDiscoveryRequest::default(), None)
            .await
            .unwrap_err();
        assert_eq!(
            empty.message(),
            "model discovery needs a provider route or a baseURL"
        );
        let models = runtime
            .discover_models(
                "demo",
                LlmModelDiscoveryRequest {
                    provider: Some("draft".into()),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["first", "second"]);
        drop(handle);
        assert!(
            runtime
                .discover_models(
                    "demo",
                    LlmModelDiscoveryRequest {
                        provider: Some("draft".into()),
                        ..Default::default()
                    },
                    None,
                )
                .await
                .is_err()
        );
    }

    struct MetadataAdapter;

    fn metadata() -> LlmResolvedModelInfo {
        LlmResolvedModelInfo {
            provider: "test".into(),
            id: "model".into(),
            name: "Model".into(),
            description: Some(String::new()),
            input_modalities: Some(vec![ModelModality::Text, ModelModality::Image]),
            badge: Some(LlmModelBadge {
                text: LocalizedText::Literal("catalog only".into()),
                tone: LlmModelBadgeTone::Info,
            }),
            context: Some(LlmModelContext {
                context_window: 4096.0,
            }),
            default_max_tokens: Some(333.0),
            reasoning: Some(LlmModelReasoningInfo {
                efforts: vec![
                    LlmReasoningEffortInfo {
                        id: "low".into(),
                        name: "Low".into(),
                        description: None,
                    },
                    LlmReasoningEffortInfo {
                        id: "high".into(),
                        name: "High".into(),
                        description: None,
                    },
                ],
                default_effort: Some("low".into()),
            }),
            system_prompt_update: Some(SystemPromptUpdate::InHistory),
            tool_update: Some(ToolUpdate::AdditionOnly),
        }
    }

    #[async_trait]
    impl LlmAdapter for MetadataAdapter {
        async fn resolve_model(
            &self,
            provider: &str,
            model: &str,
            _signal: Option<CancellationToken>,
        ) -> Result<LlmResolvedModelInfo, LlmError> {
            assert_eq!((provider, model), ("test", "model"));
            Ok(metadata())
        }
        fn stream(&self, _options: GenerateOptions) -> LlmStream {
            Box::pin(futures::stream::empty())
        }
    }

    #[tokio::test]
    async fn exact_model_resolution_materializes_defaults_and_omits_catalog_badge() {
        let runtime = LlmRuntime::new();
        let _handle = runtime
            .register_adapter(&["test".to_owned()], Arc::new(MetadataAdapter))
            .unwrap();
        let info = runtime
            .resolve_model_info("test", "model", None)
            .await
            .unwrap();
        assert!(info.badge.is_none());
        assert_eq!(info.input_modalities.as_ref().unwrap().len(), 2);
        let prepared = runtime
            .prepare_call(
                LlmCallConfig {
                    provider: "test".into(),
                    model: "model".into(),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(prepared.config.max_tokens, Some(333.0));
        assert_eq!(prepared.config.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(prepared.adapter_defaults.max_tokens, Some(true));
        assert_eq!(prepared.adapter_defaults.reasoning_effort, Some(true));

        let mut drift = LlmCallConfig {
            provider: "test".into(),
            model: "model".into(),
            reasoning_effort: Some("unsupported".into()),
            ..Default::default()
        };
        let error = runtime
            .resolve_call_config(drift.clone(), None)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "UNSUPPORTED_REASONING_EFFORT");
        drift.reasoning_effort = Some("high".into());
        assert_eq!(
            runtime
                .resolve_call_config(drift, None)
                .await
                .unwrap()
                .reasoning_effort
                .as_deref(),
            Some("high")
        );
    }

    #[tokio::test]
    async fn foreign_history_replay_state_and_extensions_are_stripped_before_dispatch() {
        struct Capture(std::sync::Mutex<Option<GenerateOptions>>);
        #[async_trait]
        impl LlmAdapter for Capture {
            fn stream(&self, options: GenerateOptions) -> LlmStream {
                *self.0.lock().unwrap() = Some(options);
                Box::pin(futures::stream::empty())
            }
        }
        let capture = Arc::new(Capture(std::sync::Mutex::new(None)));
        let runtime = LlmRuntime::new();
        let _handle = runtime
            .register_adapter(&["test".to_owned()], capture.clone())
            .unwrap();
        let mut extra = serde_json::Map::new();
        extra.insert("producerField".into(), serde_json::json!(1));
        let history = Message::Assistant {
            id: "m1".into(),
            content: Vec::new(),
            source: MessageSource::Model {
                provider: "foreign".into(),
                model: "old-model".into(),
                replay_state: Some(serde_json::json!({"opaque": true})),
                extra,
            },
        };
        let mut request = options();
        request.messages = vec![RequestMessage::Message(history)];
        let _: Vec<_> = runtime.stream(request).collect().await;
        let dispatched = capture.0.lock().unwrap().clone().unwrap();
        let Some(RequestMessage::Message(Message::Assistant { source, .. })) =
            dispatched.messages.first()
        else {
            panic!("assistant history missing");
        };
        assert!(source.replay_state().is_none());
        let wire = serde_json::to_value(source).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({"kind":"model","provider":"foreign","model":"old-model"})
        );
    }

    #[tokio::test]
    async fn waterfall_interceptor_can_short_circuit_adapter_dispatch() {
        struct Counting(std::sync::atomic::AtomicUsize);
        #[async_trait]
        impl LlmAdapter for Counting {
            fn stream(&self, _options: GenerateOptions) -> LlmStream {
                self.0.fetch_add(1, Ordering::SeqCst);
                Box::pin(futures::stream::empty())
            }
        }
        struct Replacement;
        impl LlmStreamInterceptor for Replacement {
            fn intercept(&self, _options: GenerateOptions, next: StreamNext) -> LlmStream {
                drop(next);
                Box::pin(futures::stream::iter(vec![Ok(StreamChunk::Finish {
                    reason: FinishReason::MaxTokens,
                    replay_state: None,
                })]))
            }
        }
        let counting = Arc::new(Counting(std::sync::atomic::AtomicUsize::new(0)));
        let runtime = LlmRuntime::new();
        let _handle = runtime
            .register_adapter(&["test".to_owned()], counting.clone())
            .unwrap();
        let _subscription = runtime.on_stream_interceptor(Arc::new(Replacement));
        let chunks: Vec<_> = runtime.stream(options()).collect().await;
        assert_eq!(counting.0.load(Ordering::SeqCst), 0);
        assert!(matches!(
            chunks.as_slice(),
            [Ok(StreamChunk::Finish {
                reason: FinishReason::MaxTokens,
                ..
            })]
        ));
    }
}
