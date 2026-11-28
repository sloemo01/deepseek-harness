//! Native web-server routing, admission, resource, and index-rendering service.
//!
//! Rust migration of `packages/host/webserver/src/index.ts`, behind narrow
//! documented facades for Peers, event hooks, HTTP resources, and upgrades.
//! The route/match/admission/read semantics are the externally stable contract;
//! socket ownership is supplied by the host integration layer through the same
//! resource and upgrade traits.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use dsh_prelude::serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::injections::{IndexInjection, render_index_injections};

/// Boxed future used by route resources and upgrade handlers.
pub type BoxedWebFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Narrow Peer facade consumed by this package. The protocol owner supplies
/// the identity and cancellation state; webserver only inspects liveness and
/// passes the value through to routes and injection collectors.
#[derive(Debug, Clone)]
pub struct WebPeer {
    /// Stable remote Peer identity.
    pub id: String,
    /// Live/dead state of the remote peer.
    pub signal: CancellationToken,
}

/// A route permits anonymous access, requires a live Peer, or refuses all access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebAuthPolicy {
    Anonymous,
    Required,
    Deny,
}

/// Socket cancellation/liveness inputs shared by socket-backed and synthetic requests.
#[derive(Debug, Clone)]
pub struct WebAuthRequest {
    /// Lower-case header names are canonical, but lookup is case-insensitive.
    pub headers: Vec<(String, String)>,
    pub method: Option<String>,
    /// Request target resolved against the placeholder origin, as in the oracle.
    pub url: String,
    pub transport: WebTransport,
    pub signal: Option<CancellationToken>,
    pub socket_destroyed: bool,
}

impl WebAuthRequest {
    /// Read one header case-insensitively; repeated values are joined with commas.
    pub fn header(&self, name: &str) -> Option<String> {
        let mut values = self
            .headers
            .iter()
            .filter(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str());
        let first = values.next()?;
        Some(values.fold(first.to_owned(), |mut joined, value| {
            joined.push_str(", ");
            joined.push_str(value);
            joined
        }))
    }
}

/// HTTP or upgrade transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebTransport {
    Http,
    Upgrade,
}

/// First authorization decision; authenticated access requires a live Peer.
#[derive(Debug, Clone)]
pub enum WebAdmission {
    Allow { peer: Option<WebPeer> },
    Deny { status: u16 },
}

impl WebAdmission {
    pub fn allow(peer: Option<WebPeer>) -> Self {
        Self::Allow { peer }
    }
    pub fn deny(status: u16) -> Self {
        debug_assert!(matches!(status, 401 | 403 | 503));
        Self::Deny { status }
    }
}

/// Fixed route policy or a synchronous policy selector.
#[derive(Clone)]
pub enum WebAuthenticationRule {
    Fixed(WebAuthPolicy),
    Selector(Arc<dyn Fn(&WebAuthRequest) -> WebAuthPolicy + Send + Sync + 'static>),
}

impl fmt::Debug for WebAuthenticationRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(policy) => f.debug_tuple("Fixed").field(policy).finish(),
            Self::Selector(_) => f.write_str("Selector(..)"),
        }
    }
}

impl Default for WebAuthenticationRule {
    fn default() -> Self {
        Self::Fixed(WebAuthPolicy::Required)
    }
}

impl From<WebAuthPolicy> for WebAuthenticationRule {
    fn from(policy: WebAuthPolicy) -> Self {
        Self::Fixed(policy)
    }
}

/// Route match kind: exact matches verbatim; prefix matches the path and every child.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebRouteKind {
    Exact,
    Prefix,
}

/// One HTTP response produced by a resource. Bodies are bytes in the core
/// contract; host adapters can stream large bodies without changing routing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebResponse {
    pub status: u16,
    pub status_text: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl WebResponse {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            status_text: None,
            headers: Vec::new(),
            body: body.into(),
        }
    }
    pub fn empty(status: u16) -> Self {
        Self::new(status, Vec::new())
    }
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// Fetch-like resource request passed to a resource.
#[derive(Debug, Clone)]
pub struct WebResourceRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub signal: Option<CancellationToken>,
}

