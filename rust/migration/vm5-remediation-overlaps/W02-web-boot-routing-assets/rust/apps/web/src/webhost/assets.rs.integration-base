//! Static Rust/WASM dist composition through the integrated fallback owner.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, Request, Response, StatusCode};
use dsh_host_frontend_static::units::u009b::{
    AbortSignal, AuthRequirement, Config as StaticConfig, FallbackResource, IndexRenderer, Method,
    NeverAbort, PeerScope as StaticPeerScope, ServeError, StaticRequest,
};
use dsh_host_webserver::units::u007c::{
    RegistrationGuard, WebAuthPolicy, WebAuthenticationRule, WebPeer, WebResourceRequest,
    WebServer, resource,
};
use url::Url;

use super::WebHostState;

/// Installed fallback seat and resource facade.
pub struct InstalledAssetService {
    pub service: Arc<AssetService>,
    pub seat: RegistrationGuard,
}

/// Static fallback facade. The file protocol remains owned by
/// `dsh-host-frontend-static`; this service only adapts it to the integrated
/// webserver's resource closure and keeps its registration seat alive.
pub struct AssetService {
    fallback: FallbackResource,
    webserver: Arc<WebServer>,
}

struct StaticPeer(WebPeer);

impl StaticPeerScope for StaticPeer {
    fn is_disposed(&self) -> bool {
        self.0.signal.is_cancelled()
    }
}

struct WebIndexRenderer {
    webserver: Arc<WebServer>,
}

impl IndexRenderer<StaticPeer> for WebIndexRenderer {
    fn render_index(
        &self,
        html: &str,
        peer: &StaticPeer,
    ) -> Result<String, dsh_prelude::anyhow::Error> {
        // The Rust/WASM product has no handwritten JavaScript bootstrap. The
        // legacy webserver renderer appends one even for an empty injection
        // table, so an empty table is passed through unchanged here. Nonempty
        // extension tables retain the integrated webserver semantics.
        if self.webserver.collect_index_injections(&peer.0).is_empty() {
            Ok(self.webserver.apply_index_taps(html))
        } else {
            Ok(self.webserver.render_index(html, &peer.0))
        }
    }
}

struct RequestAbort {
    token: Option<tokio_util::sync::CancellationToken>,
}

impl AbortSignal for RequestAbort {
    fn is_aborted(&self) -> bool {
        self.token
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
    }
}

fn placeholder_url(target: &str) -> Result<Url, ServeError> {
    if target.starts_with("http://") || target.starts_with("https://") {
        Url::parse(target).map_err(|_| ServeError::MalformedPathEscape)
    } else {
        let path = if target.starts_with('/') {
            target.to_owned()
        } else {
            format!("/{target}")
        };
        Url::parse(&format!("http://web.invalid{path}"))
            .map_err(|_| ServeError::MalformedPathEscape)
    }
}

fn static_request(request: &WebResourceRequest) -> Result<StaticRequest, ServeError> {
    Ok(StaticRequest {
        method: Method::new(&request.method),
        url: placeholder_url(&request.url)?,
        headers: request.headers.clone(),
    })
}

fn serve_error_response(error: ServeError) -> dsh_host_webserver::units::u007c::WebResponse {
    let status = match error {
        ServeError::MalformedPathEscape => 400,
        ServeError::RequestAborted | ServeError::PeerDisposed => 499,
        ServeError::Render(_) | ServeError::Io(_) => 500,
    };
    dsh_host_webserver::units::u007c::WebResponse::empty(status)
}

impl AssetService {
    /// Install the sole fallback seat. The selector is the static owner's
    /// exact authentication classification; asset bytes and index rendering
    /// likewise remain in that owner.
    pub fn install(
        webserver: Arc<WebServer>,
        dist_index: String,
    ) -> Result<InstalledAssetService, String> {
        let fallback = FallbackResource::new(StaticConfig { dist_index });
        let service = Arc::new(Self {
            fallback: fallback.clone(),
            webserver: webserver.clone(),
        });
        let selector = {
            let fallback = fallback.clone();
            std::sync::Arc::new(
                move |request: &dsh_host_webserver::units::u007c::WebAuthRequest| {
                    let Ok(url) = placeholder_url(&request.url) else {
                        return WebAuthPolicy::Deny;
                    };
                    match fallback.authorization(&url) {
                        Ok(AuthRequirement::Required) => WebAuthPolicy::Required,
                        Ok(AuthRequirement::Anonymous) => WebAuthPolicy::Anonymous,
                        Err(_) => WebAuthPolicy::Deny,
                    }
                },
            )
        };
        let resource_service = service.clone();
        let resource = resource(move |request, peer| {
            let service = resource_service.clone();
            async move { service.serve_web(request, peer).await }
        });
        let seat = webserver
            .register_fallback(resource, WebAuthenticationRule::Selector(selector))
            .map_err(|error| error.to_string())?;
        Ok(InstalledAssetService { service, seat })
    }

