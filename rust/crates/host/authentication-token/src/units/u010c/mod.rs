//! Migration unit `u010c`: token authentication, signed browser/API cookies,
//! and Host web admission behavior.

mod browser_auth;
mod plugin;
mod types;

pub use browser_auth::{BrowserAuth, ProcessOwner};
pub use plugin::{
    API_MUX_CONFLICT_RESPONSE, ApiMuxAdmission, ApiMuxGuard, ApiPeerHandle, AuthenticatedPeer,
    AuthenticationTokenRuntime, EntryUrlContribution, IndexRouteAction,
};
pub use types::{
    AUTH_RECORD_KEY, AuthenticationTokenError, CONNECT_PATH, CONNECT_ROUTE_AUTH,
    CONNECT_ROUTE_KIND, CapturedResponse, Config, ConnectionIndexRequest, ConnectionIndexResponse,
    ConnectionInteractions, ConnectionTrustRequest, CredentialProviderFacade, CredentialRecord,
    INJECT, InMemoryCredentialProvider, PLUGIN_NAME, PeerId, RequestHeaders, ResponseHeaderValue,
    ResponseHeaders, TOKEN_QUERY,
};
