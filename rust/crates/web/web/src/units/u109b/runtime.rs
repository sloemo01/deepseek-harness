//! The web access service (`ctx.web` in the TypeScript oracle): registries and
//! provider-selecting execution for search and fetch. Duplicate ids are
//! rejected. At execution time, a configured provider must exist and be usable;
//! without one, exactly one usable provider is required, except that a search
//! prefers the usable DeepSeek provider assigned to the route of the model
//! request it serves, so selection never depends on registration order.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, RwLock, Weak};

use dsh_prelude::tracing;

use super::{
    CancellationToken, FetchProvider, FetchResult, ProviderInfo, ProviderList, SearchProvider,
    SearchRequest, SearchResult, WebError,
};

/** Provider routes of the DeepSeek API-key and account models. */
const DEEPSEEK_MODEL_ROUTES: [&str; 2] = ["deepseek-official", "deepseek-account"];

/**
 * Search provider preferred for a model request on a DeepSeek model route while none is
 * configured: DeepSeek Messages search, which DeepSeek serves without a per-search charge.
 */
pub const DEEPSEEK_ROUTE_SEARCH_PROVIDER: &str = "deepseek-official";

/** Search provider preferred on every other route and outside a model request while none is configured. */
pub const OTHER_ROUTE_SEARCH_PROVIDER: &str = "deepseek-search-api";

/**
 * A volatile configuration value, read at each operation so a settings change
 * applies to the next search or fetch without remounting the service. Mirrors
 * schemastery's `z.string().volatile()`.
 */
#[derive(Clone, Default)]
pub struct Volatile {
    value: Arc<RwLock<Option<String>>>,
}

impl Volatile {
    pub fn new(value: Option<String>) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
        }
    }

    pub fn get(&self) -> Option<String> {
        self.value.read().expect("volatile poisoned").clone()
    }

    pub fn set(&self, value: Option<String>) {
        *self.value.write().expect("volatile poisoned") = value;
    }
}

/**
 * Config for the web seam. `search_provider` / `fetch_provider` pin which provider
 * wins for each capability; both are optional (a single registered usable
 * provider auto-selects). Each operation reads the current value. Operational
 * overrides such as environment variables feed these same fields rather than
 * introduce a hidden priority chain: `$DSH_WEB_SEARCH_PROVIDER` /
 * `$DSH_WEB_FETCH_PROVIDER` are equivalent to `search_provider` / `fetch_provider`.
 */
#[derive(Clone, Default)]
pub struct WebRuntimeConfig {
    /** Explicit search provider id. */
    pub search_provider: Volatile,
    /** Explicit fetch provider id. */
    pub fetch_provider: Volatile,
}

type SearchProviders = Vec<(String, Arc<dyn SearchProvider>)>;
type FetchProviders = Vec<(String, Arc<dyn FetchProvider>)>;
type Listeners = Vec<(u64, Arc<dyn Fn() + Send + Sync>)>;

struct RegistryState {
    search_providers: SearchProviders,
    fetch_providers: FetchProviders,
    listeners: Listeners,
    next_listener_id: u64,
}

impl RegistryState {
    fn new() -> Self {
        Self {
            search_providers: Vec::new(),
            fetch_providers: Vec::new(),
            listeners: Vec::new(),
            next_listener_id: 0,
        }
    }
}

/** Which capability registry a registration belongs to. */
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Capability {
    Search,
    Fetch,
}

/**
 * The disposer of one provider registration. Unregisters the provider when
 * `dispose()` is called or the guard is dropped — the fiber-scoped disposal of
 * the TypeScript oracle maps to guard lifetime in Rust. Disposal emits
 * `web/providers-changed`; a double dispose is a no-op.
 */
pub struct ProviderRegistration {
    state: Weak<Mutex<RegistryState>>,
    capability: Capability,
    id: String,
    active: Mutex<bool>,
}

impl ProviderRegistration {
    pub fn dispose(&self) {
        let already = {
            let mut active = self.active.lock().expect("registration poisoned");
            if !*active {
                true
            } else {
                *active = false;
                false
            }
        };
        if already {
            return;
        }
        if let Some(state) = self.state.upgrade() {
            let removed = {
                let mut state = state.lock().expect("registry poisoned");
                remove_provider(&mut state, self.capability, &self.id)
            };
            if removed {
                emit_providers_changed(&state);
            }
        }
    }
}

