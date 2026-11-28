//! Narrow types crossed by the Desktop authentication plugin.
//!
//! The Rust connection lane is still independently owned. These types model only the
//! facts this plugin consumes and produces; integration adapts the real connection
//! Peer and authentication registry to the traits without changing credential parsing.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Stable plugin name exported by the TypeScript package.
pub const PLUGIN_NAME: &str = "host-authentication-desktop";
/// Services the TypeScript plugin declares in `inject`, in declaration order.
pub const INJECT: [&str; 2] = ["connection", "connection.authentication"];
/// Fixed Cookie name shared by the Desktop parent and Host plugin.
pub const DESKTOP_SESSION_COOKIE: &str = "dsh-desktop-session";

/// In-memory startup input supplied by the Desktop process owner.
///
/// Like the TypeScript function-valued config, this deliberately is not
/// serializable and cannot accidentally persist the private credential.
pub struct Config {
    read_secret: Box<dyn Fn() -> String + Send + Sync>,
}

impl Config {
    pub fn new(read_secret: impl Fn() -> String + Send + Sync + 'static) -> Self {
        Self {
            read_secret: Box::new(read_secret),
        }
    }

    /// Read the credential already validated on the private parent IPC channel.
    pub fn read_secret(&self) -> String {
        (self.read_secret)()
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config").finish_non_exhaustive()
    }
}

/// Convert a JavaScript string with Node's `Buffer.from(value, 'ascii')` encoding.
///
/// Node writes the low byte of every UTF-16 code unit. This is observable for
/// non-ASCII configuration values even though well-formed credentials are ASCII.
pub fn node_ascii_buffer(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .map(|unit| (unit & 0x00ff) as u8)
        .collect()
}

/// Non-string Node header values are preserved because TypeScript rejects them
/// with its `typeof cookie !== 'string'` branch rather than coercing them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeHeaderValue {
    Single(String),
    Multiple(Vec<String>),
}

/// The two request-header representations accepted by the TypeScript provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestHeaders {
    /// Semantic result of a Fetch `Headers` object. The stored cookie is exactly
    /// what `headers.get('cookie')` returns; `None` is the Headers null result.
    Fetch { cookie: Option<String> },
    /// A plain Node-style header record. Only the exact lowercase `cookie`
    /// property is read, matching `request.headers.cookie` in the source.
    Node { cookie: Option<NodeHeaderValue> },
}

impl Default for RequestHeaders {
    fn default() -> Self {
        Self::node(None)
    }
}

impl RequestHeaders {
    pub fn fetch(cookie: Option<String>) -> Self {
        Self::Fetch { cookie }
    }

    pub fn node(cookie: Option<NodeHeaderValue>) -> Self {
        Self::Node { cookie }
    }

    pub fn node_single(cookie: impl Into<String>) -> Self {
        Self::node(Some(NodeHeaderValue::Single(cookie.into())))
    }

    /// Build the Fetch representation from append-order entries. Node's Headers
    /// implementation joins repeated cookie values with `"; "`; lookup is ASCII
    /// case-insensitive. Other headers are irrelevant to this plugin.
    pub fn fetch_from_entries<K, V, I>(entries: I) -> Self
    where
        K: AsRef<str>,
        V: AsRef<str>,
        I: IntoIterator<Item = (K, V)>,
    {
        let mut cookies: Vec<String> = Vec::new();
        for (name, value) in entries {
            if name.as_ref().eq_ignore_ascii_case("cookie") {
                cookies.push(value.as_ref().to_owned());
            }
        }
        let cookie = (!cookies.is_empty()).then(|| cookies.join("; "));
        Self::Fetch { cookie }
    }

    /// The string branch used by the provider. Fetch values are already strings;
    /// only a single string-valued Node cookie property qualifies.
    pub fn cookie_string(&self) -> Option<&str> {
        match self {
            Self::Fetch { cookie } => cookie.as_deref(),
            Self::Node {
                cookie: Some(NodeHeaderValue::Single(cookie)),
            } => Some(cookie.as_str()),
            Self::Node { .. } => None,
        }
    }
}

impl<const N: usize> From<[(&str, &str); N]> for RequestHeaders {
    /// Convenience constructor for a Node-style record. Node lowercases wire
    /// header names before this object exists; exact object keys are not folded here.
    fn from(entries: [(&str, &str); N]) -> Self {
        let mut values: BTreeMap<&str, &str> = BTreeMap::new();
        for (name, value) in entries {
            values.insert(name, value);
        }
        Self::node(
            values
                .get("cookie")
                .map(|value| NodeHeaderValue::Single((*value).to_owned())),
        )
    }
}

/// HTTP request facts present on `ConnectionTrustRequest`. Cancellation facts are
/// carried for registry adapters; this provider intentionally does not inspect them,
/// exactly like the TypeScript provider body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionTrustRequest {
    pub headers: RequestHeaders,
    pub signal_aborted: bool,
    pub socket_destroyed: bool,
    pub method: Option<String>,
    pub url: Option<String>,
}

impl ConnectionTrustRequest {
    pub fn new(headers: RequestHeaders) -> Self {
        Self {
            headers,
            ..Self::default()
        }
    }

    pub fn cookie_string(&self) -> Option<&str> {
        self.headers.cookie_string()
    }
}

/// Caller identity fixed when a Peer is created. Desktop requests always use owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Principal {
    Owner,
}

