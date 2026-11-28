//! Behavior tests for the web seam runtime, mirroring the TypeScript oracle's
//! selection, registration, event, and truncation semantics.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::runtime::{Volatile, WebRuntime, WebRuntimeConfig};
use super::{
    CancellationToken, FetchProvider, FetchResult, SearchProvider, SearchRequest, SearchResult,
    SearchSource, WebBody, WebError,
};

struct TestSearch {
    id: &'static str,
    title: Option<&'static str>,
    available: bool,
    ready: bool,
    sources: usize,
    searches: AtomicUsize,
}

impl TestSearch {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            title: None,
            available: true,
            ready: true,
            sources: 0,
            searches: AtomicUsize::new(0),
        }
    }
}

#[async_trait::async_trait]
impl SearchProvider for TestSearch {
    fn id(&self) -> &str {
        self.id
    }

    fn title(&self) -> Option<&str> {
        self.title
    }

    fn available(&self) -> bool {
        self.available
    }

    async fn ready(&self, _llm_provider: Option<&str>) -> bool {
        self.ready
    }

    async fn search(
        &self,
        _request: SearchRequest<'_>,
        _cancellation: &CancellationToken,
    ) -> Result<SearchResult, WebError> {
        self.searches.fetch_add(1, Ordering::SeqCst);
        Ok(SearchResult {
            content: None,
            sources: (0..self.sources)
                .map(|index| SearchSource {
                    url: format!("https://example.com/{index}"),
                    title: None,
                    snippet: None,
                    summary: None,
                    published_at: None,
                })
                .collect(),
            truncated: false,
        })
    }
}

struct TestFetch {
    id: &'static str,
    available: bool,
    ready: bool,
}

impl TestFetch {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            available: true,
            ready: true,
        }
    }
}

#[async_trait::async_trait]
impl FetchProvider for TestFetch {
    fn id(&self) -> &str {
        self.id
    }

    fn available(&self) -> bool {
        self.available
    }

    async fn ready(&self, _llm_provider: Option<&str>) -> bool {
        self.ready
    }

