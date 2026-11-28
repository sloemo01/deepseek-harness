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
        Ok(self.webserver.render_index(html, &peer.0))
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
        match self
            .fallback
            .serve(&static_request, &peer, &renderer, &abort)
            .await
        {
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
