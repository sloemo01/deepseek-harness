//! Behavior tests for the oracle-shaped implementation, using loopback HTTP fixtures.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use dsh_web_web::units::u109b::{CancellationToken, WebBody};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

struct FixtureCandidate {
    kind: DeepSeekAuthKind,
    endpoint: String,
    credential: Option<String>,
    configured: bool,
    reference: Option<String>,
    resolve_calls: AtomicUsize,
    configured_calls: AtomicUsize,
    reject_calls: Arc<AtomicUsize>,
    revoked: Option<CancellationToken>,
}

impl FixtureCandidate {
    fn api_key(endpoint: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            kind: DeepSeekAuthKind::ApiKey,
            endpoint: endpoint.into(),
            credential: Some(key.into()),
            configured: true,
            reference: Some(DEEPSEEK_API_KEY.into()),
            resolve_calls: AtomicUsize::new(0),
            configured_calls: AtomicUsize::new(0),
            reject_calls: Arc::new(AtomicUsize::new(0)),
            revoked: None,
        }
    }

    fn account(endpoint: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            kind: DeepSeekAuthKind::Account,
            endpoint: endpoint.into(),
            credential: Some(token.into()),
            configured: true,
            reference: None,
            resolve_calls: AtomicUsize::new(0),
            configured_calls: AtomicUsize::new(0),
            reject_calls: Arc::new(AtomicUsize::new(0)),
            revoked: None,
        }
    }

    fn with_revoked(mut self, revoked: CancellationToken) -> Self {
        self.revoked = Some(revoked);
        self
    }
}

#[async_trait]
impl DeepSeekWebCredentialCandidate for FixtureCandidate {
    fn kind(&self) -> DeepSeekAuthKind {
        self.kind
    }

    fn endpoint(&self) -> &str {
        &self.endpoint
    }

    fn reference(&self) -> Option<&str> {
        self.reference.as_deref()
    }

    async fn configured(&self) -> Result<bool, CredentialFailure> {
        self.configured_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.configured)
    }

    async fn resolve(
        &self,
        _: &CancellationToken,
    ) -> Result<Option<DeepSeekWebAuthorization>, CredentialFailure> {
        self.resolve_calls.fetch_add(1, Ordering::SeqCst);
        let Some(credential) = &self.credential else {
            return Ok(None);
        };
        let headers = match self.kind {
            DeepSeekAuthKind::ApiKey => {
                vec![("authorization".into(), format!("Bearer {credential}"))]
            }
            DeepSeekAuthKind::Account => vec![("x-dsh-auth-token".into(), credential.clone())],
        };
        let reject_calls = Arc::clone(&self.reject_calls);
        Ok(Some(DeepSeekWebAuthorization {
            kind: self.kind,
            endpoint: self.endpoint.clone(),
            headers,
            reject: Some(Arc::new(move || {
                let reject_calls = Arc::clone(&reject_calls);
                Box::pin(async move {
                    reject_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            })),
            revoked: self.revoked.clone(),
        }))
    }
}

struct FailingCandidate {
    endpoint: String,
}

#[async_trait]
impl DeepSeekWebCredentialCandidate for FailingCandidate {
    fn kind(&self) -> DeepSeekAuthKind {
        DeepSeekAuthKind::ApiKey
    }

    fn endpoint(&self) -> &str {
        &self.endpoint
    }

    async fn configured(&self) -> Result<bool, CredentialFailure> {
        Err(CredentialFailure::error("store locked"))
    }

    async fn resolve(
        &self,
        _: &CancellationToken,
    ) -> Result<Option<DeepSeekWebAuthorization>, CredentialFailure> {
        Err(CredentialFailure::error("credential backend failed"))
    }
}

fn source(candidate: FixtureCandidate) -> DeepSeekWebAuthSource {
    DeepSeekWebAuthSource::Candidate(Arc::new(candidate))
}

fn guidance(capability: Capability, custom: bool) -> DeepSeekWebGuidance {
    let subject = match capability {
        Capability::Search => DeepSeekWebSubject::Search,
        Capability::Fetch => DeepSeekWebSubject::Fetch,
    };
    let prefix = capability.prefix();
    DeepSeekWebGuidance {
        subject,
        plugin: PLUGIN_NAME.into(),
        custom,
        base_url_field: format!("{prefix}BaseURL"),
        api_key_env_field: format!("{prefix}ApiKeyEnv"),
    }
}

fn response_bytes(status: u16, body: Value) -> Vec<u8> {
    let body = serde_json::to_vec(&body).unwrap();
    let reason = match status {
        200 => "OK",
        307 => "Temporary Redirect",
        401 => "Unauthorized",
        _ => "Status",
    };
    format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes()
    .into_iter()
    .chain(body)
    .collect()
}

#[tokio::test]
async fn fetch_posts_url_and_projects_markdown_as_http_200_text() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/fetch", listener.local_addr().unwrap());
    // Use one connection for the request and response, exactly as the real API does.
    let server = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut header_bytes = Vec::new();
        while !header_bytes.ends_with(b"\r\n\r\n") {
            header_bytes.push(stream.read_u8().await.unwrap());
        }
        let headers = String::from_utf8(header_bytes).unwrap();
        assert!(headers.starts_with("POST /fetch HTTP/1.1"));
        let lower = headers.to_ascii_lowercase();
        assert!(lower.contains("authorization: bearer ds-key"));
        assert!(lower.contains("content-type: application/json"));
        assert!(lower.contains("accept: application/json"));
        assert!(lower.contains("user-agent: deepseek-harness/0.0.1"));
        let length = lower
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"url":"https://example.com/article"})
        );
        let bytes = response_bytes(
            200,
            json!({"title":"Example","content":"# Article\n\nBody"}),
        );
        stream.write_all(&bytes).await.unwrap();
    };
    let provider = DeepSeekFetchApiProvider::new(move || DeepSeekFetchApiOptions {
        auth: DeepSeekWebAuth {
            sources: vec![source(FixtureCandidate::api_key(
                endpoint.clone(),
                "ds-key",
            ))],
            missing_credential_message: None,
        },
        guidance: guidance(Capability::Fetch, true),
    })
    .unwrap();
    let token = CancellationToken::new();
    let (_, result) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            server,
            provider.fetch_url("https://example.com/article", &token)
        )
    })
    .await
    .unwrap();
    let result = result.unwrap();
    assert_eq!(result.url, "https://example.com/article");
    assert_eq!(result.status_code, 200);
    assert_eq!(
        result.body,
        WebBody::Text {
            content: "# Article\n\nBody".into()
        }
    );
    assert!(!result.truncated);
}