/// Answers one GET or HEAD request with a response and its admitted Peer.
pub type WebResource =
    Arc<dyn Fn(WebResourceRequest, Option<WebPeer>) -> BoxedWebFuture<WebResponse> + Send + Sync>;

/// Convenience constructor for an asynchronous resource closure.
pub fn resource<F, Fut>(f: F) -> WebResource
where
    F: Fn(WebResourceRequest, Option<WebPeer>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = WebResponse> + Send + 'static,
{
    Arc::new(move |request, peer| Box::pin(f(request, peer)))
}

/// One named route answered by a resource.
#[derive(Clone)]
pub struct WebResourceRoute {
    pub kind: WebRouteKind,
    /// Absolute pathname, no trailing slash.
    pub path: String,
    pub resource: WebResource,
    pub auth: WebAuthenticationRule,
}

impl fmt::Debug for WebResourceRoute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebResourceRoute")
            .field("kind", &self.kind)
            .field("path", &self.path)
            .field("auth", &self.auth)
            .finish_non_exhaustive()
    }
}

/// One exact-path HTTP upgrade registration. The narrow facade is byte-stream
/// ownership-neutral: integration adapts it to TCP/TLS/WebSocket transport.
pub struct WebUpgradeRoute {
    pub path: String,
    pub handler: Arc<dyn Fn(WebAuthRequest, Option<WebPeer>) -> BoxedWebFuture<()> + Send + Sync>,
    pub auth: WebAuthenticationRule,
}

/// TLS material for the HTTPS listener.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TlsConfig {
    pub cert_file: String,
    pub key_file: String,
}

/// Web server listen, TLS, and compression configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebServerConfig {
    /// Concrete IPv4 or IPv6 literal. Wildcard addresses are rejected.
    pub host: String,
    /// Listen port; zero requests an OS-assigned port.
    pub port: u16,
    pub tls: Option<TlsConfig>,
    #[serde(default = "default_compression")]
    pub compression: WebCompression,
    #[serde(default = "default_compression_level")]
    pub compression_level: u8,
    #[serde(default = "default_compression_threshold_bytes")]
    pub compression_threshold_bytes: usize,
}

fn default_compression() -> WebCompression {
    WebCompression::None
}
fn default_compression_level() -> u8 {
    1
}
fn default_compression_threshold_bytes() -> usize {
    1024
}

/// Response compression mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebCompression {
    None,
    Gzip,
}

/// Errors produced by configuration and registry operations.
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum WebServerError {
    #[error("webserver: host {0:?} is not a concrete IPv4 or IPv6 address literal")]
    HostNotLiteral(String),
    #[error(
        "webserver: host {0:?} is an unspecified (wildcard) address, which is not supported: binding every interface would expose remote code execution to the network; bind one concrete IPv4 or IPv6 address of a local interface instead"
    )]
    WildcardHost(String),
    #[error("webserver: duplicate {kind:?} route {path:?}")]
    DuplicateRoute { kind: WebRouteKind, path: String },
    #[error("webserver: duplicate upgrade route {0:?}")]
    DuplicateUpgradeRoute(String),
    #[error("webserver: fallback already registered")]
    FallbackRegistered,
    #[error("webserver: bind address {0:?} carries an interface zone id, which no URL can express")]
    ZonedBindAddress(String),
    #[error("webserver: origin read before the listener bound a port")]
    OriginBeforeListen,
    #[error("webserver: compression level {0} is outside 0 through 9")]
    CompressionLevel(u8),
}

fn split_zone(host: &str) -> (&str, Option<&str>) {
    match host.split_once('%') {
        Some((address, zone)) => (address, Some(zone)),
        None => (host, None),
    }
}

