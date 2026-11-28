//! Composition behavior from `index.ts`, expressed against narrow local Host facades.
//!
//! The connection and webserver crates are separate migration lanes and do not yet expose
//! Rust service APIs. This module therefore owns the exact admission, peer-registration,
//! revocation, conflict, and shutdown state transitions in a transport-independent form;
//! integration adapts real Peer/socket objects to [`ApiPeerHandle`] and the action enums.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use url::Url;

use super::browser_auth::{BrowserAuth, ProcessOwner};
use super::types::{
    AuthenticationTokenError, Config, ConnectionIndexRequest, ConnectionIndexResponse,
    ConnectionInteractions, ConnectionTrustRequest, CredentialProviderFacade, PeerId,
};

/// Exact raw HTTP response written into a second live socket for one API peer.
pub const API_MUX_CONFLICT_RESPONSE: &str = concat!(
    "HTTP/1.1 409 Conflict\r\n",
    "Connection: close\r\n",
    "Content-Type: text/plain; charset=utf-8\r\n",
    "Content-Length: 8\r\n",
    "\r\n",
    "conflict",
);

/// Transport-independent identity of one API peer.
///
/// TypeScript compares Peer object identity, not merely its id. Integration must keep one
/// `Arc` per real Peer so `Arc::ptr_eq` preserves that distinction.
#[derive(Debug)]
pub struct ApiPeerHandle {
    id: PeerId,
    interactions: ConnectionInteractions,
    aborted: AtomicBool,
}

impl ApiPeerHandle {
    pub fn new(id: PeerId, interactions: ConnectionInteractions) -> Self {
        Self {
            id,
            interactions,
            aborted: AtomicBool::new(false),
        }
    }

    pub fn id(&self) -> &PeerId {
        &self.id
    }

    pub fn interactions(&self) -> ConnectionInteractions {
        self.interactions
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }
}

/// Authentication result before the connection lane substitutes its real owner Peer.
#[derive(Clone, Debug)]
pub enum AuthenticatedPeer {
    /// The singleton owner peer created once by the token plugin.
    Owner,
    /// A live independent API operator peer.
    Api(Arc<ApiPeerHandle>),
}

#[derive(Debug)]
struct SocketRecord {
    peer: Arc<ApiPeerHandle>,
    release_started: bool,
}

/// Owner of live API peers and their one-active-socket guarantee.
///
/// Revocation is deliberately synchronous and precedes asynchronous transport/peer cleanup,
/// matching the ordering requirement in the TypeScript implementation.
pub struct ApiMuxGuard {
    active: bool,
    api_peers: HashMap<PeerId, Arc<ApiPeerHandle>>,
    sockets: HashMap<usize, SocketRecord>,
}

fn peer_key(peer: &Arc<ApiPeerHandle>) -> usize {
    Arc::as_ptr(peer) as usize
}