    pub fn authorization_for(&self, target: &str) -> Result<AuthRequirement, ServeError> {
        self.fallback.authorization(&placeholder_url(target)?)
    }

    async fn serve_web(
        &self,
        request: WebResourceRequest,
        peer: Option<WebPeer>,
    ) -> dsh_host_webserver::units::u007c::WebResponse {
        let static_request = match static_request(&request) {
            Ok(request) => request,
            Err(error) => return serve_error_response(error),
        };
        let peer = StaticPeer(peer.unwrap_or_else(|| WebPeer {
            id: "static-anonymous".into(),
            signal: tokio_util::sync::CancellationToken::new(),
        }));
        let renderer = WebIndexRenderer {
            webserver: self.webserver.clone(),
        };
        let abort = RequestAbort {
            token: request.signal.clone(),
        };
        let outcome = self
            .fallback
            .serve(&static_request, &peer, &renderer, &abort)
            .await;
        match outcome {
            Ok(response) => dsh_host_webserver::units::u007c::WebResponse {
                status: response.status,
                status_text: None,
                headers: response.headers,
                body: response.body,
            },
            Err(error) => serve_error_response(error),
        }
    }
}

fn web_response(response: dsh_host_webserver::units::u007c::WebResponse) -> Response<Body> {
    let status = StatusCode::from_u16(response.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut builder = Response::builder().status(status);
    for (name, value) in response.headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::try_from(name.as_str()),
            HeaderValue::from_str(&value),
        ) {
            builder = builder.header(name, value);
        }
    }
    builder
        .body(Body::from(response.body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

use axum::response::IntoResponse;

/// Axum fallback seam. Transport-independent matching, method behavior,
/// traversal rejection, MIME, ETag, HEAD, and index rendering all happen in
/// the integrated webserver/static owners.
pub async fn handle(
    State(state): State<Arc<WebHostState>>,
    request: Request<Body>,
) -> Response<Body> {
    let Some(admission) = state.admission().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(assets) = state.assets().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (parts, body) = request.into_parts();
    let target = parts
        .uri
        .path_and_query()
        .map(|value| value.as_str().to_owned())
        .unwrap_or_else(|| parts.uri.path().to_owned());
    if !admission.is_trusted(&parts.method, &target, &parts.headers) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }

    let auth_requirement = match assets.authorization_for(&target) {
        Ok(requirement) => requirement,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let peer = match auth_requirement {
        AuthRequirement::Required => {
            match admission
                .authorize_index(&parts.method, &target, &parts.headers)
                .await
            {
                Ok(peer) => peer,
                Err(response) => return response,
            }
        }
        AuthRequirement::Anonymous => admission.browser_peer(),
    };
    let web_request = WebResourceRequest {
        method: parts.method.as_str().to_owned(),
        url: target,
        headers: super::admission::headers_vec(&parts.headers),
        body: Vec::new(),
        signal: None,
    };
    drop(body);
    match state.webserver().read_resource(web_request, peer.web).await {
        Ok(response) => web_response(response),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

// Keep this facade referenced in typechecking when no request signal exists.
#[allow(dead_code)]
fn never_aborted() -> NeverAbort {
    NeverAbort
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webhost::admission::AdmissionController;
    use crate::webhost::{WebHostConfig, WebHostState, router};
    use axum::body::to_bytes;
    use axum::http::header;
    use dsh_host_authentication_token::units::u010c::{
        AuthenticationTokenRuntime, Config as AuthConfig, CredentialProviderFacade,
        InMemoryCredentialProvider, ProcessOwner,
    };
    use std::path::PathBuf;
    use tower::Service;

    struct Dist(PathBuf);

    impl Dist {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "dsh-webhost-assets-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join("index.html"), "<head></head><body>shell</body>").unwrap();
            std::fs::write(root.join("client-12345678_bg.wasm"), b"\0asm").unwrap();
            std::fs::write(root.join("app.js"), "export {}").unwrap();
            Self(root)
        }
    }

    impl Drop for Dist {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Fixture {
        router: Router,
        launch_target: String,
        _dist: Dist,
    }

    use axum::Router;

    async fn fixture() -> Fixture {
        let dist = Dist::new();
        let mut config = WebHostConfig::ephemeral();
        config.dist_index = Some(dist.0.join("index.html").to_string_lossy().into_owned());
        let credentials = InMemoryCredentialProvider::default();
        let runtime = AuthenticationTokenRuntime::create(
            &ProcessOwner::new(),
            &credentials as &dyn CredentialProviderFacade,
            AuthConfig::default(),
        )
        .await
        .unwrap();
        let launch = runtime.entry_url("http://127.0.0.1:3080").unwrap().url;
        let launch = Url::parse(&launch).unwrap();
        let launch_target = format!(
            "{}{}",
            launch.path(),
            launch
                .query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default()
        );
        let admission = AdmissionController::from_runtime(&config, runtime);
        let state = WebHostState::with_admission(config, None, Some(admission)).unwrap();
        Fixture {
            router: router(state),
            launch_target,
            _dist: dist,
        }
    }

    fn get(path: &str) -> Request<Body> {
        Request::builder()
            .uri(path)
            .header(header::HOST, "127.0.0.1:3080")
            .body(Body::empty())
            .unwrap()
    }

    fn cookie_pair(set_cookie: &str) -> &str {
        set_cookie.split(';').next().unwrap()
    }

    #[tokio::test]
    async fn launch_token_redirects_to_cookie_authenticated_index() {
        let Fixture {
            mut router,
            launch_target,
            _dist,
        } = fixture().await;

        let unauthenticated = router.call(get("/")).await.unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let exchange = router.call(get(&launch_target)).await.unwrap();
        assert_eq!(exchange.status(), StatusCode::SEE_OTHER);
        assert_eq!(exchange.headers()[header::LOCATION], "./");
        assert!(
            !exchange.headers()[header::LOCATION]
                .to_str()
                .unwrap()
                .contains("token=")
        );
        let set_cookie = exchange
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .next()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        let body = to_bytes(exchange.into_body(), 4096).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("token="));

        let mut authenticated = get("/");
        authenticated.headers_mut().insert(
            header::COOKIE,
            HeaderValue::from_str(cookie_pair(&set_cookie)).unwrap(),
        );
        let index = router.call(authenticated).await.unwrap();
        assert_eq!(index.status(), StatusCode::OK);
        assert_eq!(
            index.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        assert_eq!(index.headers()[header::CACHE_CONTROL], "no-cache");
        assert!(index.headers().contains_key("content-security-policy"));
        assert_eq!(index.headers()["x-content-type-options"], "nosniff");
        let html = to_bytes(index.into_body(), 4096).await.unwrap();
        let html = String::from_utf8_lossy(&html);
        assert!(html.contains("<base href=\"./\">"));
        assert!(!html.contains("__DSH_BOOT_READY__"));
    }

    #[tokio::test]
    async fn anonymous_assets_keep_static_security_and_method_semantics() {
        let Fixture {
            mut router, _dist, ..
        } = fixture().await;
        let wasm = router.call(get("/client-12345678_bg.wasm")).await.unwrap();
        assert_eq!(wasm.status(), StatusCode::OK);
        assert_eq!(wasm.headers()[header::CONTENT_TYPE], "application/wasm");
        assert_eq!(
            wasm.headers()[header::CACHE_CONTROL],
            "public, max-age=31536000, immutable"
        );
        assert!(
            wasm.headers()[header::ETAG]
                .to_str()
                .unwrap()
                .starts_with("W/")
        );

        let traversal = router.call(get("/..%2f..%2foutside")).await.unwrap();
        assert_eq!(traversal.status(), StatusCode::FORBIDDEN);
        let missing = router.call(get("/missing.js")).await.unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let post = Request::builder()
            .method("POST")
            .uri("/app.js")
            .header(header::HOST, "127.0.0.1:3080")
            .body(Body::empty())
            .unwrap();
        let post = router.call(post).await.unwrap();
        assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(post.headers()[header::ALLOW], "GET, HEAD");
    }

    #[tokio::test]
    async fn cross_site_origin_is_denied_before_authentication() {
        let Fixture {
            mut router, _dist, ..
        } = fixture().await;
        let mut request = get("/");
        request.headers_mut().insert(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.example"),
        );
        let response = router.call(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let mut cross_site = get("/client-12345678_bg.wasm");
        cross_site
            .headers_mut()
            .insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        let response = router.call(cross_site).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}