/// Rewrite a dotted-quad IPv6 tail as two hex groups, matching the oracle's
/// workaround for differing `ipaddr.js` and `getaddrinfo` mixed-notation parsing.
fn with_hex_tail(host: &str) -> String {
    let Some(colon) = host.rfind(':') else {
        return host.to_owned();
    };
    let tail = &host[colon + 1..];
    let parts = tail.split('.').collect::<Vec<_>>();
    if parts.len() != 4 || !parts.iter().all(|part| part.parse::<u8>().is_ok()) {
        return host.to_owned();
    }
    let numbers = parts
        .iter()
        .map(|part| part.parse::<u8>().expect("validated octet"))
        .collect::<Vec<_>>();
    let high = ((u16::from(numbers[0])) << 8) | u16::from(numbers[1]);
    let low = ((u16::from(numbers[2])) << 8) | u16::from(numbers[3]);
    format!("{}:{high:x}:{low:x}", &host[..colon])
}

fn parse_ip_literal(host: &str) -> Option<IpAddr> {
    let (bare, _) = split_zone(host);
    let normalized = with_hex_tail(bare);
    let parsed = normalized.parse::<IpAddr>().ok()?;
    Some(match parsed {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 @ IpAddr::V4(_) => v4,
    })
}

fn wildcard(parsed: IpAddr) -> bool {
    match parsed {
        IpAddr::V4(v4) => v4 == Ipv4Addr::UNSPECIFIED,
        IpAddr::V6(v6) => v6 == Ipv6Addr::UNSPECIFIED,
    }
}

/// Whether a bind address requests every interface at once.
pub fn is_wildcard_host(host: &str) -> bool {
    parse_ip_literal(host).is_some_and(wildcard)
}

/// Whether a bind address names the local loopback authority. IPv4 loopback is
/// all of 127/8; IPv6 is `::1`; IPv4-mapped forms normalize to IPv4 first.
pub fn is_loopback_host(host: &str) -> bool {
    parse_ip_literal(host).is_some_and(|address| address.is_loopback())
}

/// Canonical text of the address a bind literal names.
pub fn normalize_bind_address(host: &str) -> Result<String, WebServerError> {
    let parsed =
        parse_ip_literal(host).ok_or_else(|| WebServerError::HostNotLiteral(host.into()))?;
    Ok(parsed.to_string())
}

/// URL host form of a bind address. Non-loopback zones have no URL form.
pub fn bind_url_host(host: &str) -> Result<Option<String>, WebServerError> {
    let (bare, zone) = split_zone(host);
    let loopback = is_loopback_host(bare);
    if !loopback && zone.is_some() {
        return Ok(None);
    }
    let text = if loopback {
        normalize_bind_address(bare)?
    } else {
        host.to_owned()
    };
    Ok(Some(match text.parse::<IpAddr>() {
        Ok(IpAddr::V6(_)) => format!("[{text}]"),
        _ => text,
    }))
}

/// Validate configured host and compression values at plugin-load time.
pub fn validate_config(config: &WebServerConfig) -> Result<(), WebServerError> {
    if parse_ip_literal(&config.host).is_none() {
        return Err(WebServerError::HostNotLiteral(config.host.clone()));
    }
    if is_wildcard_host(&config.host) {
        return Err(WebServerError::WildcardHost(config.host.clone()));
    }
    if config.compression_level > 9 {
        return Err(WebServerError::CompressionLevel(config.compression_level));
    }
    Ok(())
}

type AuthorizeHook =
    Arc<dyn Fn(&WebAuthRequest, WebAuthPolicy) -> Option<WebAdmission> + Send + Sync>;
type IndexInjectionHook = Arc<dyn Fn(&mut Vec<IndexInjection>, &WebPeer) + Send + Sync>;
type IndexTap = Arc<dyn Fn(&str) -> String + Send + Sync>;

#[derive(Default)]
struct Tables {
    exact: HashMap<String, WebResourceRoute>,
    prefixes: HashMap<String, WebResourceRoute>,
    upgrades: HashMap<String, Arc<WebUpgradeRoute>>,
    fallback: Option<WebResourceRoute>,
    authorize_hooks: Vec<AuthorizeHook>,
    injection_hooks: Vec<IndexInjectionHook>,
    index_taps: Vec<IndexTap>,
}