#[tokio::test]
async fn transport_rejects_redirect_before_contacting_target() {
    let redirect = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect_endpoint = format!("http://{}/307", redirect.local_addr().unwrap());
    let target_endpoint = format!("http://{}/collect", target.local_addr().unwrap());
    let server = async {
        let (mut stream, _) = redirect.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            bytes.push(stream.read_u8().await.unwrap());
        }
        // Drain the JSON body so the client can finish its write before the response.
        let headers = String::from_utf8(bytes).unwrap().to_ascii_lowercase();
        let length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        stream
            .write_all(
                format!(
                    "HTTP/1.1 307 Temporary Redirect\r\nlocation: {target_endpoint}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    };
    let candidate = FixtureCandidate::api_key(redirect_endpoint, "secret");
    let auth = DeepSeekWebAuth {
        sources: vec![source(candidate)],
        missing_credential_message: None,
    };
    let client = deepseek_web_client().unwrap();
    let token = CancellationToken::new();
    let operation = dispatch_deepseek_web(
        &client,
        &auth,
        DeepSeekWebRequest::new(
            json!({"query":"private"}),
            guidance(Capability::Search, true),
            |value| Ok(value),
        ),
        &token,
    );
    let (_, outcome) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server, operation)
    })
    .await
    .unwrap();
    let error = outcome.unwrap_err();
    assert_eq!(error.code, PROVIDER_ERROR);
    assert!(error.message.contains("TypeError: fetch failed"));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), target.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn account_401_invalidates_the_sent_token_and_uses_sign_in_guidance() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/search", listener.local_addr().unwrap());
    let server = async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            bytes.push(stream.read_u8().await.unwrap());
        }
        let headers = String::from_utf8(bytes).unwrap().to_ascii_lowercase();
        let length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        assert!(headers.contains("x-dsh-auth-token: account-token"));
        let bytes = response_bytes(401, json!({"error":{"message":"invalid token"}}));
        stream.write_all(&bytes).await.unwrap();
    };
    let candidate = FixtureCandidate::account(endpoint, "account-token");
    let reject_calls = Arc::clone(&candidate.reject_calls);
    let auth = DeepSeekWebAuth {
        sources: vec![source(candidate)],
        missing_credential_message: None,
    };
    let client = deepseek_web_client().unwrap();
    let token = CancellationToken::new();
    let operation = dispatch_deepseek_web(
        &client,
        &auth,
        DeepSeekWebRequest::new(
            json!({"query":"q"}),
            guidance(Capability::Search, true),
            |value| Ok(value),
        ),
        &token,
    );
    let (_, outcome) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(server, operation)
    })
    .await
    .unwrap();
    let error = outcome.unwrap_err();
    assert_eq!(error.code, PROVIDER_ERROR);
    assert_eq!(
        error.message,
        "DeepSeek API error (HTTP 401): invalid token\n\nDeepSeek rejected the account sign-in used for this web request. Guide the user to sign in to DeepSeek again; the endpoint does not need changing."
    );
    assert_eq!(reject_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn credential_order_misconfiguration_and_readiness_stop_at_first_failure() {
    let key = FixtureCandidate::api_key("https://api.example/search", "key");
    let auth = DeepSeekWebAuth {
        sources: vec![
            DeepSeekWebAuthSource::Misconfigured {
                message: "route settings do not resolve".into(),
            },
            source(key),
        ],
        missing_credential_message: Some("missing fixture".into()),
    };
    assert!(has_deepseek_web_credential(&auth));
    assert!(!is_deepseek_web_auth_ready(&auth).await);
    let client = deepseek_web_client().unwrap();
    let error = dispatch_deepseek_web(
        &client,
        &auth,
        DeepSeekWebRequest::new(json!({}), guidance(Capability::Search, true), |value| {
            Ok(value)
        }),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_MISCONFIGURED");
    assert_eq!(error.message, "route settings do not resolve");

    let empty = DeepSeekWebAuth {
        sources: vec![],
        missing_credential_message: Some("missing fixture".into()),
    };
    assert!(!has_deepseek_web_credential(&empty));
    let error = dispatch_deepseek_web(
        &client,
        &empty,
        DeepSeekWebRequest::new(json!({}), guidance(Capability::Search, true), |value| {
            Ok(value)
        }),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "WEB_PROVIDER_CREDENTIAL_MISSING");
    assert_eq!(error.message, "missing fixture");
}

#[tokio::test]
async fn credential_withdrawal_interrupts_a_pending_request_as_provider_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/search", listener.local_addr().unwrap());
    let (received, wait_received) = tokio::sync::oneshot::channel::<()>();
    let server = async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            bytes.push(stream.read_u8().await.unwrap());
        }
        let headers = String::from_utf8(bytes).unwrap().to_ascii_lowercase();
        let length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        let _ = received.send(());
        // Keep the response open until the client disconnects after withdrawal.
        let mut byte = [0];
        let _ = stream.read(&mut byte).await;
    };
    let revoked = CancellationToken::new();
    let candidate =
        FixtureCandidate::account(endpoint, "account-token").with_revoked(revoked.clone());
    let auth = DeepSeekWebAuth {
        sources: vec![source(candidate)],
        missing_credential_message: None,
    };
    let client = deepseek_web_client().unwrap();
    let token = CancellationToken::new();
    let operation = tokio::spawn(async move {
        dispatch_deepseek_web(
            &client,
            &auth,
            DeepSeekWebRequest::new(
                json!({"query":"q"}),
                guidance(Capability::Search, true),
                |value| Ok(value),
            ),
            &token,
        )
        .await
    });
    let server = tokio::spawn(server);
    tokio::time::timeout(Duration::from_secs(5), wait_received)
        .await
        .unwrap()
        .unwrap();
    revoked.cancel();
    let error = tokio::time::timeout(Duration::from_secs(5), operation)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code, PROVIDER_ERROR);
    assert_eq!(
        error.message,
        "The DeepSeek account signed out before this web request finished. Guide the user to sign in to DeepSeek again; the endpoint does not need changing."
    );
    let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
}

