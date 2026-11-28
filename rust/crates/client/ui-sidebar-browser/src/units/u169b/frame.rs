//! Carrier-neutral browser frame state and an in-memory navigation provider.
//!
//! The native web-rendering carrier attaches behind `MemoryBrowserFrame`'s
//! request stream: every controlled load is generation-tagged, and load events
//! are accepted only for the generation rendered by the carrier. This keeps the
//! sidebar browser's externally visible navigation, persistence, sandbox and
//! failure semantics independent of any WebView or browser toolkit.

use super::model::{
    BrowserLoadRequest, BrowserNavigationStatus, BrowserTabState, BrowserTarget,
    current_browser_target,
};
use super::navigation::BrowserNavigation;

/// A loading failure, optionally carrying the underlying browser's diagnostic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowserLoadError {
    pub code: Option<i32>,
    pub description: Option<String>,
}

/// State consumed by common browser chrome, without carrier identifiers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserFrameState {
    pub target: Option<BrowserTarget>,
    pub address: BrowserAddressState,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub error: Option<BrowserLoadError>,
    pub sandbox_enabled: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowserAddressState {
    #[default]
    Empty,
    Requested,
    Observed,
    Unknown,
}

/// Create idle navigation state without a page target.
pub fn empty_browser_frame() -> BrowserFrameState {
    BrowserFrameState {
        target: None,
        address: BrowserAddressState::Empty,
        loading: false,
        can_go_back: false,
        can_go_forward: false,
        error: None,
        sandbox_enabled: None,
    }
}

/// One generation-tagged request the carrier must render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserRenderRequest {
    pub target: BrowserTarget,
    pub revision: u64,
    pub sandboxed: bool,
}

/// In-memory implementation of the iframe provider semantics.
///
/// It deliberately does not render web content. Native carrier integrations
/// consume `pending_requests` and report `handle_loaded` / `handle_load_failed`
/// with the generation they actually committed. All history, retry, sandbox
/// and unknown-address behavior is implemented here and testable without a DOM.
#[derive(Clone, Debug)]
pub struct MemoryBrowserFrame {
    navigation: BrowserNavigation,
    sandboxed: bool,
    error: Option<BrowserLoadError>,
    disposed: bool,
    started: bool,
    pending_requests: Vec<BrowserRenderRequest>,
}

impl MemoryBrowserFrame {
    pub fn new(initial: Option<BrowserTabState>) -> Self {
        Self {
            navigation: BrowserNavigation::new(initial.unwrap_or_default()),
            sandboxed: true,
            error: None,
            disposed: false,
            started: false,
            pending_requests: Vec::new(),
        }
    }

    pub fn state(&self) -> BrowserFrameState {
        let state = self.navigation.snapshot();
        let target = if self.started {
            current_browser_target(Some(state)).cloned()
        } else {
            None
        };
        BrowserFrameState {
            address: if target.is_none() {
                BrowserAddressState::Empty
            } else if matches!(state.navigation, BrowserNavigationStatus::Unknown { .. }) {
                BrowserAddressState::Unknown
            } else {
                BrowserAddressState::Requested
            },
            loading: matches!(state.navigation, BrowserNavigationStatus::Loading { .. })
                && self.error.is_none(),
            can_go_back: self.navigation.can_go_back(),
            can_go_forward: self.navigation.can_go_forward(),
            error: self.error.clone(),
            sandbox_enabled: Some(self.sandboxed),
            target,
        }
    }

    pub fn navigation_state(&self) -> BrowserTabState {
        self.navigation.snapshot().clone()
    }

    pub fn pending_requests(&self) -> &[BrowserRenderRequest] {
        &self.pending_requests
    }

    pub fn load_url(&mut self, target: BrowserTarget) {
        if self.disposed {
            return;
        }
        let request = if current_browser_target(Some(self.navigation.snapshot()))
            .map(|current| current.url.as_str())
            == Some(target.url.as_str())
        {
            self.navigation.reload()
        } else {
            Some(self.navigation.navigate(target))
        };
        if let Some(request) = request {
            self.load(request);
        }
    }

    pub fn go_back(&mut self) {
        if !self.disposed {
            if let Some(request) = self.navigation.back() {
                self.load(request);
            }
        }
    }

    pub fn go_forward(&mut self) {
        if !self.disposed {
            if let Some(request) = self.navigation.forward() {
                self.load(request);
            }
        }
    }

    pub fn reload(&mut self) {
        if !self.disposed {
            if let Some(request) = self.navigation.reload() {
                self.load(request);
            }
        }
    }

    pub fn set_sandbox(&mut self, enabled: bool) {
        if self.disposed || enabled == self.sandboxed {
            return;
        }
        self.sandboxed = enabled;
        if self.state().target.is_some() {
            self.reload();
        }
    }

    /// Record a controlled load or a later navigation to an unreadable address.
    pub fn handle_loaded(&mut self, revision: u64) {
        if self.disposed {
            return;
        }
        self.navigation.frame_loaded(revision);
    }

    /// Publish a failure only for the current document generation.
    pub fn handle_load_failed(
        &mut self,
        revision: u64,
        code: Option<i32>,
        description: Option<String>,
    ) {
        if self.disposed
            || self
                .navigation
                .snapshot()
                .request
                .as_ref()
                .map(|request| request.revision)
                != Some(revision)
        {
            return;
        }
        self.error = Some(BrowserLoadError { code, description });
    }

    pub fn dispose(&mut self) {
        self.disposed = true;
        self.pending_requests.clear();
    }

    pub fn disposed(&self) -> bool {
        self.disposed
    }

    fn load(&mut self, request: BrowserLoadRequest) {
        self.error = None;
        self.started = true;
        self.pending_requests.push(BrowserRenderRequest {
            target: request.target,
            revision: request.revision,
            sandboxed: self.sandboxed,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u169b::model::{BrowserTargetKind, parse_browser_address};

    fn target(url: &str) -> BrowserTarget {
        parse_browser_address(url, None).unwrap()
    }

    #[test]
    fn sandbox_toggle_reloads_current_target() {
        let mut frame = MemoryBrowserFrame::new(None);
        frame.load_url(target("example.com"));
        assert_eq!(frame.pending_requests().len(), 1);
        frame.set_sandbox(false);
        assert_eq!(frame.pending_requests().len(), 2);
        assert!(!frame.pending_requests()[1].sandboxed);
        assert_eq!(frame.state().target.unwrap().kind, BrowserTargetKind::Https);
    }

    #[test]
    fn failure_must_match_current_generation() {
        let mut frame = MemoryBrowserFrame::new(None);
        frame.load_url(target("example.com"));
        let revision = frame.pending_requests()[0].revision;
        frame.handle_load_failed(revision + 1, Some(1), None);
        assert!(frame.state().error.is_none());
        frame.handle_load_failed(revision, Some(-3), Some("failed".into()));
        assert_eq!(frame.state().error.unwrap().code, Some(-3));
        assert!(!frame.state().loading);
    }
}
