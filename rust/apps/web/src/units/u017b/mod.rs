//! Migration unit `u017b`: Web entry boot compatibility contract.
//!
//! The native product UI is GPUI, not this legacy browser bundle. This unit
//! implements only the externally visible boot-state and error contract that
//! native shell/web adapters must preserve while replacing the browser client.

use std::fmt;

/// Exact browser failure for a missing root element.
pub const MISSING_ROOT_ERROR: &str = "web app: missing #root";
/// Exact Desktop readiness failure.
pub const MISSING_BOOT_READINESS_ERROR: &str = "desktop web: boot readiness is missing";
/// Exact Node-module browser stub failure.
pub const NODE_MODULE_BROWSER_ERROR: &str = "node:module is not available in the browser";
/// Exact preview image path prefix.
pub const PREVIEW_IMAGE_PREFIX: &str = "preview/";

/// Error value supplied to the boot failure reporter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebBootError(pub String);

impl WebBootError {
    /// TypeScript `String(reason)` conversion semantics for non-Error reasons.
    pub fn from_unknown(reason: &str) -> Self {
        Self(reason.to_owned())
    }

    pub fn missing_root() -> Self {
        Self(MISSING_ROOT_ERROR.into())
    }

    pub fn missing_readiness() -> Self {
        Self(MISSING_BOOT_READINESS_ERROR.into())
    }

    pub fn script_load(src: &str) -> Self {
        Self(format!("desktop web: failed to load {src}"))
    }
}

impl fmt::Display for WebBootError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
impl std::error::Error for WebBootError {}

/// Transport globals established only after Desktop boot readiness returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopTransport {
    pub owns_host: bool,
    pub stream_base_url: String,
}

impl DesktopTransport {
    pub fn host_owned(stream_base_url: impl Into<String>) -> Self {
        Self {
            owns_host: true,
            stream_base_url: stream_base_url.into(),
        }
    }
}

/// Ready payload returned by the Desktop private boot bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopBootReady {
    pub injections: Vec<String>,
    pub stream_base_url: String,
}

/// State machine for applying stock index injections before resolving the
/// readiness gate. Script failure rejects the gate and never marks completion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopBootGate {
    Pending,
    Applying { loaded: usize },
    Resolved,
    Rejected(String),
}

impl DesktopBootGate {
    /// Plan the exact ordered script URLs. Injection order is significant.
    pub fn begin(ready: &DesktopBootReady) -> (Self, Vec<String>) {
        (
            Self::Applying { loaded: 0 },
            ready.injections.clone(),
        )
    }

    pub fn script_loaded(&mut self, total: usize) {
        if let Self::Applying { loaded } = self {
            *loaded += 1;
            if *loaded >= total {
                *self = Self::Resolved;
            }
        }
    }

    pub fn script_failed(&mut self, src: &str) {
        if matches!(self, Self::Applying { .. }) {
            *self = Self::Rejected(WebBootError::script_load(src).0);
        }
    }
}

/// Select Web startup behavior. Browser mode uses no failure bridge; Desktop
/// mode reports failures to the private Host bridge instead of throwing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebEntryMode {
    Browser,
    DesktopBridge,
}

/// Construct the preview runtime locator exactly as the HTML bootstrap does.
pub fn preview_image_path(image_file_name: &str) -> String {
    format!("{PREVIEW_IMAGE_PREFIX}{image_file_name}")
}

/// Browser Node-module stand-in: reaching this function is always a bug and
/// must fail loud rather than emulate module loading.
pub fn create_node_module_stub_error() -> WebBootError {
    WebBootError(NODE_MODULE_BROWSER_ERROR.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_resolves_only_after_every_script() {
        let ready = DesktopBootReady {
            injections: vec!["a.js".into(), "b.js".into()],
            stream_base_url: "/stream".into(),
        };
        let (mut gate, scripts) = DesktopBootGate::begin(&ready);
        assert_eq!(scripts, ready.injections);
        gate.script_loaded(2);
        assert!(matches!(gate, DesktopBootGate::Applying { loaded: 1 }));
        gate.script_loaded(2);
        assert_eq!(gate, DesktopBootGate::Resolved);
    }

    #[test]
    fn script_failure_has_exact_diagnostic() {
        assert_eq!(WebBootError::script_load("x").to_string(), "desktop web: failed to load x");
    }
}
