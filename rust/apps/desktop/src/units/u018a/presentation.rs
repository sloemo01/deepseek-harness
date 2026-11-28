//! Native presentation-facing lifecycle and bridge contracts for the isolated Desktop
//! welcome, mandatory-update, and update-dialog surfaces.
//!
//! The Electron oracle exposes these contracts through preload scripts. GPUI uses typed
//! native endpoints instead of a browser bridge, but preserves the same endpoint gating,
//! argument parsing, subscription disposal, analytics preflight, and mount lifecycle.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use dsh_prelude::{
    anyhow::{Result, anyhow},
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

/// Private native welcome channels. Names remain stable for host-shell protocol evidence.
pub mod welcome_ipc {
    pub const SAVE_API_KEY: &str = "dsh-welcome:save-api-key";
    pub const ANALYTICS: &str = "dsh-welcome:analytics";
    pub const ANALYTICS_ENABLED: &str = "dsh-welcome:analytics-enabled";
    pub const SKIP: &str = "dsh-welcome:skip";
    pub const START: &str = "dsh-welcome:start";
    pub const CANCEL: &str = "dsh-welcome:cancel";
    pub const COPY_LINK: &str = "dsh-welcome:copy-link";
    pub const STATE: &str = "dsh-welcome:state";
    pub const TAKE_NOTICE: &str = "dsh-welcome:take-notice";
}

/// Update-dialog bridge channel names.
pub mod update_dialog_ipc {
    pub const STATUS: &str = "dsh-update-dialog:status";
    pub const RESPOND: &str = "dsh-update-dialog:respond";
    pub const CHANGED: &str = "dsh-update-dialog:changed";
}

/// One-time notification retained by the shell until Welcome receives it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum WelcomeNotice {
    SessionExpired,
}

/// Credential writes return a safe outcome without exposing Host diagnostics.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WelcomeSaveResult {
    pub ok: bool,
}

/// Parse the locale argument supplied to the isolated welcome surface.
pub fn welcome_locale_from_arguments(arguments: &[String]) -> Result<String> {
    const PREFIX: &str = "--dsh-welcome-locale=";
    arguments
        .iter()
        .find_map(|argument| argument.strip_prefix(PREFIX))
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("desktop welcome: missing window locale"))
}

/// Whether the mandatory-update bridge may be installed for a document URL.
pub fn mandatory_update_bridge_allowed(location_href: &str) -> bool {
    location_href == "dsh-app://shell/mandatory-update.html"
}

/// Whether the update-dialog bridge may be installed for a document URL.
pub fn update_dialog_bridge_allowed(location_href: &str) -> bool {
    location_href == "dsh-app://shell/update-dialog.html"
}

/// Analytics events are forwarded only after the current effective collection policy
/// has been read and approved. This type preserves that ordering without a browser IPC hop.
pub struct WelcomeAnalytics<T> {
    enabled: T,
    forwarded: Mutex<Vec<(String, Value)>>,
}

impl<T> WelcomeAnalytics<T>
where
    T: Fn() -> bool + Send + Sync,
{
    pub fn new(enabled: T) -> Self {
        Self {
            enabled,
            forwarded: Mutex::new(Vec::new()),
        }
    }

    pub fn event(&self, name: impl Into<String>, attributes: Value) {
        if !(self.enabled)() {
            return;
        }
        self.forwarded
            .lock()
            .expect("welcome analytics poisoned")
            .push((name.into(), attributes));
    }

    pub fn forwarded(&self) -> Vec<(String, Value)> {
        self.forwarded
            .lock()
            .expect("welcome analytics poisoned")
            .clone()
    }
}

/// Native subscription handle equivalent to the disposer returned by the preload APIs.
pub struct BridgeSubscription {
    active: Arc<AtomicBool>,
    on_drop: Option<Box<dyn FnOnce() + Send>>,
}

impl BridgeSubscription {
    pub fn new(on_drop: impl FnOnce() + Send + 'static) -> (Self, Arc<AtomicBool>) {
        let active = Arc::new(AtomicBool::new(true));
        (
            Self {
                active: Arc::clone(&active),
                on_drop: Some(Box::new(on_drop)),
            },
            active,
        )
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }
}

impl Drop for BridgeSubscription {
    fn drop(&mut self) {
        self.active.store(false, Ordering::SeqCst);
        if let Some(on_drop) = self.on_drop.take() {
            on_drop();
        }
    }
}

/// Mount lifecycle of the standalone Welcome renderer. `WelcomeMount::mount` is the
/// native equivalent of the oracle's synchronous initial React render: the surface is
/// either fully installed before first reveal or construction fails.
pub struct WelcomeMount {
    root_present: bool,
    mounted: bool,
    unmounted: bool,
}

impl WelcomeMount {
    pub fn mount(root_present: bool) -> Result<Self> {
        if !root_present {
            return Err(anyhow!("desktop welcome: missing React root"));
        }
        Ok(Self {
            root_present,
            mounted: true,
            unmounted: false,
        })
    }

    /// `pagehide` unmounts once. Later lifecycle events are ignored.
    pub fn pagehide(&mut self) {
        if self.mounted && !self.unmounted {
            self.unmounted = true;
            self.mounted = false;
        }
    }

    pub fn is_mounted(&self) -> bool {
        self.mounted
    }

    pub fn is_unmounted(&self) -> bool {
        self.unmounted
    }

    pub fn root_present(&self) -> bool {
        self.root_present
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_locale_uses_first_prefixed_argument() {
        assert_eq!(
            welcome_locale_from_arguments(&[
                "electron".into(),
                "--dsh-welcome-locale=zh-CN".into(),
                "--dsh-welcome-locale=en".into(),
            ])
            .unwrap(),
            "zh-CN"
        );
        assert!(welcome_locale_from_arguments(&[]).is_err());
    }

    #[test]
    fn mount_unmounts_once() {
        assert!(WelcomeMount::mount(false).is_err());
        let mut mount = WelcomeMount::mount(true).unwrap();
        assert!(mount.is_mounted());
        mount.pagehide();
        assert!(mount.is_unmounted());
        mount.pagehide();
        assert!(mount.is_unmounted());
    }

    #[test]
    fn bridge_urls_are_exact() {
        assert!(mandatory_update_bridge_allowed(
            "dsh-app://shell/mandatory-update.html"
        ));
        assert!(!mandatory_update_bridge_allowed(
            "dsh-app://shell/update-dialog.html"
        ));
        assert!(update_dialog_bridge_allowed(
            "dsh-app://shell/update-dialog.html"
        ));
    }
}
