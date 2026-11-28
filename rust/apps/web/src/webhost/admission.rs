//! Browser admission, launch-token exchange, cookie verification, and API peer lifetimes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Response, StatusCode};
use axum::response::IntoResponse;
use dsh_api_gateway::units::u001::types::{
    CancelToken, Interactions, PeerScope, Principal, PrincipalKind,
};
use dsh_client_connection::units::u139a::{
    ConnectionTrustRequest as TrustFenceRequest, is_trusted_api_request,
};
use dsh_host_authentication_token::units::u010c::{
    ApiMuxAdmission, ApiPeerHandle, AuthenticatedPeer, AuthenticationTokenError,
    AuthenticationTokenRuntime, CapturedResponse, Config as AuthenticationConfig,
    ConnectionIndexRequest, ConnectionInteractions, CredentialProviderFacade, PeerId, ProcessOwner,
    RequestHeaders,
};
use dsh_host_webserver::units::u007c::WebPeer;

use super::{WebHostConfig, WebHostState, captured_response};

pub fn headers_vec(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_ascii_lowercase(), value.to_owned()))
        })
        .collect()
}

fn request_headers(headers: &HeaderMap) -> RequestHeaders {
    let mut out = RequestHeaders::new();
    for (name, value) in headers_vec(headers) {
        if let Some(existing) = out.get(&name).map(str::to_owned) {
            out.insert(name, format!("{existing}, {value}"));
        } else {
            out.insert(name, value);
        }
    }
    out
}

fn fence_request(method: &Method, target: &str, headers: &HeaderMap) -> TrustFenceRequest {
    TrustFenceRequest {
        headers: headers_vec(headers).into_iter().collect(),
        method: Some(method.as_str().to_owned()),
        url: Some(target.to_owned()),
        aborted: false,
        socket_destroyed: false,
    }
}

fn auth_request(method: &Method, target: &str, headers: &HeaderMap) -> ConnectionIndexRequest {
    ConnectionIndexRequest {
        headers: request_headers(headers),
        signal_aborted: false,
        socket_destroyed: false,
        method: Some(method.as_str().to_owned()),
        url: Some(target.to_owned()),
    }
}

/// One admitted Remote identity pinned for a unary call or an entire mux
/// upgrade. `web` is the integrated webserver facade over the same identity.
#[derive(Clone)]
pub struct AdmittedPeer {
    pub gateway: PeerScope,
    pub web: WebPeer,
    pub api: Option<Arc<ApiPeerBinding>>,
}

pub struct ApiPeerBinding {
    pub handle: Arc<ApiPeerHandle>,
    pub gateway: PeerScope,
    pub web: WebPeer,
}

/// Composition owner. Cryptography, cookie serialization, launch-token
/// comparison, audience binding, and retention live in
/// `dsh-host-authentication-token`; this type maps its authenticated facts to
/// canonical Gateway peers and owns API peer/socket lifetime ordering.
pub struct AdmissionController {
    runtime: tokio::sync::Mutex<AuthenticationTokenRuntime>,
    secure: bool,
    trusted_hosts: Vec<String>,
    bind_host: String,
    browser: AdmittedPeer,
    api_peers: Mutex<HashMap<String, Arc<ApiPeerBinding>>>,
}

impl AdmissionController {
    pub async fn create(
        config: &WebHostConfig,
        process_owner: &ProcessOwner,
        credentials: &dyn CredentialProviderFacade,
    ) -> Result<Arc<Self>, AuthenticationTokenError> {
        let runtime = AuthenticationTokenRuntime::create(
            process_owner,
            credentials,
            AuthenticationConfig::resolve(Some(config.cookie_max_age_days))?,
        )
        .await?;
        Ok(Self::from_runtime(config, runtime))
    }

    pub fn from_runtime(config: &WebHostConfig, runtime: AuthenticationTokenRuntime) -> Arc<Self> {
        let gateway = PeerScope::owner();
        let web = WebPeer {
            id: gateway.id.clone(),
            signal: tokio_util::sync::CancellationToken::new(),
        };
        Arc::new(Self {
            runtime: tokio::sync::Mutex::new(runtime),
            secure: config.secure_cookies,
            trusted_hosts: config.trusted_hosts.clone(),
            bind_host: config.bind.ip().to_string(),
            browser: AdmittedPeer {
                gateway,
                web,
                api: None,
            },
            api_peers: Mutex::new(HashMap::new()),
        })
    }