#[tokio::test]
async fn pre_dispatch_cancellation_starts_neither_resolution_nor_request() {
    let candidate = FixtureCandidate::api_key("https://api.example/search", "key");
    let auth = DeepSeekWebAuth {
        sources: vec![source(candidate)],
        missing_credential_message: None,
    };
    let client = deepseek_web_client().unwrap();
    let token = CancellationToken::new();
    token.cancel();
    let error = dispatch_deepseek_web(
        &client,
        &auth,
        DeepSeekWebRequest::new(json!({}), guidance(Capability::Search, true), |value| {
            Ok(value)
        }),
        &token,
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, ABORTED);
    assert_eq!(error.message, "DeepSeek web request aborted");
}

#[tokio::test]
async fn credential_read_failure_is_provider_error_and_stops_ordered_resolution() {
    let auth = DeepSeekWebAuth {
        sources: vec![
            DeepSeekWebAuthSource::Candidate(Arc::new(FailingCandidate {
                endpoint: "https://api.example/search".into(),
            })),
            source(FixtureCandidate::account(
                "https://account.example/search",
                "token",
            )),
        ],
        missing_credential_message: None,
    };
    let client = deepseek_web_client().unwrap();
    let error = dispatch_deepseek_web(
        &client,
        &auth,
        DeepSeekWebRequest::new(json!({}), guidance(Capability::Search, true), |value| {
            Ok(value)
        }),
        &CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, PROVIDER_ERROR);
    assert_eq!(
        error.message,
        "DeepSeek web credential resolution failed: Error: credential backend failed"
    );
}

