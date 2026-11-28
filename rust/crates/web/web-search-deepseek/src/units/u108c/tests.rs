use super::*;
use async_trait::async_trait;
use dsh_web_web::units::u109b::{CancellationToken, SearchProvider, SearchRequest, WebError};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

fn options(base_url: String) -> DeepSeekSearchProviderOptions {
    DeepSeekSearchProviderOptions {
        authorize: None,
        api_key: Some("ds-key".into()),
        api_key_env: None,
        base_url,
        model: "deepseek-chat".into(),
        api_version: "2023-06-01".into(),
        max_tokens: 32,
        max_uses: 1,
        record_request: None,
    }
}

fn provider(options: DeepSeekSearchProviderOptions) -> DeepSeekSearchProvider {
    DeepSeekSearchProvider::new(move || options.clone()).unwrap()
}

fn search_response() -> Value {
    json!({"content":[
        {"type":"text","text":"Here is what I found.","citations":[{"type":"web_search_result_location","url":"https://a.test","cited_text":"excerpt for A"}]},
        {"type":"web_search_tool_result","content":[
            {"type":"web_search_result","url":"https://a.test","title":"A","page_age":"2026-02-02"},
            {"type":"web_search_result","url":"https://b.test","title":"B"}
        ]}
    ]})
}