    async fn fetch(
        &self,
        url: &str,
        _cancellation: &CancellationToken,
    ) -> Result<FetchResult, WebError> {
        Ok(FetchResult {
            url: url.to_string(),
            status_code: 200,
            body: WebBody::Text {
                content: String::new(),
            },
            truncated: false,
        })
    }
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

fn runtime() -> WebRuntime {
    WebRuntime::new(WebRuntimeConfig::default())
}

fn token() -> CancellationToken {
    CancellationToken::new()
}

#[test]
fn duplicate_search_provider_id_is_rejected() {
    let runtime = runtime();
    let first = runtime
        .register_search_provider(Arc::new(TestSearch::new("a")))
        .unwrap();
    let error = runtime
        .register_search_provider(Arc::new(TestSearch::new("a")))
        .err()
        .expect("expected an error");
    assert_eq!(error.code, "WEB_DUPLICATE_PROVIDER");
    assert_eq!(
        error.message,
        "a web provider with id \"a\" is already registered"
    );
    // The same id is independent per capability kind.
    runtime
        .register_fetch_provider(Arc::new(TestFetch::new("a")))
        .unwrap();
    drop(first);
}

#[test]
fn disposal_unregisters_and_double_dispose_is_noop() {
    let runtime = runtime();
    let registration = runtime
        .register_search_provider(Arc::new(TestSearch::new("a")))
        .unwrap();
    assert_eq!(runtime.list_providers().search.len(), 1);
    registration.dispose();
    assert_eq!(runtime.list_providers().search.len(), 0);
    registration.dispose();
    assert_eq!(runtime.list_providers().search.len(), 0);
}

#[test]
fn dropping_the_guard_unregisters() {
    let runtime = runtime();
    let registration = runtime
        .register_fetch_provider(Arc::new(TestFetch::new("a")))
        .unwrap();
    assert_eq!(runtime.list_providers().fetch.len(), 1);
    drop(registration);
    assert_eq!(runtime.list_providers().fetch.len(), 0);
}

#[test]
fn providers_changed_fires_on_register_and_dispose() {
    let runtime = runtime();
    let count = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&count);
    let _unsubscribe = runtime.on_providers_changed(Arc::new(move || {
        observed.fetch_add(1, Ordering::SeqCst);
    }));
    let registration = runtime
        .register_search_provider(Arc::new(TestSearch::new("a")))
        .unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    registration.dispose();
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[test]
fn panicking_listener_does_not_veto_mutation() {
    let runtime = runtime();
    let _unsubscribe = runtime.on_providers_changed(Arc::new(|| panic!("listener failure")));
    let registration = runtime
        .register_search_provider(Arc::new(TestSearch::new("a")))
        .unwrap();
    assert_eq!(runtime.list_providers().search.len(), 1);
    registration.dispose();
    assert_eq!(runtime.list_providers().search.len(), 0);
}

#[test]
fn list_providers_projects_entries_in_registration_order() {
    let runtime = runtime();
    let mut first = TestSearch::new("a");
    first.title = Some("Provider A");
    let _a = runtime.register_search_provider(Arc::new(first)).unwrap();
    let _b = runtime
        .register_search_provider(Arc::new(TestSearch::new("b")))
        .unwrap();
    let list = runtime.list_providers();
    let ids: Vec<&str> = list.search.iter().map(|info| info.id.as_str()).collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(list.search[0].title.as_deref(), Some("Provider A"));
    assert_eq!(list.search[1].title, None);
    assert_eq!(list.search[1].description, None);
}

#[test]
fn unconfigured_unavailable_selection() {
    let runtime = runtime();
    let error = runtime
        .select_search_provider(None)
        .err()
        .expect("expected an error");
    assert_eq!(error.code, "WEB_PROVIDER_UNAVAILABLE");
    assert_eq!(error.message, "no usable web provider is registered");

    let mut unavailable = TestSearch::new("a");
    unavailable.available = false;
    let _registration = runtime
        .register_search_provider(Arc::new(unavailable))
        .unwrap();
    let error = runtime
        .select_search_provider(None)
        .err()
        .expect("expected an error");
    assert_eq!(error.code, "WEB_PROVIDER_UNAVAILABLE");
    // Unavailable providers are still listed.
    assert_eq!(runtime.list_providers().search.len(), 1);
}

#[test]
fn unconfigured_single_usable_provider_is_selected() {
    let runtime = runtime();
    let _registration = runtime
        .register_search_provider(Arc::new(TestSearch::new("only")))
        .unwrap();
    let provider = runtime.select_search_provider(None).unwrap();
    assert_eq!(provider.id(), "only");
}

#[test]
fn unconfigured_multiple_usable_is_ambiguous() {
    let runtime = runtime();
    let _a = runtime
        .register_search_provider(Arc::new(TestSearch::new("x")))
        .unwrap();
    let _b = runtime
        .register_search_provider(Arc::new(TestSearch::new("y")))
        .unwrap();
    let error = runtime
        .select_search_provider(None)
        .err()
        .expect("expected an error");
    assert_eq!(error.code, "WEB_PROVIDER_AMBIGUOUS");
    assert_eq!(
        error.message,
        "multiple usable web providers are registered (x, y); configure one explicitly"
    );
}

#[test]
fn route_preferred_provider_wins_unconfigured() {
    let runtime = runtime();
    let _a = runtime
        .register_search_provider(Arc::new(TestSearch::new("deepseek-search-api")))
        .unwrap();
    let _b = runtime
        .register_search_provider(Arc::new(TestSearch::new("deepseek-official")))
        .unwrap();
    // DeepSeek model routes prefer Messages search.
    for route in ["deepseek-official", "deepseek-account"] {
        let provider = runtime.select_search_provider(Some(route)).unwrap();
        assert_eq!(provider.id(), "deepseek-official");
    }
    // Other routes and no route prefer the Search API.
    for route in [Some("openai"), None] {
        let provider = runtime.select_search_provider(route).unwrap();
        assert_eq!(provider.id(), "deepseek-search-api");
    }
}

#[test]
fn unavailable_preferred_provider_falls_back_to_ambiguity_rules() {
    let runtime = runtime();
    let mut official = TestSearch::new("deepseek-official");
    official.available = false;
    let _a = runtime
        .register_search_provider(Arc::new(official))
        .unwrap();
    let _b = runtime
        .register_search_provider(Arc::new(TestSearch::new("deepseek-search-api")))
        .unwrap();
    let provider = runtime
        .select_search_provider(Some("deepseek-official"))
        .unwrap();
    assert_eq!(provider.id(), "deepseek-search-api");
}

#[test]
fn configured_missing_and_unavailable_errors() {
    let config = WebRuntimeConfig::default();
    let search_provider = config.search_provider.clone();
    search_provider.set(Some("missing".to_string()));
    let runtime = WebRuntime::new(config);
    let error = runtime
        .select_search_provider(None)
        .err()
        .expect("expected an error");
    assert_eq!(error.code, "WEB_PROVIDER_CONFIGURED_MISSING");
    assert_eq!(
        error.message,
        "configured web provider \"missing\" is not registered"
    );

    let mut unavailable = TestSearch::new("present");
    unavailable.available = false;
    let _registration = runtime
        .register_search_provider(Arc::new(unavailable))
        .unwrap();
    search_provider.set(Some("present".to_string()));
    let error = runtime
        .select_search_provider(None)
        .err()
        .expect("expected an error");
    assert_eq!(error.code, "WEB_PROVIDER_CONFIGURED_UNAVAILABLE");
    assert_eq!(
        error.message,
        "configured web provider \"present\" is registered but unavailable"
    );
}

#[test]
fn configured_provider_wins_regardless_of_route() {
    let config = WebRuntimeConfig::default();
    config
        .search_provider
        .set(Some("deepseek-search-api".to_string()));
    let runtime = WebRuntime::new(config);
    let _a = runtime
        .register_search_provider(Arc::new(TestSearch::new("deepseek-official")))
        .unwrap();
    let _b = runtime
        .register_search_provider(Arc::new(TestSearch::new("deepseek-search-api")))
        .unwrap();
    let provider = runtime
        .select_search_provider(Some("deepseek-official"))
        .unwrap();
    assert_eq!(provider.id(), "deepseek-search-api");
}

#[test]
fn volatile_config_is_read_per_operation() {
    let config = WebRuntimeConfig::default();
    let search_provider = config.search_provider.clone();
    let runtime = WebRuntime::new(config);
    let _a = runtime
        .register_search_provider(Arc::new(TestSearch::new("x")))
        .unwrap();
    let _b = runtime
        .register_search_provider(Arc::new(TestSearch::new("y")))
        .unwrap();
    assert_eq!(
        runtime
            .select_search_provider(None)
            .err()
            .expect("expected an error")
            .code,
        "WEB_PROVIDER_AMBIGUOUS"
    );
    search_provider.set(Some("x".to_string()));
    assert_eq!(runtime.select_search_provider(None).unwrap().id(), "x");
    search_provider.set(None);
    assert_eq!(
        runtime
            .select_search_provider(None)
            .err()
            .expect("expected an error")
            .code,
        "WEB_PROVIDER_AMBIGUOUS"
    );
}

#[test]
fn search_caps_sources_to_max_results() {
    block_on(async {
        let runtime = runtime();
        let mut provider = TestSearch::new("a");
        provider.sources = 5;
        let provider = Arc::new(provider);
        let observed = Arc::clone(&provider);
        let _registration = runtime.register_search_provider(provider).unwrap();

        let result = runtime
            .search(
                SearchRequest {
                    query: "q",
                    max_results: Some(2),
                },
                None,
                &token(),
            )
            .await
            .unwrap();
        assert_eq!(result.sources.len(), 2);
        assert!(result.truncated);

        let result = runtime
            .search(
                SearchRequest {
                    query: "q",
                    max_results: Some(5),
                },
                None,
                &token(),
            )
            .await
            .unwrap();
        assert_eq!(result.sources.len(), 5);
        assert!(!result.truncated);

        let result = runtime
            .search(
                SearchRequest {
                    query: "q",
                    max_results: None,
                },
                None,
                &token(),
            )
            .await
            .unwrap();
        assert_eq!(result.sources.len(), 5);
        assert!(!result.truncated);
        assert!(observed.searches.load(Ordering::SeqCst) == 3);
    })
}

#[test]
fn search_ready_semantics() {
    block_on(async {
        let runtime = runtime();
        // Selection failure answers true: the operation surfaces the failure itself.
        assert!(runtime.search_ready(None).await);

        let mut unready = TestSearch::new("a");
        unready.ready = false;
        let _registration = runtime.register_search_provider(Arc::new(unready)).unwrap();
        assert!(!runtime.search_ready(None).await);
        assert!(!runtime.search_ready(Some("openai")).await);
    })
}

#[test]
fn fetch_selection_and_ready_semantics() {
    block_on(async {
        let runtime = runtime();
        assert!(runtime.fetch_ready(None).await);
        let error = runtime
            .select_fetch_provider()
            .err()
            .expect("expected an error");
        assert_eq!(error.code, "WEB_PROVIDER_UNAVAILABLE");

        let mut unready = TestFetch::new("f");
        unready.ready = false;
        let _registration = runtime.register_fetch_provider(Arc::new(unready)).unwrap();
        assert!(!runtime.fetch_ready(None).await);

        let result = runtime
            .fetch("https://example.com", &token())
            .await
            .unwrap();
        assert_eq!(result.url, "https://example.com");
        assert_eq!(result.status_code, 200);
    })
}

#[test]
fn fetch_ambiguous_lists_ids() {
    let runtime = runtime();
    let _a = runtime
        .register_fetch_provider(Arc::new(TestFetch::new("m")))
        .unwrap();
    let _b = runtime
        .register_fetch_provider(Arc::new(TestFetch::new("n")))
        .unwrap();
    let error = runtime
        .select_fetch_provider()
        .err()
        .expect("expected an error");
    assert_eq!(error.code, "WEB_PROVIDER_AMBIGUOUS");
    assert_eq!(
        error.message,
        "multiple usable web providers are registered (m, n); configure one explicitly"
    );
}

#[test]
fn volatile_cell_roundtrip() {
    let cell = Volatile::new(None);
    assert_eq!(cell.get(), None);
    cell.set(Some("v".to_string()));
    assert_eq!(cell.get().as_deref(), Some("v"));
    let clone = cell.clone();
    clone.set(None);
    assert_eq!(cell.get(), None);
}

#[test]
fn unsubscribe_stops_notifications() {
    let runtime = runtime();
    let fired = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&fired);
    let unsubscribe = runtime.on_providers_changed(Arc::new(move || {
        observed.store(true, Ordering::SeqCst);
    }));
    unsubscribe();
    let _registration = runtime
        .register_search_provider(Arc::new(TestSearch::new("a")))
        .unwrap();
    assert!(!fired.load(Ordering::SeqCst));
}