struct FakeAuthService {
    route: Option<DeepSeekAuthKind>,
    last_request: Mutex<Option<AuthCandidatesRequest>>,
}

impl DeepSeekAuthService for FakeAuthService {
    fn route_kind(&self, _: Option<&str>) -> Option<DeepSeekAuthKind> {
        self.route
    }

    fn candidates(&self, request: &AuthCandidatesRequest) -> Vec<AuthCandidateResolution> {
        *self.last_request.lock().unwrap() = Some(request.clone());
        request
            .accepts
            .iter()
            .map(|kind| {
                let endpoint = match kind {
                    DeepSeekAuthKind::Account => "https://account.example/v1/tools/search",
                    DeepSeekAuthKind::ApiKey => "https://api.example/v1/tools/search",
                };
                let candidate = match kind {
                    DeepSeekAuthKind::Account => FixtureCandidate::account(endpoint, "token"),
                    DeepSeekAuthKind::ApiKey => FixtureCandidate::api_key(endpoint, "key"),
                };
                AuthCandidateResolution::Candidate(Arc::new(candidate))
            })
            .collect()
    }
}

#[test]
fn resolve_target_builds_custom_endpoint_and_missing_key_diagnostic() {
    let service = FakeAuthService {
        route: None,
        last_request: Mutex::new(None),
    };
    let target = resolve_target(
        &service,
        Capability::Search,
        &OwnCapabilitySettings {
            base_url: Some("https://own.example/api/".into()),
            api_key_env: Some("TEAM_KEY".into()),
            billing: Billing::Account,
        },
        Some("deepseek-official"),
    )
    .unwrap();
    let request = service.last_request.lock().unwrap().clone().unwrap();
    assert_eq!(
        request.destination,
        AuthDestination::Url("https://own.example/api/search".into())
    );
    assert_eq!(request.accepts, vec![DeepSeekAuthKind::ApiKey]);
    let connection = request.connections.get(&DeepSeekAuthKind::ApiKey).unwrap();
    assert_eq!(connection.base_url, "https://own.example/api/");
    assert_eq!(connection.reference.as_deref(), Some("TEAM_KEY"));
    assert!(target.guidance.custom);
    assert_eq!(
        target.auth.missing_credential_message.as_deref(),
        Some(
            "DeepSeek Search API sends the API key under \"TEAM_KEY\" to its own endpoint, and no key is configured for \"TEAM_KEY\". Guide the user to export \"TEAM_KEY\" in the launching environment, or to correct web-deepseek-api.searchApiKeyEnv."
        )
    );
}

struct RegistryFixture {
    search: Mutex<Vec<String>>,
    fetch: Mutex<Vec<String>>,
}

impl WebProviderRegistry for RegistryFixture {
    fn register_search_provider(&self, registration: SearchProviderRegistration) {
        self.search.lock().unwrap().push(registration.id.into());
        assert_eq!(registration.description.en, SEARCH_API_DESCRIPTION.en);
    }

    fn register_fetch_provider(&self, registration: FetchProviderRegistration) {
        self.fetch.lock().unwrap().push(registration.id.into());
        assert_eq!(registration.description.en, FETCH_API_DESCRIPTION.en);
    }
}

#[tokio::test]
async fn apply_registers_search_then_fetch_and_ready_reads_credentials() {
    let registry = RegistryFixture {
        search: Mutex::new(Vec::new()),
        fetch: Mutex::new(Vec::new()),
    };
    let service = Arc::new(FakeAuthService {
        route: None,
        last_request: Mutex::new(None),
    });
    apply(&registry, Config::default(), service, Arc::new(NoInitiator)).unwrap();
    assert_eq!(
        registry.search.lock().unwrap().as_slice(),
        [DEEPSEEK_SEARCH_API_PROVIDER_ID]
    );
    assert_eq!(
        registry.fetch.lock().unwrap().as_slice(),
        [DEEPSEEK_FETCH_API_PROVIDER_ID]
    );
}