/// Interaction participation declared by one connection Peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionInteractions {
    Answer,
    None,
}

/// Options matching `connection.createPeer`. `interactions: None` is omission,
/// so the connection-owned default (`answer`) rather than plugin behavior applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatePeerOptions {
    pub principal: Principal,
    pub interactions: Option<ConnectionInteractions>,
}

impl CreatePeerOptions {
    pub const OWNER: Self = Self {
        principal: Principal::Owner,
        interactions: None,
    };
}

/// Object-safe subset of `PeerScope` needed by this authentication provider.
///
/// `dispose` begins idempotent teardown. Native integration may complete real
/// connection quiescence asynchronously, but the aborted state must become visible
/// through this handle in the same teardown transition.
pub trait PeerScopeHandle: Send + Sync {
    fn id(&self) -> &str;
    fn principal(&self) -> Principal;
    fn interactions(&self) -> ConnectionInteractions;
    fn signal_aborted(&self) -> bool;
    fn dispose(&self);
}

/// The credential verifier object consumed by `connection.authentication`.
pub trait AuthenticationProvider: Send + Sync {
    /// Return the provider-owned existing Peer, or `None` so verification can
    /// continue with a later provider.
    fn authenticate(&self, request: &ConnectionTrustRequest) -> Option<Arc<dyn PeerScopeHandle>>;
}

/// Fallible connection operations used during plugin activation. The message is
/// preserved verbatim because TypeScript exposes thrown service errors directly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopAuthenticationError {
    message: String,
}

impl DesktopAuthenticationError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for DesktopAuthenticationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DesktopAuthenticationError {}

/// Narrow Host connection face consumed by `apply`.
pub trait DesktopConnection {
    /// Create an independent Peer. The implementation owns UUID minting and the
    /// default interaction mode when `options.interactions` is `None`.
    fn create_peer(
        &self,
        options: CreatePeerOptions,
    ) -> Result<Arc<dyn PeerScopeHandle>, DesktopAuthenticationError>;

    /// Append this provider to `connection.authentication`. The returned disposer
    /// withdraws only this registration and is also invoked by plugin teardown.
    fn register_authentication_provider(
        &self,
        provider: Arc<dyn AuthenticationProvider>,
    ) -> Result<Box<dyn FnOnce() + Send>, DesktopAuthenticationError>;
}

/// Opaque peer identifier in the same hyphenated lowercase UUID form as Node's
/// `randomUUID()`-backed connection Peer.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerId(String);

impl PeerId {
    pub fn new_random() -> Self {
        Self(dsh_prelude::uuid::Uuid::new_v4().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PeerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// In-process Peer implementation used by tests and early transport adapters.
///
/// It models the identity, fixed owner principal, default interaction mode, and
/// idempotent lifetime facts that this plugin depends on; the full connection lane
/// remains responsible for RPC registrations and asynchronous transport quiescence.
#[derive(Debug)]
pub struct DesktopPeer {
    id: PeerId,
    principal: Principal,
    interactions: ConnectionInteractions,
    aborted: AtomicBool,
}

impl DesktopPeer {
    pub fn new(options: CreatePeerOptions) -> Self {
        Self {
            id: PeerId::new_random(),
            principal: options.principal,
            interactions: options
                .interactions
                .unwrap_or(ConnectionInteractions::Answer),
            aborted: AtomicBool::new(false),
        }
    }

    pub fn peer_id(&self) -> &PeerId {
        &self.id
    }
}

impl PeerScopeHandle for DesktopPeer {
    fn id(&self) -> &str {
        self.id.as_str()
    }

    fn principal(&self) -> Principal {
        self.principal
    }

    fn interactions(&self) -> ConnectionInteractions {
        self.interactions
    }

    fn signal_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    fn dispose(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_ascii_buffer_writes_low_byte_of_utf16_code_units() {
        assert_eq!(node_ascii_buffer("A"), b"A");
        assert_eq!(node_ascii_buffer("é"), vec![0xe9]);
        assert_eq!(node_ascii_buffer("Ā"), vec![0x00]);
        assert_eq!(node_ascii_buffer("🙂"), vec![0x3d, 0x42]);
        assert_eq!(node_ascii_buffer("A\u{301}"), vec![0x41, 0x01]);
    }

    #[test]
    fn header_representations_preserve_string_and_nonstring_distinction() {
        let valid = format!("{DESKTOP_SESSION_COOKIE}=abc");
        assert_eq!(
            RequestHeaders::fetch(Some(valid.clone())).cookie_string(),
            Some(valid.as_str())
        );
        assert_eq!(
            RequestHeaders::node_single(valid.clone()).cookie_string(),
            Some(valid.as_str())
        );
        assert_eq!(
            RequestHeaders::node(Some(NodeHeaderValue::Multiple(vec![valid]))).cookie_string(),
            None
        );
        assert_eq!(RequestHeaders::fetch(None).cookie_string(), None);
    }

    #[test]
    fn local_peer_defaults_to_answer_and_disposes_idempotently() {
        let peer = DesktopPeer::new(CreatePeerOptions::OWNER);
        assert_eq!(peer.principal(), Principal::Owner);
        assert_eq!(peer.interactions(), ConnectionInteractions::Answer);
        assert!(!peer.signal_aborted());
        peer.dispose();
        peer.dispose();
        assert!(peer.signal_aborted());
        assert_eq!(peer.id().len(), 36);
    }
}