async fn read_request(
    listener: TcpListener,
    status: u16,
    response_body: String,
) -> (String, String) {
    let (mut received, _) = listener.accept().await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(received.read_u8().await.unwrap());
    }
    let head_text = String::from_utf8(head).unwrap();
    let length = head_text
        .to_ascii_lowercase()
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let mut body = vec![0; length];
    received.read_exact(&mut body).await.unwrap();
    let reason = match status {
        200 => "OK",
        307 => "Temporary Redirect",
        401 => "Unauthorized",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Status",
    };
    received
        .write_all(
            format!(
                "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{response_body}",
                response_body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    (head_text, String::from_utf8(body).unwrap())
}

#[test]
fn citation_snippets_first_nonempty_occurrence_wins() {
    let blocks = vec![
        ContentBlock::Text(TextBlock {
            kind: TextKind::Text,
            text: None,
            citations: Some(vec![
                CitationLocation {
                    kind: None,
                    url: Some("https://a.test".into()),
                    cited_text: Some("first".into()),
                },
                CitationLocation {
                    kind: None,
                    url: Some("https://a.test".into()),
                    cited_text: Some("second".into()),
                },
                CitationLocation {
                    kind: None,
                    url: Some("".into()),
                    cited_text: Some("empty url".into()),
                },
            ]),
        }),
        ContentBlock::Text(TextBlock {
            kind: TextKind::Text,
            text: None,
            citations: Some(vec![CitationLocation {
                kind: None,
                url: Some("https://b.test".into()),
                cited_text: Some("b text".into()),
            }]),
        }),
    ];
    let map = citation_snippets(&blocks);
    assert_eq!(map.get("https://a.test").map(String::as_str), Some("first"));
    assert_eq!(
        map.get("https://b.test").map(String::as_str),
        Some("b text")
    );
    assert_eq!(map.len(), 2);
}

#[test]
fn maps_results_citations_deduplicates_and_requires_native_blocks() {
    let result = map_anthropic_response_value(&search_response()).unwrap();
    assert_eq!(
        serde_json::to_value(result).unwrap(),
        json!({"sources":[
            {"url":"https://a.test","title":"A","snippet":"excerpt for A","publishedAt":"2026-02-02"},
            {"url":"https://b.test","title":"B"}
        ],"truncated":false})
    );

    let result = map_anthropic_response_value(&json!({"content":[
        {"type":"text","citations":[{"url":"https://empty.test","cited_text":"citation excerpt"}]},
        {"type":"web_search_tool_result","content":[
            {"type":"web_search_result_error"},
            {"type":"web_search_result","url":""},
            {"type":"web_search_result","url":"https://empty.test","snippet":""},
            {"type":"web_search_result","url":"https://empty.test","title":"duplicate"}
        ]}
    ]}))
    .unwrap();
    assert_eq!(result.sources.len(), 1);
    assert_eq!(
        result.sources[0].snippet.as_deref(),
        Some("citation excerpt")
    );

    let error =
        map_anthropic_response_value(&json!({"content":[{"type":"text","text":"prose only"}]}))
            .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_ERROR");
    assert!(error.message.contains("no web_search_tool_result blocks"));
    assert_eq!(
        map_anthropic_response_value(&json!({})).unwrap_err().code,
        "WEB_PROVIDER_ERROR"
    );
    assert_eq!(
        map_anthropic_response_value(&json!({"content":{}}))
            .unwrap_err()
            .code,
        "WEB_PROVIDER_ERROR"
    );
}

#[test]
fn availability_matches_url_credential_and_limit_rules() {
    assert!(provider(options("https://api.deepseek.test/anthropic/v1".into())).available());
    let mut missing = options("https://api.deepseek.test/anthropic/v1".into());
    missing.api_key = Some("".into());
    assert!(!provider(missing.clone()).available());
    missing.authorize = Some(Arc::new(NoCredentialAuthorizer));
    assert!(provider(missing).available());
    for base in [
        "not a url",
        "https://user@api.deepseek.test/anthropic/v1",
        "https://:secret@api.deepseek.test/anthropic/v1",
    ] {
        assert!(!provider(options(base.into())).available());
    }
    let mut zero = options("https://api.deepseek.test/anthropic/v1".into());
    zero.max_tokens = 0;
    assert!(!provider(zero).available());
}

struct NoCredentialAuthorizer;

#[async_trait]
impl SearchAuthorizer for NoCredentialAuthorizer {
    async fn authorize(
        &self,
        _: &str,
        _: &CancellationToken,
    ) -> Result<Option<SearchAuthorization>, SearchAuthorizeError> {
        Ok(None)
    }
}

#[tokio::test]
async fn posts_exact_messages_request_and_records_before_dispatch() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/anthropic/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(read_request(listener, 200, search_response().to_string()));
    let expected_endpoint = format!("{base}/messages");
    let mut opts = options(base);
    let recorded = Arc::new(AtomicUsize::new(0));
    let recorded_clone = recorded.clone();
    opts.record_request = Some(Arc::new(move |request: &DeepSeekSearchLlmRequest| {
        recorded_clone.fetch_add(1, Ordering::SeqCst);
        assert_eq!(request.endpoint, expected_endpoint);
        assert_eq!(request.api_version, "2023-06-01");
        assert_eq!(
            request.body.to_json(),
            json!({"model":"deepseek-chat","max_tokens":32,
                "messages":[{"role":"user","content":[{"type":"text","text":"Perform a web search for the query: hello"}]}],
                "tools":[{"type":"web_search_20250305","name":"web_search","max_uses":1}],
                "thinking":{"type":"disabled"}})
        );
        Ok(())
    }));
    let search_provider = provider(opts);
    let token = CancellationToken::new();
    let result = search_provider
        .search(
            SearchRequest {
                query: "hello",
                max_results: None,
            },
            &token,
        )
        .await
        .unwrap();
    assert_eq!(result.sources.len(), 2);
    let (head, body) = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    let lower = head.to_ascii_lowercase();
    assert!(lower.starts_with("post /anthropic/v1/messages http/1.1"));
    assert!(lower.contains("x-api-key: ds-key"));
    assert!(lower.contains("authorization: bearer ds-key"));
    assert!(lower.contains("anthropic-version: 2023-06-01"));
    assert!(lower.contains("user-agent: deepseek-harness/0.0.1"));
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({"model":"deepseek-chat","max_tokens":32,
            "messages":[{"role":"user","content":[{"type":"text","text":"Perform a web search for the query: hello"}]}],
            "tools":[{"type":"web_search_20250305","name":"web_search","max_uses":1}],
            "thinking":{"type":"disabled"}})
    );
    assert_eq!(recorded.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rejects_redirects_before_contacting_location() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let location = format!("http://{}/collect", target.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut received, _) = listener.accept().await.unwrap();
        let mut byte = [0];
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            received.read_exact(&mut byte).await.unwrap();
            head.push(byte[0]);
        }
        received
            .write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").as_bytes())
            .await
            .unwrap();
    });
    let search_provider = provider(options(base));
    let token = CancellationToken::new();
    let error = search_provider
        .search(
            SearchRequest {
                query: "private redirect query",
                max_results: None,
            },
            &token,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_ERROR");
    server.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(50), target.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn preaborted_search_never_resolves_records_or_dispatches() {
    let mut opts = options("http://127.0.0.1:1".into());
    opts.api_key = Some("".into());
    opts.authorize = Some(Arc::new(NoCredentialAuthorizer));
    let search_provider = provider(opts);
    let token = CancellationToken::new();
    token.cancel();
    let error = search_provider
        .search(
            SearchRequest {
                query: "q",
                max_results: None,
            },
            &token,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "WEB_ABORTED");
    assert_eq!(error.message, "DeepSeek search aborted");
}

#[tokio::test]
async fn missing_credential_error_is_actionable() {
    let mut opts = options("https://api.deepseek.test/anthropic/v1".into());
    opts.api_key = Some("".into());
    let search_provider = provider(opts);
    let token = CancellationToken::new();
    let error = search_provider
        .search(
            SearchRequest {
                query: "q",
                max_results: None,
            },
            &token,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_CREDENTIAL_MISSING");
    assert!(
        error
            .message
            .contains("DeepSeek search has no API key for \"DEEPSEEK_API_KEY\"")
    );
    assert!(
        error
            .message
            .contains("store it through the credentials service")
    );
}

struct AccountAuthorizer {
    rejects: Arc<AtomicUsize>,
}

#[async_trait]
impl SearchAuthorizer for AccountAuthorizer {
    async fn authorize(
        &self,
        endpoint: &str,
        _: &CancellationToken,
    ) -> Result<Option<SearchAuthorization>, SearchAuthorizeError> {
        let rejects = self.rejects.clone();
        Ok(Some(SearchAuthorization {
            kind: SearchCredentialKind::Account,
            endpoint: endpoint.into(),
            headers: vec![("x-dsh-auth-token".into(), "sent-token".into())],
            reject: Some(Arc::new(move || {
                let rejects = rejects.clone();
                Box::pin(async move {
                    rejects.fetch_add(1, Ordering::SeqCst);
                })
            })),
            revoked: None,
        }))
    }
}

#[tokio::test]
async fn invalidates_account_on_401_and_replaces_endpoint_guidance() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(read_request(
        listener,
        401,
        json!({"error":{"message":"invalid token"}}).to_string(),
    ));
    let mut opts = options(base);
    let rejects = Arc::new(AtomicUsize::new(0));
    opts.authorize = Some(Arc::new(AccountAuthorizer {
        rejects: rejects.clone(),
    }));
    let search_provider = provider(opts);
    let token = CancellationToken::new();
    let error = search_provider
        .search(
            SearchRequest {
                query: "q",
                max_results: None,
            },
            &token,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_ERROR");
    assert_eq!(
        error.message,
        "DeepSeek API error (HTTP 401): invalid token\n\nDeepSeek rejected the account sign-in used for this web search. Guide the user to sign in to DeepSeek again; the search endpoint does not need changing."
    );
    assert_eq!(rejects.load(Ordering::SeqCst), 1);
    server.await.unwrap();
}

struct RouteAuth {
    route: Option<SearchCredentialKind>,
    candidates: Vec<bool>,
}

#[async_trait]
impl DeepSeekAuthFacade for RouteAuth {
    fn route_kind(&self, route: Option<&str>) -> Option<SearchCredentialKind> {
        if route == Some("deepseek-account") {
            self.route
        } else {
            None
        }
    }

    async fn authorize(
        &self,
        _: &SearchAuthRequest,
        _: &CancellationToken,
    ) -> Result<Option<SearchAuthorization>, SearchAuthorizeError> {
        Ok(None)
    }

    fn candidates(&self, _: &SearchAuthRequest) -> Vec<SearchAuthCandidateResolution> {
        self.candidates
            .iter()
            .map(|configured| {
                SearchAuthCandidateResolution::Candidate(
                    Box::new(Candidate(*configured)) as Box<dyn SearchCredentialCandidate>
                )
            })
            .collect()
    }
}

struct Candidate(bool);

#[async_trait]
impl SearchCredentialCandidate for Candidate {
    async fn configured(&self) -> Result<bool, SearchAuthorizeError> {
        Ok(self.0)
    }
}

#[tokio::test]
async fn auth_request_and_readiness_follow_account_route_rules() {
    let auth = RouteAuth {
        route: Some(SearchCredentialKind::Account),
        candidates: vec![false, true],
    };
    let request = auth_request(
        &auth,
        Some("deepseek-account"),
        "https://api.deepseek.com/anthropic/v1/messages",
        Some("literal"),
        "https://api.deepseek.com/anthropic/v1",
        "DEEPSEEK_API_KEY",
    )
    .unwrap();
    assert_eq!(request.consumer, "web-search-deepseek");
    assert_eq!(request.accepts, vec![SearchCredentialKind::Account]);
    assert_eq!(request.billing, AuthBilling::Auto);
    assert!(
        auth_request(
            &auth,
            Some("deepseek-official"),
            "https://api.deepseek.com/anthropic/v1/messages",
            Some("literal"),
            "https://api.deepseek.com/anthropic/v1",
            "DEEPSEEK_API_KEY",
        )
        .is_none()
    );
    assert!(
        search_configured(
            &auth,
            SearchConfiguredInput {
                literal_api_key: Some("literal"),
                base_url: "https://api.deepseek.com/anthropic/v1",
                reference: "DEEPSEEK_API_KEY",
            },
            Some("deepseek-account"),
        )
        .await
    );
}

#[test]
fn config_defaults_validation_and_credential_refs_match_contract() {
    let config = WebSearchDeepseekConfig::default();
    assert_eq!(config.api_key_env, "DEEPSEEK_API_KEY");
    assert_eq!(config.model, "deepseek-v4-flash");
    assert_eq!(config.max_tokens, 4096);
    assert_eq!(config.max_uses, 5);
    config.validate().unwrap();
    assert!(is_credential_ref_name("DEEPSEEK_API_KEY"));
    assert!(!is_credential_ref_name("1KEY"));
    assert!(
        credential_ref("1KEY")
            .unwrap_err()
            .to_string()
            .contains("must match")
    );
    let mut invalid = config.clone();
    invalid.max_tokens = 0;
    assert_eq!(
        invalid.validate().unwrap_err(),
        "maxTokens expected number >= 1"
    );
}

struct SigningOutAuthorizer {
    revoked: CancellationToken,
}

#[async_trait]
impl SearchAuthorizer for SigningOutAuthorizer {
    async fn authorize(
        &self,
        endpoint: &str,
        _: &CancellationToken,
    ) -> Result<Option<SearchAuthorization>, SearchAuthorizeError> {
        Ok(Some(SearchAuthorization {
            kind: SearchCredentialKind::Account,
            endpoint: endpoint.into(),
            headers: vec![("x-dsh-auth-token".into(), "account-token".into())],
            reject: None,
            revoked: Some(self.revoked.clone()),
        }))
    }
}

#[tokio::test]
async fn account_signout_ends_open_search_with_signin_guidance() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (_received, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let mut opts = options(base);
    let revoked = CancellationToken::new();
    opts.authorize = Some(Arc::new(SigningOutAuthorizer {
        revoked: revoked.clone(),
    }));
    let search_provider = Arc::new(provider(opts));
    let token = CancellationToken::new();
    let search = {
        let search_provider = search_provider.clone();
        let token = token.clone();
        tokio::spawn(async move {
            search_provider
                .search(
                    SearchRequest {
                        query: "q",
                        max_results: None,
                    },
                    &token,
                )
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    revoked.cancel();
    let error = tokio::time::timeout(Duration::from_secs(2), search)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_ERROR");
    assert_eq!(
        error.message,
        "The DeepSeek account signed out before this web search finished. Guide the user to sign in to DeepSeek again; the search endpoint does not need changing."
    );
    server.abort();
}

#[tokio::test]
async fn http_error_keeps_exact_endpoint_recovery_guidance() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(read_request(
        listener,
        429,
        json!({"error":{"message":"rate limited"}}).to_string(),
    ));
    let endpoint = format!("{base}/messages");
    let search_provider = provider(options(base));
    let token = CancellationToken::new();
    let error = search_provider
        .search(
            SearchRequest {
                query: "q",
                max_results: None,
            },
            &token,
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_ERROR");
    assert_eq!(
        error.message,
        format!(
            "DeepSeek API error (HTTP 429): rate limited\n\nThe web request used endpoint {}. Search endpoint configuration is separate from chat. If that endpoint is not intended, guide the user to Plugins > Built-in plugin settings > Web search and fetch, select DeepSeek server-side search under Search, and change and save its Base URL. If that settings page is unavailable, the user can set web-search-deepseek.baseURL to a trusted DeepSeek endpoint. Only the user should choose or change the endpoint.",
            serde_json::to_string(&endpoint).unwrap()
        )
    );
    server.await.unwrap();
}

struct HostFixture {
    env_base: Option<String>,
    route: Option<String>,
    records: Arc<AtomicUsize>,
}

impl WebSearchDeepseekHost for HostFixture {
    fn launch_environment_value(&self, name: &str) -> Option<String> {
        (name == SEARCH_BASE_URL_ENV)
            .then(|| self.env_base.clone())
            .flatten()
    }

    fn current_initiator_route(&self) -> Option<String> {
        self.route.clone()
    }

    fn record_llm_request(&self, _: &DeepSeekSearchLlmRequest) -> Result<(), WebError> {
        self.records.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[test]
fn resolve_options_applies_env_defaults_and_host_recorder() {
    let records = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(HostFixture {
        env_base: Some("https://search-env.test/anthropic/v1".into()),
        route: None,
        records: records.clone(),
    });
    let auth = Arc::new(RouteAuth {
        route: Some(SearchCredentialKind::Account),
        candidates: Vec::new(),
    });
    let resolved = resolve_options(
        host.clone(),
        auth,
        &WebSearchDeepseekConfig {
            api_key: Some("".into()),
            ..WebSearchDeepseekConfig::default()
        },
    )
    .unwrap();
    assert_eq!(resolved.base_url, "https://search-env.test/anthropic/v1");
    assert_eq!(resolved.api_key, None);
    assert_eq!(resolved.api_key_env.as_deref(), Some("DEEPSEEK_API_KEY"));
    assert!(resolved.authorize.is_some());
    let body = request_body(&resolved, "query");
    resolved
        .record_request
        .as_ref()
        .unwrap()
        .record(&DeepSeekSearchLlmRequest {
            endpoint: format!("{}/messages", resolved.base_url),
            api_version: resolved.api_version.clone(),
            body,
        })
        .unwrap();
    assert_eq!(records.load(Ordering::SeqCst), 1);
}

struct RegistryFixture {
    registration: std::sync::Mutex<Option<SearchProviderRegistration>>,
    removals: Arc<AtomicUsize>,
}

impl WebSearchProviderRegistry for RegistryFixture {
    fn register_search_provider(
        &self,
        registration: SearchProviderRegistration,
    ) -> Result<Box<dyn FnOnce() + Send>, WebError> {
        *self.registration.lock().unwrap() = Some(registration);
        let removals = self.removals.clone();
        Ok(Box::new(move || {
            removals.fetch_add(1, Ordering::SeqCst);
        }))
    }
}

#[tokio::test]
async fn apply_registers_provider_with_ready_and_disposer() {
    let records = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(HostFixture {
        env_base: None,
        route: Some("deepseek-official".into()),
        records,
    });
    let auth = Arc::new(RouteAuth {
        route: Some(SearchCredentialKind::Account),
        candidates: Vec::new(),
    });
    let removals = Arc::new(AtomicUsize::new(0));
    let registry = RegistryFixture {
        registration: std::sync::Mutex::new(None),
        removals: removals.clone(),
    };
    let dispose = apply(&registry, host, auth, || WebSearchDeepseekConfig {
        api_key: Some("ds-key".into()),
        ..WebSearchDeepseekConfig::default()
    })
    .unwrap();
    {
        let guard = registry.registration.lock().unwrap();
        let registration = guard.as_ref().unwrap();
        assert_eq!(registration.id, "deepseek-official");
        assert!(registration.description.en.contains("No per-search charge"));
        assert!(registration.provider.available());
        let ready = (registration.ready)(Some("deepseek-official".into()))
            .await
            .unwrap();
        assert!(ready);
    }
    dispose();
    assert_eq!(removals.load(Ordering::SeqCst), 1);
}