    pub fn browser_peer(&self) -> AdmittedPeer {
        self.browser.clone()
    }

    /// DNS-rebinding/cross-site fence shared by resources, unary calls, and upgrades.
    pub fn is_trusted(&self, method: &Method, target: &str, headers: &HeaderMap) -> bool {
        is_trusted_api_request(
            &fence_request(method, target, headers),
            &self.trusted_hosts,
            Some(&self.bind_host),
        )
    }

    /// Authorize the index/token path. A non-Ok response is already complete
    /// and must be returned without touching the body or logging its token.
    pub async fn authorize_index(
        &self,
        method: &Method,
        target: &str,
        headers: &HeaderMap,
    ) -> Result<AdmittedPeer, Response<Body>> {
        let request = auth_request(method, target, headers);
        let mut captured = CapturedResponse::default();
        let runtime = self.runtime.lock().await;
        match runtime
            .auth()
            .authorize_index(&request, &mut captured, self.secure)
        {
            Ok(true) => Ok(self.browser_peer()),
            Ok(false) => Err(captured_response(captured)),
            Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR.into_response()),
        }
    }

    /// Authenticate a unary `/api` request. Browser cookies identify the one
    /// owner peer; API cookies identify only a currently live independent peer.
    pub async fn authenticate_api(
        &self,
        method: &Method,
        target: &str,
        headers: &HeaderMap,
    ) -> Result<AdmittedPeer, Response<Body>> {
        let request = auth_request(method, target, headers);
        let authenticated = {
            let runtime = self.runtime.lock().await;
            runtime.authenticate(&request, self.secure)
        };
        match authenticated {
            Some(AuthenticatedPeer::Owner) => Ok(self.browser_peer()),
            Some(AuthenticatedPeer::Api(handle)) => {
                let id = handle.id().as_str().to_owned();
                let binding = self
                    .api_peers
                    .lock()
                    .expect("api peer mutex poisoned")
                    .get(&id)
                    .cloned();
                match binding.filter(|binding| Arc::ptr_eq(&binding.handle, &handle)) {
                    Some(binding) => Ok(AdmittedPeer {
                        gateway: binding.gateway.clone(),
                        web: binding.web.clone(),
                        api: Some(binding),
                    }),
                    None => Err(unauthorized()),
                }
            }
            None => Err(unauthorized()),
        }
    }

    /// Authenticate and commit the one-active-socket API mux admission.
    pub async fn admit_mux_upgrade(
        &self,
        method: &Method,
        target: &str,
        headers: &HeaderMap,
    ) -> Result<AdmittedPeer, Response<Body>> {
        let peer = self.authenticate_api(method, target, headers).await?;
        let Some(api) = peer.api.clone() else {
            return Ok(peer);
        };
        let request = auth_request(method, target, headers);
        let mut runtime = self.runtime.lock().await;
        let decision = runtime
            .admit_api_mux_upgrade(&request, Some(&api.handle), self.secure)
            .unwrap_or(ApiMuxAdmission::DestroySocket);
        match decision {
            ApiMuxAdmission::Admit => {
                runtime.guard_mut().socket_connected(api.handle.clone());
                Ok(peer)
            }
            ApiMuxAdmission::Delegate => Ok(peer),
            ApiMuxAdmission::Conflict => Err((
                StatusCode::CONFLICT,
                [(axum::http::header::CONNECTION, "close")],
                "conflict",
            )
                .into_response()),
            ApiMuxAdmission::DestroySocket => Err(unauthorized()),
        }
    }

    /// Release the API socket in the oracle order: synchronous credential
    /// revocation first, then cancellation/disposal, then ownership cleanup.
    pub async fn release_api_socket(&self, api: &Arc<ApiPeerBinding>) {
        let mut runtime = self.runtime.lock().await;
        if runtime.guard_mut().begin_socket_release(&api.handle) {
            api.handle.abort();
            api.gateway.signal.cancel("peer left");
            api.web.signal.cancel();
            runtime.guard_mut().complete_socket_release(&api.handle);
        }
        self.api_peers
            .lock()
            .expect("api peer mutex poisoned")
            .remove(api.handle.id().as_str());
    }

    pub async fn shutdown(&self) {
        let peers = {
            let mut runtime = self.runtime.lock().await;
            runtime.guard_mut().begin_shutdown()
        };
        for peer in peers {
            let api = self
                .api_peers
                .lock()
                .expect("api peer mutex poisoned")
                .get(peer.id().as_str())
                .cloned();
            if let Some(api) = api {
                peer.abort();
                api.gateway.signal.cancel("host shutdown");
                api.web.signal.cancel();
                let mut runtime = self.runtime.lock().await;
                runtime.guard_mut().complete_socket_release(&peer);
            }
        }
        self.browser.gateway.signal.cancel("host shutdown");
        self.browser.web.signal.cancel();
    }
}

