//! Migration unit `u169b`: native sidebar Browser.
//!
//! This unit implements the browser package's navigation contract in native
//! Rust: strict HTTP(S) address parsing, bounded restorable history,
//! generation-tagged carrier loads, sandbox policy state, explicit restore,
//! persisted per-tab checkpoints, localized chrome and a GPUI toolbar/body.
//! The actual web rendering engine is intentionally behind the carrier seam in
//! `frame::MemoryBrowserFrame`; no WebView or browser toolkit is hardwired into
//! the product shell.

pub mod controller;
pub mod frame;
pub mod locales;
pub mod model;
pub mod navigation;
pub mod view;

pub use controller::{
    BrowserController, BrowserControllerState, BrowserControllers, BrowserState, SharedBrowserStore,
};
pub use frame::{
    BrowserAddressState, BrowserFrameState, BrowserLoadError, BrowserRenderRequest,
    MemoryBrowserFrame,
};
pub use model::{
    BrowserAddressFailure, BrowserFailure, BrowserHistoryEntry, BrowserLoadRequest,
    BrowserNavigationStatus, BrowserTabState, BrowserTarget, BrowserTargetKind,
    MAX_BROWSER_URL_LENGTH, browser_address_checkpoint, current_browser_target,
    parse_browser_address,
};
pub use navigation::{BrowserNavigation, MAX_BROWSER_HISTORY};
pub use view::BrowserTabView;

/// The tab kind this package owns.
pub const BROWSER_KIND: &str = "browser";
/// This implementation's identity in the right-sidebar tab system.
pub const BROWSER_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-browser";
/// Fixed iframe policy retained as the security contract for a carrier that
/// embeds legacy web content through the compatibility bridge.
pub const WEB_BROWSER_SANDBOX: &str =
    "allow-scripts allow-forms allow-same-origin allow-popups allow-popups-to-escape-sandbox";