/// Registration disposer. Dropping it removes the contribution; `dispose` is
/// explicit and equivalent. Repeated disposal is a no-op.
///
/// The one-shot cleanup itself only needs to be `Send`: ownership is
/// synchronized here so a guard stored in shared host state can be `Sync`
/// without requiring every captured cleanup closure to be shareable.
pub struct RegistrationGuard {
    remove: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl fmt::Debug for RegistrationGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RegistrationGuard(..)")
    }
}

impl RegistrationGuard {
    fn new(remove: impl FnOnce() + Send + 'static) -> Self {
        Self {
            remove: Mutex::new(Some(Box::new(remove))),
        }
    }

    fn take_remove(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        match self.remove.get_mut() {
            Ok(remove) => remove.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        }
    }

    pub fn dispose(mut self) {
        if let Some(remove) = self.take_remove() {
            remove();
        }
    }
}

impl Drop for RegistrationGuard {
    fn drop(&mut self) {
        if let Some(remove) = self.take_remove() {
            remove();
        }
    }
}

/// The browser HTTP carrier service: route registration, authorization,
/// in-process resource reads, index injection, and configuration validation.
pub struct WebServer {
    config: WebServerConfig,
    tables: Arc<Mutex<Tables>>,
    listened_port: Mutex<Option<u16>>,
}

impl fmt::Debug for WebServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebServer")
            .field("config", &self.config)
            .field("listened_port", &self.listened_port)
            .finish_non_exhaustive()
    }
}

impl WebServer {
    /// Construct and validate the service. Misconfiguration fails here, before
    /// a socket is opened, matching the oracle's load-time Config validation.
    pub fn new(config: WebServerConfig) -> Result<Arc<Self>, WebServerError> {
        validate_config(&config)?;
        Ok(Arc::new(Self {
            config,
            tables: Arc::new(Mutex::new(Tables::default())),
            listened_port: Mutex::new(None),
        }))
    }

    pub fn port(&self) -> Option<u16> {
        *self
            .listened_port
            .lock()
            .expect("webserver port mutex poisoned")
    }

    /// Test/host-integration hook recording the bound port after listen.
    pub fn set_listened_port(&self, port: u16) {
        *self
            .listened_port
            .lock()
            .expect("webserver port mutex poisoned") = Some(port);
    }

    pub fn host(&self) -> &str {
        &self.config.host
    }