impl Drop for ProviderRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn remove_provider(state: &mut RegistryState, capability: Capability, id: &str) -> bool {
    fn remove<P: ?Sized>(store: &mut Vec<(String, Arc<P>)>, id: &str) -> bool {
        let before = store.len();
        store.retain(|(existing, _)| existing != id);
        store.len() != before
    }

    match capability {
        Capability::Search => remove(&mut state.search_providers, id),
        Capability::Fetch => remove(&mut state.fetch_providers, id),
    }
}

fn has_provider(state: &RegistryState, capability: Capability, id: &str) -> bool {
    fn has<P: ?Sized>(store: &[(String, Arc<P>)], id: &str) -> bool {
        store.iter().any(|(existing, _)| existing == id)
    }

    match capability {
        Capability::Search => has(&state.search_providers, id),
        Capability::Fetch => has(&state.fetch_providers, id),
    }
}

/// Emits `web/providers-changed`, containing each listener's failure so none vetoes the mutation.
fn emit_providers_changed(state: &Arc<Mutex<RegistryState>>) {
    let listeners: Vec<Arc<dyn Fn() + Send + Sync>> = {
        let state = state.lock().expect("registry poisoned");
        state.listeners.iter().map(|(_, f)| Arc::clone(f)).collect()
    };
    for listener in listeners {
        if catch_unwind(AssertUnwindSafe(|| listener())).is_err() {
            tracing::warn!("web: a web/providers-changed listener failed");
        }
    }
}

