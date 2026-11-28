//! Public request, response, error, configuration, and cross-lane facade
//! vocabulary for the frontend-static fallback resource.

use std::fmt;
use std::io;

use dsh_prelude::anyhow;
use serde::{Deserialize, Serialize};
use url::Url;

/// Stable Cordis plugin name (`name` in the TypeScript module).
pub const NAME: &str = "frontend-static";

/// Required services, in the same order as the TypeScript `inject` array.
pub const INJECT: [&str; 2] = ["webServer", "connection"];

/// Exact `text/html` Content-Type used by both index entry points.
pub const HTML_MIME: &str = "text/html; charset=utf-8";

/// Plugin configuration. Serde keeps the externally authored `distIndex`
/// spelling used by cordis.yml.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Absolute path of `index.html` inside the dist root.
    #[serde(rename = "distIndex")]
    pub dist_index: String,
}

/// HTTP method vocabulary needed by the fallback. Unknown and extension
/// methods retain their original casing in `Other`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Other(String),
}

impl Method {
    pub fn new(method: impl AsRef<str>) -> Self {
        match method.as_ref() {
            "GET" => Self::Get,
            "HEAD" => Self::Head,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Other(method) => method,
        }
    }

    pub fn is_get_or_head(&self) -> bool {
        matches!(self, Self::Get | Self::Head)
    }
}

impl fmt::Display for Method {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The Fetch `Request` state consumed by the oracle implementation. URL
/// parsing has already happened in [`Url`], including WHATWG dot-segment
/// normalization; `path` decoding itself remains strict and happens here.
#[derive(Clone, Debug)]
pub struct StaticRequest {
    pub method: Method,
    pub url: Url,
    /// Header names are stored as supplied; lookup follows Fetch `Headers.get`
    /// case-insensitively and joins repeated values with `, `.
    pub headers: Vec<(String, String)>,
}

impl StaticRequest {
    pub fn new(method: Method, url: Url) -> Self {
        Self {
            method,
            url,
            headers: Vec::new(),
        }
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn header(&self, name: &str) -> Option<String> {
        let mut values = self
            .headers
            .iter()
            .filter(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str());
        let first = values.next()?;
        let mut joined = first.to_owned();
        for value in values {
            joined.push_str(", ");
            joined.push_str(value);
        }
        Some(joined)
    }
}

/// A wire-neutral response carrying the exact status, headers, and bytes the
/// fallback produced. HEAD responses have an empty body after all GET-time
/// reads, validation, rendering, and error behavior have run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl StaticResponse {
    pub fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Cancellation state of a browser/in-process request. This narrow facade is
/// implemented by the host webserver lane; this crate only needs the boolean
/// observation that backs `signal.throwIfAborted()`.
pub trait AbortSignal: Send + Sync {
    fn is_aborted(&self) -> bool;
}

/// A request that never aborts, useful for tests and synchronous in-process reads.
#[derive(Clone, Copy, Debug, Default)]
pub struct NeverAbort;

impl AbortSignal for NeverAbort {
    fn is_aborted(&self) -> bool {
        false
    }
}

/// The Connection peer surface used by index rendering. The connection lane
/// owns identity, principal data, and disposal; the fallback only observes the
/// peer abort signal before injecting the page.
pub trait PeerScope: Send + Sync {
    fn is_disposed(&self) -> bool;
}

/// A peer that remains live. Public assets do not inspect the peer, while
/// trusted tests can use this for an in-process index render.
#[derive(Clone, Copy, Debug, Default)]
pub struct LivePeer;

impl PeerScope for LivePeer {
    fn is_disposed(&self) -> bool {
        false
    }
}

/// Cross-lane webserver facade for `ctx.webServer.renderIndex(html, peer)`.
/// Implementations run structured injection rows first and raw index taps
/// second; this crate supplies the resulting document base afterwards.
pub trait IndexRenderer<P: ?Sized>: Send + Sync {
    fn render_index(&self, html: &str, peer: &P) -> Result<String, anyhow::Error>;
}

/// The fallback auth classes used by the host webserver seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthRequirement {
    Required,
    Anonymous,
}

/// Errors reject the resource promise in the TypeScript implementation. The
/// webserver maps unexpected filesystem/path/render failures to its 400 guard;
/// abort errors remain cancellation rather than a served response.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("request URL pathname contains a malformed or invalid percent escape")]
    MalformedPathEscape,
    #[error("static request was aborted")]
    RequestAborted,
    #[error("index peer was disposed before rendering")]
    PeerDisposed,
    #[error("index rendering failed")]
    Render(#[source] anyhow::Error),
    #[error("filesystem failure while serving the dist: {0}")]
    Io(#[from] io::Error),
}

/// Registration facade the webserver lane implements when it owns the single
/// fallback seat. Returning a disposer preserves the Cordis effect/HMR
/// contract: invoking the disposer releases the seat without
/// touching unrelated routes. This crate supplies the [`crate::units::u009b::FallbackResource`]
/// value; route admission and dispatch remain webserver responsibilities.
pub trait FallbackSeatRegistry {
    fn register_fallback(
        &mut self,
        fallback: crate::units::u009b::FallbackResource,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;
}