    /// The protocol the listener speaks.
    pub fn protocol(&self) -> &'static str {
        if self.config.tls.is_some() {
            "https:"
        } else {
            "http:"
        }
    }

    /// The root URL local clients use to reach the bound listener.
    pub fn origin(&self) -> Result<String, WebServerError> {
        let Some(host) = bind_url_host(&self.config.host)? else {
            return Err(WebServerError::ZonedBindAddress(self.config.host.clone()));
        };
        let port = self.port().ok_or(WebServerError::OriginBeforeListen)?;
        Ok(format!("{}//{host}:{port}", self.protocol()))
    }

    /// Register a named resource route. Duplicate `(kind,path)` is a loud
    /// composition misconfiguration.
    pub fn register(&self, route: WebResourceRoute) -> Result<RegistrationGuard, WebServerError> {
        let tables = Arc::downgrade(&self.tables);
        let path = route.path.clone();
        let kind = route.kind;
        {
            let mut tables = self.tables.lock().expect("webserver route mutex poisoned");
            let table = match kind {
                WebRouteKind::Exact => &mut tables.exact,
                WebRouteKind::Prefix => &mut tables.prefixes,
            };
            if table.contains_key(&path) {
                return Err(WebServerError::DuplicateRoute { kind, path });
            }
            table.insert(path.clone(), route);
        }
        Ok(RegistrationGuard::new(move || {
            if let Some(tables) = tables.upgrade()
                && let Ok(mut tables) = tables.lock()
            {
                match kind {
                    WebRouteKind::Exact => tables.exact.remove(&path),
                    WebRouteKind::Prefix => tables.prefixes.remove(&path),
                };
            }
        }))
    }

    /// Register an exact-path upgrade route.
    pub fn register_upgrade(
        &self,
        route: WebUpgradeRoute,
    ) -> Result<RegistrationGuard, WebServerError> {
        let path = route.path.clone();
        let weak = Arc::downgrade(&self.tables);
        {
            let mut tables = self.tables.lock().expect("webserver route mutex poisoned");
            if tables.upgrades.contains_key(&path) {
                return Err(WebServerError::DuplicateUpgradeRoute(path));
            }
            tables.upgrades.insert(path.clone(), Arc::new(route));
        }
        Ok(RegistrationGuard::new(move || {
            if let Some(tables) = weak.upgrade()
                && let Ok(mut tables) = tables.lock()
            {
                tables.upgrades.remove(&path);
            }
        }))
    }

    /// Claim the fallback seat. Only one owner can compose.
    pub fn register_fallback(
        &self,
        resource: WebResource,
        auth: WebAuthenticationRule,
    ) -> Result<RegistrationGuard, WebServerError> {
        let weak = Arc::downgrade(&self.tables);
        {
            let mut tables = self.tables.lock().expect("webserver route mutex poisoned");
            if tables.fallback.is_some() {
                return Err(WebServerError::FallbackRegistered);
            }
            tables.fallback = Some(WebResourceRoute {
                kind: WebRouteKind::Prefix,
                path: String::new(),
                resource,
                auth,
            });
        }
        Ok(RegistrationGuard::new(move || {
            if let Some(tables) = weak.upgrade()
                && let Ok(mut tables) = tables.lock()
            {
                tables.fallback = None;
            }
        }))
    }

    /// Add an authorization listener. The first decision returned in listener
    /// order wins, mirroring the oracle's bail event.
    pub fn on_authorize(&self, hook: AuthorizeHook) -> RegistrationGuard {
        let weak = Arc::downgrade(&self.tables);
        let mut tables = self.tables.lock().expect("webserver route mutex poisoned");
        tables.authorize_hooks.push(hook.clone());
        let index = tables.authorize_hooks.len() - 1;
        drop(tables);
        RegistrationGuard::new(move || {
            if let Some(tables) = weak.upgrade()
                && let Ok(mut tables) = tables.lock()
                && index < tables.authorize_hooks.len()
            {
                tables.authorize_hooks.remove(index);
            }
        })
    }

    /// Add a structured-index row collector. Rows append in listener order.
    pub fn on_index_inject(&self, hook: IndexInjectionHook) -> RegistrationGuard {
        let weak = Arc::downgrade(&self.tables);
        let mut tables = self.tables.lock().expect("webserver route mutex poisoned");
        tables.injection_hooks.push(hook.clone());
        let index = tables.injection_hooks.len() - 1;
        drop(tables);
        RegistrationGuard::new(move || {
            if let Some(tables) = weak.upgrade()
                && let Ok(mut tables) = tables.lock()
                && index < tables.injection_hooks.len()
            {
                tables.injection_hooks.remove(index);
            }
        })
    }

    /// Register a raw-HTML index transform.
    pub fn tap_index(&self, tap: IndexTap) -> RegistrationGuard {
        let weak = Arc::downgrade(&self.tables);
        let mut tables = self.tables.lock().expect("webserver route mutex poisoned");
        tables.index_taps.push(tap.clone());
        let index = tables.index_taps.len() - 1;
        drop(tables);
        RegistrationGuard::new(move || {
            if let Some(tables) = weak.upgrade()
                && let Ok(mut tables) = tables.lock()
                && index < tables.index_taps.len()
            {
                tables.index_taps.remove(index);
            }
        })
    }

    fn auth_policy(auth: &WebAuthenticationRule, request: &WebAuthRequest) -> WebAuthPolicy {
        match auth {
            WebAuthenticationRule::Fixed(policy) => *policy,
            WebAuthenticationRule::Selector(selector) => selector(request),
        }
    }

    /// Admit a request synchronously. A deny policy never reaches listeners;
    /// required access with no live Peer is 503, and an aborted peer is 401.
    pub fn authorize(
        &self,
        request: &WebAuthRequest,
        auth: &WebAuthenticationRule,
    ) -> WebAdmission {
        let policy = Self::auth_policy(auth, request);
        if policy == WebAuthPolicy::Deny {
            return WebAdmission::deny(403);
        }
        let hooks = self
            .tables
            .lock()
            .expect("webserver route mutex poisoned")
            .authorize_hooks
            .clone();
        let mut admission = hooks
            .iter()
            .find_map(|hook| hook(request, policy))
            .unwrap_or_else(|| match policy {
                WebAuthPolicy::Anonymous => WebAdmission::allow(None),
                WebAuthPolicy::Required | WebAuthPolicy::Deny => WebAdmission::deny(503),
            });
        if let WebAdmission::Allow { peer } = &admission {
            if policy == WebAuthPolicy::Required && peer.is_none() {
                admission = WebAdmission::deny(503);
            } else if peer.as_ref().is_some_and(|peer| peer.signal.is_cancelled()) {
                admission = WebAdmission::deny(401);
            }
        }
        admission
    }

    fn responder_for(&self, pathname: &str) -> Option<WebResourceRoute> {
        let tables = self.tables.lock().expect("webserver route mutex poisoned");
        if let Some(route) = tables.exact.get(pathname) {
            return Some(route.clone());
        }
        let mut best: Option<&WebResourceRoute> = None;
        for (prefix, route) in &tables.prefixes {
            if (pathname == prefix || pathname.starts_with(&format!("{prefix}/")))
                && best.is_none_or(|current| prefix.len() > current.path.len())
            {
                best = Some(route);
            }
        }
        best.cloned().or_else(|| tables.fallback.clone())
    }

    /// Read the response an HTTP request for the same URL would receive, as
    /// the resource computes it for `peer`, without an HTTP exchange. Method
    /// 405 is checked before matching. Only an explicit deny policy is enforced
    /// here because the caller has already admitted the reader.
    pub async fn read_resource(
        &self,
        request: WebResourceRequest,
        peer: WebPeer,
    ) -> Result<WebResponse, anyhow::Error> {
        if request.method != "GET" && request.method != "HEAD" {
            return Ok(WebResponse::empty(405).header("allow", "GET, HEAD"));
        }
        let pathname = url_pathname(&request.url);
        let Some(responder) = self.responder_for(&pathname) else {
            return Ok(WebResponse::empty(404));
        };
        let auth_request = WebAuthRequest {
            headers: request.headers.clone(),
            method: Some(request.method.clone()),
            url: request.url.clone(),
            transport: WebTransport::Http,
            signal: request.signal.clone(),
            socket_destroyed: false,
        };
        if Self::auth_policy(&responder.auth, &auth_request) == WebAuthPolicy::Deny {
            return Ok(WebResponse::empty(403));
        }
        let mut response = (responder.resource)(request.clone(), Some(peer)).await;
        if request.method == "HEAD" {
            response.body.clear();
        }
        Ok(response)
    }

    /// Gather the structured injection table for one Peer, fresh per call.
    pub fn collect_index_injections(&self, peer: &WebPeer) -> Vec<IndexInjection> {
        let hooks = self
            .tables
            .lock()
            .expect("webserver route mutex poisoned")
            .injection_hooks
            .clone();
        let mut table = Vec::new();
        for hook in hooks {
            hook(&mut table, peer);
        }
        table
    }

    /// Apply raw index taps in registration order.
    pub fn apply_index_taps(&self, html: &str) -> String {
        let taps = self
            .tables
            .lock()
            .expect("webserver route mutex poisoned")
            .index_taps
            .clone();
        let mut out = html.to_owned();
        for tap in taps {
            out = tap(&out);
        }
        out
    }

    /// Render one index body for one Peer: structured rows first, raw taps last.
    pub fn render_index(&self, html: &str, peer: &WebPeer) -> String {
        self.apply_index_taps(&render_index_injections(
            html,
            &self.collect_index_injections(peer),
        ))
    }
}