/// Resolves the selected provider or returns the matching [`WebError`].
fn resolve_provider<P>(
    providers: &[(String, Arc<P>)],
    configured_id: Option<&str>,
    preferred_id: Option<&str>,
) -> Result<Arc<P>, WebError>
where
    P: ?Sized + ResolvableProvider,
{
    if let Some(configured_id) = configured_id {
        let provider = providers
            .iter()
            .find(|(id, _)| id == configured_id)
            .map(|(_, provider)| Arc::clone(provider));
        let Some(provider) = provider else {
            return Err(WebError::new(
                "WEB_PROVIDER_CONFIGURED_MISSING",
                format!("configured web provider \"{configured_id}\" is not registered"),
            ));
        };
        if !provider.available() {
            return Err(WebError::new(
                "WEB_PROVIDER_CONFIGURED_UNAVAILABLE",
                format!(
                    "configured web provider \"{configured_id}\" is registered but unavailable"
                ),
            ));
        }
        return Ok(provider);
    }
    let usable: Vec<&Arc<P>> = providers
        .iter()
        .map(|(_, provider)| provider)
        .filter(|provider| provider.available())
        .collect();
    if let Some(preferred_id) = preferred_id
        && let Some(preferred) = usable.iter().find(|provider| provider.id() == preferred_id)
    {
        return Ok(Arc::clone(*preferred));
    }
    let Some(single) = usable.first() else {
        return Err(WebError::new(
            "WEB_PROVIDER_UNAVAILABLE",
            "no usable web provider is registered",
        ));
    };
    if usable.len() > 1 {
        let ids = usable
            .iter()
            .map(|provider| provider.id().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(WebError::new(
            "WEB_PROVIDER_AMBIGUOUS",
            format!(
                "multiple usable web providers are registered ({ids}); configure one explicitly"
            ),
        ));
    }
    Ok(Arc::clone(*single))
}

trait ResolvableProvider {
    fn id(&self) -> &str;
    fn available(&self) -> bool;
}

impl ResolvableProvider for dyn SearchProvider {
    fn id(&self) -> &str {
        SearchProvider::id(self)
    }

    fn available(&self) -> bool {
        SearchProvider::available(self)
    }
}

impl ResolvableProvider for dyn FetchProvider {
    fn id(&self) -> &str {
        FetchProvider::id(self)
    }

    fn available(&self) -> bool {
        FetchProvider::available(self)
    }
}

/**
 * The web access service, exposed to clients as the `web` remote namespace.
 *
 * Selection semantics (resolved at execution time, never order-dependent):
 * - A configured id that is registered and `available()` → that provider.
 * - A configured id not registered → `WEB_PROVIDER_CONFIGURED_MISSING`.
 * - A configured id registered but unavailable → `WEB_PROVIDER_CONFIGURED_UNAVAILABLE`.
 * - No search id configured, and the provider assigned to the route of the model request
 *   the search serves is usable → that provider: `deepseek-official` (Messages search) on the
 *   `deepseek-official` and `deepseek-account` routes, `deepseek-search-api` on every other
 *   route and outside a model request.
 * - No id configured, exactly one registered usable provider → that provider.
 * - No id configured, multiple usable providers → `WEB_PROVIDER_AMBIGUOUS`.
 * - No id configured, no usable provider → `WEB_PROVIDER_UNAVAILABLE`.
 */
pub struct WebRuntime {
    state: Arc<Mutex<RegistryState>>,
    config: WebRuntimeConfig,
    search_provider_env: Option<String>,
    fetch_provider_env: Option<String>,
}

impl WebRuntime {
    /**
     * Creates the runtime, capturing `DSH_WEB_SEARCH_PROVIDER` /
     * `DSH_WEB_FETCH_PROVIDER` once, as the oracle constructor captures them.
     */
    pub fn new(config: WebRuntimeConfig) -> Self {
        Self {
            state: Arc::new(Mutex::new(RegistryState::new())),
            config,
            search_provider_env: std::env::var("DSH_WEB_SEARCH_PROVIDER").ok(),
            fetch_provider_env: std::env::var("DSH_WEB_FETCH_PROVIDER").ok(),
        }
    }

    /**
     * Register a search provider. `list_providers()` lists it until the registration
     * is disposed, which happens with the returned guard; registration and disposal
     * each emit `web/providers-changed`.
     *
     * # Errors
     * [`WebError`] `WEB_DUPLICATE_PROVIDER` if its id is already registered for search.
     */
    pub fn register_search_provider(
        &self,
        provider: Arc<dyn SearchProvider>,
    ) -> Result<ProviderRegistration, WebError> {
        self.register_provider(
            Capability::Search,
            provider.id().to_string(),
            |state, id| {
                state.search_providers.push((id, provider));
            },
        )
    }

    /**
     * Register a fetch provider, with the listing, disposal, and event behavior of
     * [`WebRuntime::register_search_provider`].
     *
     * # Errors
     * [`WebError`] `WEB_DUPLICATE_PROVIDER` if its id is already registered for fetch.
     */
    pub fn register_fetch_provider(
        &self,
        provider: Arc<dyn FetchProvider>,
    ) -> Result<ProviderRegistration, WebError> {
        self.register_provider(Capability::Fetch, provider.id().to_string(), |state, id| {
            state.fetch_providers.push((id, provider));
        })
    }

    fn register_provider(
        &self,
        capability: Capability,
        id: String,
        insert: impl FnOnce(&mut RegistryState, String),
    ) -> Result<ProviderRegistration, WebError> {
        {
            let mut state = self.state.lock().expect("registry poisoned");
            if has_provider(&state, capability, &id) {
                return Err(WebError::new(
                    "WEB_DUPLICATE_PROVIDER",
                    format!("a web provider with id \"{id}\" is already registered"),
                ));
            }
            insert(&mut state, id.clone());
        }
        emit_providers_changed(&self.state);
        Ok(ProviderRegistration {
            state: Arc::downgrade(&self.state),
            capability,
            id,
            active: Mutex::new(true),
        })
    }

    /**
     * Subscribe to `web/providers-changed`. The payload-free event fires after each
     * committed registry mutation; consumers re-read `list_providers()` for the new
     * list. The returned closure unsubscribes.
     */
    pub fn on_providers_changed(&self, listener: Arc<dyn Fn() + Send + Sync>) -> impl FnOnce() {
        let id = {
            let mut state = self.state.lock().expect("registry poisoned");
            let id = state.next_listener_id;
            state.next_listener_id += 1;
            state.listeners.push((id, listener));
            id
        };
        let state = Arc::downgrade(&self.state);
        move || {
            if let Some(state) = state.upgrade() {
                let mut state = state.lock().expect("registry poisoned");
                state.listeners.retain(|(existing, _)| *existing != id);
            }
        }
    }

    /**
     * List every registered search and fetch provider for provider pickers.
     * Availability does not filter the lists.
     *
     * Returns detached `{ id, title, description }` entries per capability, in registration order.
     */
    pub fn list_providers(&self) -> ProviderList {
        let state = self.state.lock().expect("registry poisoned");
        ProviderList {
            search: state
                .search_providers
                .iter()
                .map(|(_, provider)| provider_info_search(provider.as_ref()))
                .collect(),
            fetch: state
                .fetch_providers
                .iter()
                .map(|(_, provider)| provider_info_fetch(provider.as_ref()))
                .collect(),
        }
    }

    /**
     * Run one search through the selected provider. Resolves the provider at call
     * time with the selection rules above. The seam enforces `request.max_results`
     * on the result: if the provider over-returns, `sources` is truncated and
     * `truncated` set. `llm_provider` is the oracle `WebSearchRequest.llmProvider`:
     * the provider route id of the model request this search serves; it travels as
     * an execution argument because the borrowed `SearchRequest` literal shape is
     * shared with provider implementations.
     *
     * # Errors
     * [`WebError`] when the capability cannot run or the provider fails.
     */
    pub async fn search(
        &self,
        request: SearchRequest<'_>,
        llm_provider: Option<&str>,
        cancellation: &CancellationToken,
    ) -> Result<SearchResult, WebError> {
        let max_results = request.max_results;
        let provider = self.select_search_provider(llm_provider)?;
        let mut result = provider.search(request, cancellation).await?;
        cap_sources(&mut result, max_results);
        Ok(result)
    }

    /**
     * Whether the provider `search()` would select can authenticate a search made for a
     * model request on the `llm_provider` chat route. Asks only that provider's `ready()`;
     * one without an opinion counts as ready. Makes no network calls. A selection failure
     * answers true, because `search()` reports that failure as a structured [`WebError`].
     */
    pub async fn search_ready(&self, llm_provider: Option<&str>) -> bool {
        match self.select_search_provider(llm_provider) {
            Err(_selection_failure) => true,
            Ok(provider) => provider.ready(llm_provider).await,
        }
    }

    /** Select the search provider with the rules above. */
    pub fn select_search_provider(
        &self,
        llm_provider: Option<&str>,
    ) -> Result<Arc<dyn SearchProvider>, WebError> {
        let configured_id = self
            .config
            .search_provider
            .get()
            .or_else(|| self.search_provider_env.clone());
        let preferred_id = match llm_provider {
            Some(route) if DEEPSEEK_MODEL_ROUTES.contains(&route) => DEEPSEEK_ROUTE_SEARCH_PROVIDER,
            _ => OTHER_ROUTE_SEARCH_PROVIDER,
        };
        let state = self.state.lock().expect("registry poisoned");
        resolve_provider(
            &state.search_providers,
            configured_id.as_deref(),
            Some(preferred_id),
        )
    }

    /**
     * Retrieve one URL through the selected provider. Resolves the provider at
     * call time with the selection rules above. A non-2xx response is a result,
     * not a throw.
     *
     * # Errors
     * [`WebError`] when the capability cannot run or the provider fails.
     */
    pub async fn fetch(
        &self,
        url: &str,
        cancellation: &CancellationToken,
    ) -> Result<FetchResult, WebError> {
        let provider = self.select_fetch_provider()?;
        provider.fetch(url, cancellation).await
    }

    /**
     * Whether the provider `fetch()` would select can authenticate a fetch made for a
     * model request on the `llm_provider` chat route, with the semantics of
     * [`WebRuntime::search_ready`].
     */
    pub async fn fetch_ready(&self, llm_provider: Option<&str>) -> bool {
        match self.select_fetch_provider() {
            Err(_selection_failure) => true,
            Ok(provider) => provider.ready(llm_provider).await,
        }
    }

    /** Select the fetch provider with the rules above. */
    pub fn select_fetch_provider(&self) -> Result<Arc<dyn FetchProvider>, WebError> {
        let configured_id = self
            .config
            .fetch_provider
            .get()
            .or_else(|| self.fetch_provider_env.clone());
        let state = self.state.lock().expect("registry poisoned");
        resolve_provider(&state.fetch_providers, configured_id.as_deref(), None)
    }
}

/** Project one provider to its picker entry, omitting an absent title or description. */
fn provider_info_search(provider: &dyn SearchProvider) -> ProviderInfo {
    ProviderInfo {
        id: provider.id().to_string(),
        title: provider.title().map(str::to_string),
        description: provider.description(),
    }
}

fn provider_info_fetch(provider: &dyn FetchProvider) -> ProviderInfo {
    ProviderInfo {
        id: provider.id().to_string(),
        title: provider.title().map(str::to_string),
        description: provider.description(),
    }
}

/** Enforce `max_results` on a search result: truncate `sources` and flag it. */
fn cap_sources(result: &mut SearchResult, max_results: Option<usize>) {
    let Some(max_results) = max_results else {
        return;
    };
    if result.sources.len() > max_results {
        result.sources.truncate(max_results);
        result.truncated = true;
    }
}