impl Default for ApiMuxGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiMuxGuard {
    pub fn new() -> Self {
        Self {
            active: true,
            api_peers: HashMap::new(),
            sockets: HashMap::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Register the peer before exposing its signed credential to the network.
    pub fn register_api_peer(&mut self, peer: Arc<ApiPeerHandle>) {
        self.api_peers.insert(peer.id().clone(), peer);
    }

    /// Remove this peer's credential registration. Peer ids are unique in the connection
    /// seam; like the TypeScript `Map.delete(peer.id)`, disposal revokes the id unconditionally.
    pub fn peer_disposed(&mut self, peer: &Arc<ApiPeerHandle>) -> bool {
        self.api_peers.remove(peer.id()).is_some()
    }

    pub fn live_peer(&self, id: &PeerId) -> Option<Arc<ApiPeerHandle>> {
        self.api_peers.get(id).cloned()
    }

    pub fn is_same_live_peer(&self, peer: &Arc<ApiPeerHandle>) -> bool {
        self.api_peers
            .get(peer.id())
            .is_some_and(|current| Arc::ptr_eq(current, peer))
    }

    pub fn has_socket(&self, peer: &Arc<ApiPeerHandle>) -> bool {
        self.sockets
            .get(&peer_key(peer))
            .is_some_and(|record| Arc::ptr_eq(&record.peer, peer))
    }

    /// Commit socket ownership before event listeners or downstream upgrade handling can fail.
    pub fn socket_connected(&mut self, peer: Arc<ApiPeerHandle>) {
        let key = peer_key(&peer);
        self.sockets.insert(
            key,
            SocketRecord {
                peer,
                release_started: false,
            },
        );
    }

    /// Start the idempotent release transition. The first call revokes the signed credential
    /// immediately; later calls only report that cleanup is already owned.
    pub fn begin_socket_release(&mut self, peer: &Arc<ApiPeerHandle>) -> bool {
        self.api_peers.remove(peer.id());
        let Some(record) = self.sockets.get_mut(&peer_key(peer)) else {
            return false;
        };
        if !Arc::ptr_eq(&record.peer, peer) || record.release_started {
            return false;
        }
        record.release_started = true;
        true
    }

    /// Complete asynchronous close/dispose cleanup and remove the socket ownership record.
    pub fn complete_socket_release(&mut self, peer: &Arc<ApiPeerHandle>) {
        if self
            .sockets
            .get(&peer_key(peer))
            .is_some_and(|record| Arc::ptr_eq(&record.peer, peer) && record.release_started)
        {
            self.sockets.remove(&peer_key(peer));
        }
    }

    /// Deactivate admission, revoke every API credential, and return owned sockets. Release
    /// remains idempotent: the transport adapter destroys those sockets and awaits close plus
    /// peer disposal before calling [`Self::complete_socket_release`].
    pub fn begin_shutdown(&mut self) -> Vec<Arc<ApiPeerHandle>> {
        self.active = false;
        self.api_peers.clear();
        let peers: Vec<Arc<ApiPeerHandle>> = self
            .sockets
            .values()
            .map(|record| record.peer.clone())
            .collect();
        for record in self.sockets.values_mut() {
            record.release_started = true;
        }
        peers
    }
}

/// Result of the root-request waterfall hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexRouteAction {
    /// The request/response was already closed; no response or delegation occurs.
    Halt,
    /// This plugin does not own the request and the next webserver listener must run.
    Delegate,
    /// Token authentication completed the response.
    Handled,
}

/// Entry pushed to `webserver/entry-url`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryUrlContribution {
    pub label: String,
    pub url: String,
    pub open: bool,
}

/// Admission decision for an `/api/remote.mux` upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiMuxAdmission {
    /// Continue the webserver upgrade waterfall.
    Delegate,
    /// Destroy the socket without a response.
    DestroySocket,
    /// Write [`API_MUX_CONFLICT_RESPONSE`] and close the socket.
    Conflict,
    /// This guard may take ownership of the socket for the admitted API peer.
    Admit,
}

/// Token-authentication runtime state and routing decisions from the TypeScript plugin body.
pub struct AuthenticationTokenRuntime {
    auth: BrowserAuth,
    guard: ApiMuxGuard,
}

impl AuthenticationTokenRuntime {
    pub fn new(auth: BrowserAuth) -> Self {
        Self {
            auth,
            guard: ApiMuxGuard::new(),
        }
    }

    /// Runtime initialization shared by the plugin body: create or load the durable signing
    /// secret and retain one process launch token before any request admission is registered.
    pub async fn create(
        process_owner: &ProcessOwner,
        credentials: &dyn CredentialProviderFacade,
        config: Config,
    ) -> Result<Self, AuthenticationTokenError> {
        BrowserAuth::create(process_owner, credentials, config.cookie_max_age_days)
            .await
            .map(Self::new)
    }

    pub fn auth(&self) -> &BrowserAuth {
        &self.auth
    }

    pub fn guard(&self) -> &ApiMuxGuard {
        &self.guard
    }

    pub fn guard_mut(&mut self) -> &mut ApiMuxGuard {
        &mut self.guard
    }

    /// Registered `connection.authentication` behavior: browser cookies identify the owner;
    /// API cookies identify only a currently live API peer and never revive one.
    pub fn authenticate(
        &self,
        request: &ConnectionTrustRequest,
        secure: bool,
    ) -> Option<AuthenticatedPeer> {
        if self.auth.is_authenticated(request, secure) {
            return Some(AuthenticatedPeer::Owner);
        }
        let id = self.auth.authenticate_api(request, secure)?;
        self.guard.live_peer(&id).map(AuthenticatedPeer::Api)
    }

