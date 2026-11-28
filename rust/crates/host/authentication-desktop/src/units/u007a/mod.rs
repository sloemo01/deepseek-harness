//! Migration unit `u007a`: Desktop private-credential verifier.
//!
//! The credential is accepted only as exactly one well-formed
//! `dsh-desktop-session` cookie, compared in constant time. It never enters a
//! browser cookie jar; desktop startup supplies it in memory.

mod plugin;
mod types;

pub use plugin::{
    DesktopAuthenticationHandle, DesktopAuthenticationProvider, apply, authenticate_desktop_cookie,
    authenticate_desktop_cookie_bytes, desktop_session_cookie,
};
pub use types::{
    AuthenticationProvider, Config, ConnectionInteractions, ConnectionTrustRequest,
    CreatePeerOptions, DESKTOP_SESSION_COOKIE, DesktopAuthenticationError, DesktopConnection,
    DesktopPeer, INJECT, NodeHeaderValue, PLUGIN_NAME, PeerId, PeerScopeHandle, Principal,
    RequestHeaders, node_ascii_buffer,
};