fn unauthorized() -> Response<Body> {
    (
        StatusCode::UNAUTHORIZED,
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        "unauthorized",
    )
        .into_response()
}

fn gateway_interactions(interactions: ConnectionInteractions) -> Interactions {
    match interactions {
        ConnectionInteractions::Answer => Interactions::Answer,
        ConnectionInteractions::None => Interactions::None,
    }
}

fn owner_principal() -> Principal {
    Principal {
        kind: PrincipalKind::Owner,
        id: None,
    }
}

/// `/connect` exchanges the launch token for an authority-scoped API cookie.
/// Peer registration happens inside the authentication runtime before that
/// cookie is serialized into the response.
pub async fn handle_connect(
    State(state): State<Arc<WebHostState>>,
    method: Method,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response<Body> {
    let Some(admission) = state.admission().cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let target = uri
        .path_and_query()
        .map(|value| value.as_str().to_owned())
        .unwrap_or_else(|| uri.path().to_owned());
    if !admission.is_trusted(&method, &target, &headers) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let request = auth_request(&method, &target, &headers);
    let mut captured = CapturedResponse::default();
    let mut runtime = admission.runtime.lock().await;
    let api_peers = &admission.api_peers;
    let result = runtime.authorize_connect(
        &request,
        &mut captured,
        admission.secure,
        false,
        move |interactions| {
            let id = uuid::Uuid::new_v4().to_string();
            let gateway = PeerScope::with_id(
                id.clone(),
                owner_principal(),
                gateway_interactions(interactions),
                CancelToken::new(),
            );
            let web = WebPeer {
                id: id.clone(),
                signal: tokio_util::sync::CancellationToken::new(),
            };
            let handle = Arc::new(ApiPeerHandle::new(PeerId::new(id.clone()), interactions));
            let binding = Arc::new(ApiPeerBinding {
                handle: handle.clone(),
                gateway,
                web,
            });
            api_peers
                .lock()
                .expect("api peer mutex poisoned")
                .insert(id, binding);
            handle
        },
    );
    drop(runtime);
    match result {
        Ok(()) => captured_response(captured),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderValue, header};
    use dsh_host_authentication_token::units::u010c::{
        Config as AuthConfig, InMemoryCredentialProvider,
    };

    async fn controller() -> Arc<AdmissionController> {
        let config = WebHostConfig::ephemeral();
        let credentials = InMemoryCredentialProvider::default();
        let runtime = AuthenticationTokenRuntime::create(
            &ProcessOwner::new(),
            &credentials as &dyn CredentialProviderFacade,
            AuthConfig::default(),
        )
        .await
        .unwrap();
        AdmissionController::from_runtime(&config, runtime)
    }

    #[tokio::test]
    async fn wrong_origin_websocket_upgrade_is_denied_by_trust_fence() {
        let admission = controller().await;
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static("127.0.0.1:3080"));
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://evil.example"),
        );
        assert!(!admission.is_trusted(&Method::GET, "/api/remote.mux", &headers));

        let mut matching = HeaderMap::new();
        matching.insert(header::HOST, HeaderValue::from_static("127.0.0.1:3080"));
        matching.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:3080"),
        );
        assert!(admission.is_trusted(&Method::GET, "/api/remote.mux", &matching));
    }
}