    /// Contribution to `webserver/entry-url`: exact label, authenticated URL, and open flag.
    pub fn entry_url(
        &self,
        base_url: &str,
    ) -> Result<EntryUrlContribution, AuthenticationTokenError> {
        Ok(EntryUrlContribution {
            label: "dsh web".to_owned(),
            url: self.auth.authenticated_url(base_url)?,
            open: true,
        })
    }

    /// Root-request waterfall behavior for URLs carrying `token`; all other requests delegate.
    pub fn route_index_request(
        &self,
        request: &ConnectionIndexRequest,
        response: &mut dyn ConnectionIndexResponse,
        secure: bool,
        response_destroyed: bool,
    ) -> Result<IndexRouteAction, AuthenticationTokenError> {
        if request.socket_destroyed || response_destroyed || request.signal_aborted {
            return Ok(IndexRouteAction::Halt);
        }
        if !self.guard.is_active() {
            return Ok(IndexRouteAction::Delegate);
        }
        let base = Url::parse("http://dsh.invalid/").expect("fixed URL base is valid");
        let url = base.join(request.url.as_deref().unwrap_or("/"))?;
        if url.path() != "/" || !url.query_pairs().any(|(name, _)| name == "token") {
            return Ok(IndexRouteAction::Delegate);
        }
        self.auth.authorize_index(request, response, secure)?;
        Ok(IndexRouteAction::Handled)
    }

    /// Exact `/connect` route behavior. `create_peer` must construct the real independent
    /// Peer; this method registers it synchronously before the credential cookie is exposed.
    pub fn authorize_connect(
        &mut self,
        request: &ConnectionIndexRequest,
        response: &mut dyn ConnectionIndexResponse,
        secure: bool,
        response_destroyed: bool,
        create_peer: impl FnOnce(ConnectionInteractions) -> Arc<ApiPeerHandle>,
    ) -> Result<(), AuthenticationTokenError> {
        if request.socket_destroyed || response_destroyed || request.signal_aborted {
            return Ok(());
        }
        if !self.guard.is_active() {
            response.write_head(401, None);
            response.end(Some("unauthorized"));
            return Ok(());
        }
        self.auth
            .authorize_connect(request, response, secure, |interactions| {
                let peer = create_peer(interactions);
                let id = peer.id().clone();
                self.guard.register_api_peer(peer);
                id
            })?;
        Ok(())
    }

