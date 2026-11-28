//! Credential parsing, constant-time verification, Peer selection, and plugin
//! activation behavior from `packages/host/authentication-desktop/src/index.ts`.

use std::hint::black_box;
use std::sync::{Arc, Mutex};

use super::types::{
    AuthenticationProvider, Config, ConnectionTrustRequest, CreatePeerOptions,
    DESKTOP_SESSION_COOKIE, DesktopAuthenticationError, DesktopConnection, PeerScopeHandle,
};

/// ECMAScript `String.prototype.trim` whitespace is not exactly Rust's Unicode
/// whitespace set: JavaScript trims U+FEFF and does not trim U+0085.
fn is_javascript_trim_whitespace(character: char) -> bool {
    matches!(
        character as u32,
        0x0009..=0x000d
            | 0x0020
            | 0x00a0
            | 0x1680
            | 0x2000..=0x200a
            | 0x2028
            | 0x2029
            | 0x202f
            | 0x205f
            | 0x3000
            | 0xfeff
    )
}

fn trim_javascript(value: &str) -> &str {
    value.trim_matches(is_javascript_trim_whitespace)
}

/// Parse the semicolon-separated cookie header and return the unique trimmed value.
/// Malformed pairs and duplicate `dsh-desktop-session` cookies are rejected.
pub fn desktop_session_cookie(cookie_header: &str) -> Option<&str> {
    let mut value = None;
    for part in cookie_header.split(';') {
        let Some(equals) = part.find('=') else {
            continue;
        };
        if trim_javascript(&part[..equals]) != DESKTOP_SESSION_COOKIE {
            continue;
        }
        if value.is_some() {
            return None;
        }
        value = Some(trim_javascript(&part[equals + 1..]));
    }
    value
}

fn base64url_43(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn timing_safe_equal_bytes(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let difference = left
        .iter()
        .zip(right.iter())
        .fold(0u8, |difference, (left, right)| difference | (left ^ right));
    black_box(difference) == 0
}

/// Authenticate one cookie header against captured bytes produced by Node ASCII encoding.
pub fn authenticate_desktop_cookie_bytes(
    cookie_header: Option<&str>,
    expected_secret: &[u8],
) -> bool {
    let Some(value) = cookie_header.and_then(desktop_session_cookie) else {
        return false;
    };
    base64url_43(value) && timing_safe_equal_bytes(value.as_bytes(), expected_secret)
}

/// Authenticate one cookie header against the private expected credential.
///
/// The string conversion deliberately preserves `Buffer.from(secret, 'ascii')`
/// behavior rather than Rust UTF-8 byte length behavior.
pub fn authenticate_desktop_cookie(cookie_header: Option<&str>, expected_secret: &str) -> bool {
    authenticate_desktop_cookie_bytes(
        cookie_header,
        &super::types::node_ascii_buffer(expected_secret),
    )
}

/// Provider registered with `connection.authentication`. It owns only captured
/// credential bytes and the already-created shared Peer; requests never mutate either.
pub struct DesktopAuthenticationProvider {
    expected: Vec<u8>,
    peer: Arc<dyn PeerScopeHandle>,
}

impl DesktopAuthenticationProvider {
    pub fn new(expected: Vec<u8>, peer: Arc<dyn PeerScopeHandle>) -> Self {
        Self { expected, peer }
    }
}

impl std::fmt::Debug for DesktopAuthenticationProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopAuthenticationProvider")
            .field("peer_id", &self.peer.id())
            .finish_non_exhaustive()
    }
}

impl AuthenticationProvider for DesktopAuthenticationProvider {
    fn authenticate(&self, request: &ConnectionTrustRequest) -> Option<Arc<dyn PeerScopeHandle>> {
        authenticate_desktop_cookie_bytes(request.cookie_string(), &self.expected)
            .then(|| self.peer.clone())
    }
}

/// Active plugin registration. Dropping or disposing the handle withdraws the
/// authentication provider and begins teardown of the one shared Desktop Peer.
pub struct DesktopAuthenticationHandle {
    provider: Arc<DesktopAuthenticationProvider>,
    peer: Arc<dyn PeerScopeHandle>,
    unregister: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl DesktopAuthenticationHandle {
    /// The one owner Peer reused by every accepted HTTP and WebSocket admission.
    pub fn peer(&self) -> Arc<dyn PeerScopeHandle> {
        self.peer.clone()
    }

    /// The registered provider, exposed so integration can inspect or adapt it without
    /// weakening ownership of its captured credential.
    pub fn provider(&self) -> Arc<DesktopAuthenticationProvider> {
        self.provider.clone()
    }

    /// Invoke the verifier exactly as `connection.authentication` does. Cancellation
    /// and source-policy rejection remain the registry/connection layer's job.
    pub fn authenticate(
        &self,
        request: &ConnectionTrustRequest,
    ) -> Option<Arc<dyn PeerScopeHandle>> {
        self.provider.authenticate(request)
    }

    /// Dispose the plugin contribution. Both withdrawal and Peer teardown are
    /// idempotent; `Drop` performs the same transition if this method is not called.
    pub fn dispose(self) {
        self.withdraw();
    }

    fn withdraw(&self) {
        if let Some(unregister) = self
            .unregister
            .lock()
            .expect("desktop authentication registration lock poisoned")
            .take()
        {
            unregister();
        }
        self.peer.dispose();
    }
}

impl std::fmt::Debug for DesktopAuthenticationHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopAuthenticationHandle")
            .field("peer_id", &self.peer.id())
            .finish_non_exhaustive()
    }
}