/// Extract the pathname of an absolute or origin-relative URL. Invalid input
/// is treated as `/`, matching the host's malformed-request containment layer.
pub fn url_pathname(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or("/");
    let absolute_rest = without_query
        .strip_prefix("http://")
        .or_else(|| without_query.strip_prefix("https://"));
    if let Some(rest) = absolute_rest {
        return match rest.find('/') {
            Some(at) => {
                let path = &rest[at..];
                if path.is_empty() {
                    "/".into()
                } else {
                    path.into()
                }
            }
            None => "/".into(),
        };
    }
    if without_query.is_empty() {
        "/".into()
    } else if without_query.starts_with('/') {
        without_query.into()
    } else {
        format!("/{without_query}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> WebServerConfig {
        WebServerConfig {
            host: "127.0.0.1".into(),
            port: 0,
            tls: None,
            compression: WebCompression::None,
            compression_level: 1,
            compression_threshold_bytes: 1024,
        }
    }

    #[test]
    fn registration_guard_is_sync_with_send_once_cleanup() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RegistrationGuard>();

        let non_sync = std::cell::Cell::new(0);
        let removals = Arc::new(Mutex::new(0));
        let cleanup_removals = removals.clone();
        let guard = RegistrationGuard::new(move || {
            non_sync.set(non_sync.get() + 1);
            *cleanup_removals
                .lock()
                .expect("removal count mutex poisoned") += 1;
        });
        guard.dispose();
        assert_eq!(*removals.lock().expect("removal count mutex poisoned"), 1);
    }

    #[test]
    fn bind_address_semantics() {
        assert!(is_loopback_host("127.63.0.1"));
        assert!(is_loopback_host("::ffff:127.0.0.1"));
        assert!(is_wildcard_host("0.0.0.0"));
        assert!(is_wildcard_host("::"));
        assert!(!is_wildcard_host("::1"));
        assert_eq!(
            normalize_bind_address("::ffff:127.0.0.1").unwrap(),
            "127.0.0.1"
        );
    }

    #[tokio::test]
    async fn exact_then_longest_prefix_then_fallback() {
        let server = WebServer::new(config()).unwrap();
        let exact = resource(|_, _| async { WebResponse::new(200, b"exact".to_vec()) });
        let prefix = resource(|_, _| async { WebResponse::new(200, b"prefix".to_vec()) });
        let fallback = resource(|_, _| async { WebResponse::new(200, b"fallback".to_vec()) });
        let anonymous = WebAuthenticationRule::Fixed(WebAuthPolicy::Anonymous);
        let _a = server
            .register(WebResourceRoute {
                kind: WebRouteKind::Exact,
                path: "/a".into(),
                resource: exact,
                auth: anonymous.clone(),
            })
            .unwrap();
        let _b = server
            .register(WebResourceRoute {
                kind: WebRouteKind::Prefix,
                path: "/a".into(),
                resource: prefix,
                auth: anonymous.clone(),
            })
            .unwrap();
        let _fallback_guard = server.register_fallback(fallback, anonymous).unwrap();
        let peer = WebPeer {
            id: "p".into(),
            signal: CancellationToken::new(),
        };
        let read = |url: &str| WebResourceRequest {
            method: "GET".into(),
            url: url.into(),
            headers: vec![],
            body: vec![],
            signal: None,
        };
        assert_eq!(
            server
                .read_resource(read("http://x/a"), peer.clone())
                .await
                .unwrap()
                .body,
            b"exact"
        );
        assert_eq!(
            server
                .read_resource(read("http://x/a/b"), peer.clone())
                .await
                .unwrap()
                .body,
            b"prefix"
        );
        assert_eq!(
            server
                .read_resource(read("http://x/other"), peer)
                .await
                .unwrap()
                .body,
            b"fallback"
        );
    }
}
