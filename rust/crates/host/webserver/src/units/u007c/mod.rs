//! Migration unit `u007c` for `packages/host/webserver`.
//!
//! Implements structured index injections, bind-address validation, route and
//! fallback registration with disposal, first-decision admission, in-process
//! resource reads, and index rendering behind narrow host-integration facades.

pub mod injections;
pub mod server;

pub use injections::{
    IndexInjection, IndexInjectionPlacement, READY_MARKUP, render_index_injections,
};
pub use server::{
    RegistrationGuard, TlsConfig, WebAdmission, WebAuthPolicy, WebAuthRequest,
    WebAuthenticationRule, WebCompression, WebPeer, WebResource, WebResourceRequest,
    WebResourceRoute, WebResponse, WebRouteKind, WebServer, WebServerConfig, WebServerError,
    WebTransport, WebUpgradeRoute, bind_url_host, is_loopback_host, is_wildcard_host,
    normalize_bind_address, resource, url_pathname, validate_config,
};