impl Drop for DesktopAuthenticationHandle {
    fn drop(&mut self) {
        self.withdraw();
    }
}

/// Apply the plugin body against the narrow connection seam.
///
/// Ordering matches the TypeScript body: read the in-memory secret once, create the
/// owner Peer once, then append the authentication provider. If registration fails,
/// the partially created Peer is torn down before the activation error is returned.
pub fn apply(
    connection: &dyn DesktopConnection,
    config: Config,
) -> Result<DesktopAuthenticationHandle, DesktopAuthenticationError> {
    let expected = super::types::node_ascii_buffer(&config.read_secret());
    let peer = connection.create_peer(CreatePeerOptions::OWNER)?;
    let provider = Arc::new(DesktopAuthenticationProvider::new(expected, peer.clone()));
    let unregister = match connection.register_authentication_provider(provider.clone()) {
        Ok(unregister) => unregister,
        Err(error) => {
            peer.dispose();
            return Err(error);
        }
    };
    Ok(DesktopAuthenticationHandle {
        provider,
        peer,
        unregister: Mutex::new(Some(unregister)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u007a::types::{
        ConnectionInteractions, DesktopPeer, NodeHeaderValue, PeerId, Principal, RequestHeaders,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct HarnessState {
        providers: Mutex<Vec<Arc<dyn AuthenticationProvider>>>,
        created_peers: Mutex<Vec<Arc<dyn PeerScopeHandle>>>,
    }

    #[derive(Clone, Default)]
    struct HarnessConnection {
        state: Arc<HarnessState>,
    }

    impl HarnessConnection {
        fn provider_count(&self) -> usize {
            self.state.providers.lock().unwrap().len()
        }

        fn authenticate(
            &self,
            request: &ConnectionTrustRequest,
        ) -> Option<Arc<dyn PeerScopeHandle>> {
            if request.signal_aborted || request.socket_destroyed {
                return None;
            }
            for provider in self.state.providers.lock().unwrap().iter() {
                if let Some(peer) = provider.authenticate(request) {
                    if !peer.signal_aborted() {
                        return Some(peer);
                    }
                }
            }
            None
        }
    }

    impl DesktopConnection for HarnessConnection {
        fn create_peer(
            &self,
            options: CreatePeerOptions,
        ) -> Result<Arc<dyn PeerScopeHandle>, DesktopAuthenticationError> {
            let peer: Arc<dyn PeerScopeHandle> = Arc::new(DesktopPeer::new(options));
            self.state.created_peers.lock().unwrap().push(peer.clone());
            Ok(peer)
        }

        fn register_authentication_provider(
            &self,
            provider: Arc<dyn AuthenticationProvider>,
        ) -> Result<Box<dyn FnOnce() + Send>, DesktopAuthenticationError> {
            self.state.providers.lock().unwrap().push(provider.clone());
            let state = self.state.clone();
            Ok(Box::new(move || {
                state
                    .providers
                    .lock()
                    .unwrap()
                    .retain(|candidate| !Arc::ptr_eq(candidate, &provider));
            }))
        }
    }

    fn cookie_request(value: &str) -> ConnectionTrustRequest {
        ConnectionTrustRequest::new(RequestHeaders::node_single(format!(
            "{DESKTOP_SESSION_COOKIE}={value}"
        )))
    }

    #[test]
    fn duplicate_and_malformed_cookies_are_rejected() {
        let secret = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ"; // 43 chars
        assert!(authenticate_desktop_cookie(
            Some(&format!("a=1; dsh-desktop-session={secret}")),
            secret
        ));
        assert!(!authenticate_desktop_cookie(
            Some(&format!(
                "dsh-desktop-session={secret};dsh-desktop-session={secret}"
            )),
            secret
        ));
        assert!(!authenticate_desktop_cookie(
            Some("dsh-desktop-session=too-short"),
            secret
        ));
        assert!(!authenticate_desktop_cookie(None, secret));
        assert!(!authenticate_desktop_cookie(Some(""), secret));
    }

    #[test]
    fn javascript_trim_whitespace_semantics_are_exact() {
        let secret = "A".repeat(43);
        assert!(authenticate_desktop_cookie(
            Some(&format!("dsh-desktop-session=\u{feff}{secret}\u{feff}")),
            &secret
        ));
        assert!(!authenticate_desktop_cookie(
            Some(&format!("dsh-desktop-session=\u{0085}{secret}")),
            &secret
        ));
        assert!(!authenticate_desktop_cookie(
            Some(&format!("\u{0085}dsh-desktop-session={secret}")),
            &secret
        ));
        assert!(authenticate_desktop_cookie(
            Some(&format!(" \t dsh-desktop-session = {secret}\r\n")),
            &secret
        ));
    }

    #[test]
    fn node_ascii_encoding_not_utf8_len_decides_secret_comparison() {
        let ascii = "A".repeat(43);
        let encoded_as_unicode: String = ascii
            .bytes()
            .map(|byte| char::from_u32(0x0100 + u32::from(byte)).unwrap())
            .collect();
        assert_eq!(encoded_as_unicode.len(), 86);
        assert!(authenticate_desktop_cookie(
            Some(&format!("dsh-desktop-session={ascii}")),
            &encoded_as_unicode
        ));
    }

    #[test]
    fn apply_reads_secret_once_and_reuses_one_owner_peer() {
        let secret = "A".repeat(43);
        let reads = Arc::new(AtomicUsize::new(0));
        let read_count = reads.clone();
        let secret_for_config = secret.clone();
        let connection = HarnessConnection::default();
        let handle = apply(
            &connection,
            Config::new(move || {
                read_count.fetch_add(1, Ordering::SeqCst);
                secret_for_config.clone()
            }),
        )
        .unwrap();

        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(connection.provider_count(), 1);
        assert_eq!(connection.state.created_peers.lock().unwrap().len(), 1);
        let first = connection.authenticate(&cookie_request(&secret)).unwrap();
        let second = connection
            .authenticate(&ConnectionTrustRequest::new(RequestHeaders::node_single(
                format!("other=1; dsh-desktop-session={secret}"),
            )))
            .unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(Arc::ptr_eq(&first, &handle.peer()));
        assert_eq!(first.principal(), Principal::Owner);
        assert_eq!(first.interactions(), ConnectionInteractions::Answer);
        assert_eq!(first.id().len(), 36);
    }

    #[test]
    fn header_representations_match_fetch_and_node_branches() {
        let secret = "A".repeat(43);
        let connection = HarnessConnection::default();
        let handle = apply(
            &connection,
            Config::new({
                let secret = secret.clone();
                move || secret.clone()
            }),
        )
        .unwrap();

        let fetch = ConnectionTrustRequest::new(RequestHeaders::fetch(Some(format!(
            "dsh-desktop-session={secret}"
        ))));
        assert!(handle.authenticate(&fetch).is_some());

        let repeated_fetch = ConnectionTrustRequest::new(RequestHeaders::fetch_from_entries([
            ("Cookie", "other=1"),
            ("cookie", &format!("dsh-desktop-session={secret}")),
        ]));
        assert!(handle.authenticate(&repeated_fetch).is_some());

        let node_array = ConnectionTrustRequest::new(RequestHeaders::node(Some(
            NodeHeaderValue::Multiple(vec![format!("dsh-desktop-session={secret}")]),
        )));
        assert!(handle.authenticate(&node_array).is_none());

        let missing = ConnectionTrustRequest::new(RequestHeaders::fetch(None));
        assert!(handle.authenticate(&missing).is_none());
        assert!(handle.authenticate(&cookie_request("wrong")).is_none());
    }

    #[test]
    fn disposal_withdraws_provider_and_aborts_shared_peer() {
        let secret = "A".repeat(43);
        let connection = HarnessConnection::default();
        let handle = apply(
            &connection,
            Config::new({
                let secret = secret.clone();
                move || secret.clone()
            }),
        )
        .unwrap();
        let peer = handle.peer();
        assert!(connection.authenticate(&cookie_request(&secret)).is_some());

        handle.dispose();
        assert!(peer.signal_aborted());
        assert_eq!(connection.provider_count(), 0);
        assert!(connection.authenticate(&cookie_request(&secret)).is_none());
    }

    #[test]
    fn failed_registration_tears_down_created_peer() {
        struct FailingConnection {
            peer: Arc<DesktopPeer>,
        }

        impl DesktopConnection for FailingConnection {
            fn create_peer(
                &self,
                _options: CreatePeerOptions,
            ) -> Result<Arc<dyn PeerScopeHandle>, DesktopAuthenticationError> {
                Ok(self.peer.clone())
            }

            fn register_authentication_provider(
                &self,
                _provider: Arc<dyn AuthenticationProvider>,
            ) -> Result<Box<dyn FnOnce() + Send>, DesktopAuthenticationError> {
                Err(DesktopAuthenticationError::new(
                    "connection: authentication registry is disposed",
                ))
            }
        }

        let peer = Arc::new(DesktopPeer::new(CreatePeerOptions::OWNER));
        let connection = FailingConnection { peer: peer.clone() };
        let error = apply(&connection, Config::new(|| "A".repeat(43))).unwrap_err();
        assert_eq!(
            error.message(),
            "connection: authentication registry is disposed"
        );
        assert!(peer.signal_aborted());
    }

    #[test]
    fn peer_id_type_remains_display_compatible_with_random_uuid() {
        let id = PeerId::new_random();
        assert_eq!(id.to_string(), id.as_str());
        assert_eq!(id.as_str().len(), 36);
    }
}