    /// Initial `/api/remote.mux` upgrade admission decision, before socket ownership is committed.
    pub fn admit_api_mux_upgrade(
        &self,
        request: &ConnectionTrustRequest,
        admitted_peer: Option<&Arc<ApiPeerHandle>>,
        secure: bool,
    ) -> Result<ApiMuxAdmission, AuthenticationTokenError> {
        let Some(peer) = admitted_peer else {
            return Ok(ApiMuxAdmission::Delegate);
        };
        let base = Url::parse("http://dsh.invalid/").expect("fixed URL base is valid");
        let url = base.join(request.url.as_deref().unwrap_or("/"))?;
        if url.path() != "/api/remote.mux" {
            return Ok(ApiMuxAdmission::Delegate);
        }
        if !self.guard.is_same_live_peer(peer) {
            if self.auth.authenticate_api(request, secure).as_ref() == Some(peer.id()) {
                return Ok(ApiMuxAdmission::DestroySocket);
            }
            return Ok(ApiMuxAdmission::Delegate);
        }
        if !self.guard.is_active() || peer.is_aborted() {
            return Ok(ApiMuxAdmission::DestroySocket);
        }
        if self.guard.has_socket(peer) {
            return Ok(ApiMuxAdmission::Conflict);
        }
        Ok(ApiMuxAdmission::Admit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u010c::types::{
        CapturedResponse, ConnectionIndexRequest, CredentialProviderFacade,
        InMemoryCredentialProvider,
    };
    use crate::units::u010c::{BrowserAuth, ProcessOwner};

    const NOW: i64 = 1_792_243_200_000;

    async fn runtime() -> AuthenticationTokenRuntime {
        let credentials = InMemoryCredentialProvider::default();
        let auth = BrowserAuth::create_with_clock(
            &ProcessOwner::new(),
            &credentials as &dyn CredentialProviderFacade,
            30,
            Arc::new(|| NOW),
        )
        .await
        .unwrap();
        AuthenticationTokenRuntime::new(auth)
    }

    fn path_and_query(url: &str) -> String {
        let url = Url::parse(url).unwrap();
        format!(
            "{}{}",
            url.path(),
            url.query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default()
        )
    }

    fn cookie_pair(set_cookie: &str) -> &str {
        set_cookie.split(';').next().unwrap()
    }

    #[tokio::test]
    async fn entry_url_and_index_routing_match_plugin_contract() {
        let runtime = runtime().await;
        let entry = runtime
            .entry_url("https://gateway.example/tools/dsh/")
            .unwrap();
        assert_eq!(entry.label, "dsh web");
        assert!(entry.open);
        let url = Url::parse(&entry.url).unwrap();
        assert_eq!(url.path(), "/tools/dsh/");
        assert!(url.query_pairs().any(|(name, _)| name == "token"));

        let mut response = CapturedResponse::default();
        assert_eq!(
            runtime
                .route_index_request(
                    &ConnectionIndexRequest::new("GET", "/index.html", "gateway.example"),
                    &mut response,
                    false,
                    false,
                )
                .unwrap(),
            IndexRouteAction::Delegate
        );
        assert_eq!(response.status, None);

        let target = path_and_query(
            &runtime
                .auth()
                .authenticated_url("http://gateway.example")
                .unwrap(),
        );
        assert_eq!(
            runtime
                .route_index_request(
                    &ConnectionIndexRequest::new("GET", target, "gateway.example"),
                    &mut response,
                    false,
                    false,
                )
                .unwrap(),
            IndexRouteAction::Handled
        );
        assert_eq!(response.status, Some(303));
    }

    #[tokio::test]
    async fn connect_registers_only_live_api_peers() {
        let mut runtime = runtime().await;
        let launch = runtime
            .auth()
            .authenticated_url("http://127.0.0.1:3080/connect")
            .unwrap();
        let target = path_and_query(&launch);
        let mut response = CapturedResponse::default();
        let published = Arc::new(ApiPeerHandle::new(
            PeerId::new("api-operator"),
            ConnectionInteractions::None,
        ));
        let published_for_closure = published.clone();
        runtime
            .authorize_connect(
                &ConnectionIndexRequest::new("GET", target, "127.0.0.1:3080"),
                &mut response,
                false,
                false,
                |_| published_for_closure,
            )
            .unwrap();
        assert_eq!(response.status, Some(302));
        let cookie = cookie_pair(response.set_cookies()[0]).to_owned();
        let request = ConnectionTrustRequest::new("GET", "/api/remote.mux", "127.0.0.1:3080")
            .with_cookie(cookie);
        match runtime.authenticate(&request, false) {
            Some(AuthenticatedPeer::Api(peer)) => assert!(Arc::ptr_eq(&peer, &published)),
            other => panic!("expected live API peer, got {other:?}"),
        }
        assert!(runtime.guard_mut().peer_disposed(&published));
        assert!(runtime.authenticate(&request, false).is_none());
    }

    #[tokio::test]
    async fn api_mux_admission_enforces_single_socket_and_abort_order() {
        let mut runtime = runtime().await;
        let peer = Arc::new(ApiPeerHandle::new(
            PeerId::new("api-operator"),
            ConnectionInteractions::None,
        ));
        runtime.guard_mut().register_api_peer(peer.clone());
        let request = ConnectionTrustRequest::new("GET", "/api/remote.mux", "127.0.0.1:3080");
        assert_eq!(
            runtime
                .admit_api_mux_upgrade(&request, Some(&peer), false)
                .unwrap(),
            ApiMuxAdmission::Admit
        );
        runtime.guard_mut().socket_connected(peer.clone());
        assert_eq!(
            runtime
                .admit_api_mux_upgrade(&request, Some(&peer), false)
                .unwrap(),
            ApiMuxAdmission::Conflict
        );
        peer.abort();
        assert_eq!(
            runtime
                .admit_api_mux_upgrade(&request, Some(&peer), false)
                .unwrap(),
            ApiMuxAdmission::DestroySocket
        );
        assert!(API_MUX_CONFLICT_RESPONSE.ends_with("\r\n\r\nconflict"));
    }
}
