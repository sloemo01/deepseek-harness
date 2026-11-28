//! General-settings package entry contract and Desktop update carrier types.
//!
//! The oracle file is type-only because Electron injected these narrow objects
//! into the browser. In the native rewrite this module is the typed boundary
//! implemented by the Desktop shell and consumed by General settings rows.

use std::{future::Future, pin::Pin, rc::Rc};

use dsh_prelude::serde::{Deserialize, Serialize};

/// Platform-local future used by the shell bridge. Like the oracle preload
/// objects, these callbacks are affine UI operations rather than cancellation
/// tokens owned by the settings row.
pub type BridgeReply<T> = Pin<Box<dyn Future<Output = T> + 'static>>;
/// Removes one window-local subscription.
pub type Unsubscribe = Box<dyn FnOnce() + 'static>;

/// Classified failure copy selected by the locale without exposing raw updater diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum DesktopUpdateFailureKind {
    Configuration,
    Check,
    CheckNetwork,
    Download,
    DownloadNetwork,
    DownloadSpace,
    DownloadPermission,
    DownloadBusy,
    Install,
    InstallNetwork,
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

/// Public semantic preload fields consumed by the settings row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DesktopUpdatePresentation {
    pub phase: DesktopUpdatePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<DesktopUpdateFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_error: Option<DesktopChannelError>,
}

impl DesktopUpdatePresentation {
    pub fn idle() -> Self {
        Self::default()
    }
}

impl Default for DesktopUpdatePhase {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum DesktopUpdatePhase {
    Idle,
    Checking,
    Available,
    Downloading,
    Verifying,
    Installing,
    Ready,
    Error,
}

/// Shared carrier status for the account row and collapsed sidebar badge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopUpdateView {
    pub presentation: Option<DesktopUpdatePresentation>,
    pub failed: bool,
    pub opening: bool,
}

/// Shell-owned channel choices exposed through the isolated preload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum DesktopChannelError {
    Read,
    Format,
    Channel,
    Cleanup,
}

/// Current runtime selection and application status; failure never implies a successful switch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DesktopChannelState {
    pub channel: Option<DesktopUpdateChannel>,
    pub packaged_channel: DesktopUpdateChannel,
    pub changing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<DesktopChannelError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum DesktopChannelChangeFailure {
    Save,
    Format,
    Permission,
    Apply,
    Uncertain,
}

/// Outcome of one UI action; failures are not global updater state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "lowercase")]
pub enum DesktopChannelChangeResult {
    Applied {
        state: DesktopChannelState,
    },
    Unchanged {
        state: DesktopChannelState,
    },
    Failed {
        state: DesktopChannelState,
        reason: DesktopChannelChangeFailure,
    },
}

/// Transport or carrier failure without updater diagnostics. Classified operation
/// failures remain values inside [`DesktopChannelChangeResult`]; this error is only
/// the unreliable-call case the TypeScript preload represents as a rejected Promise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopBridgeFailure {
    Unavailable,
}

/// UI choices persist in the shell configuration, independently of Host settings.
pub trait DesktopChannelBridge {
    /// Current shell selection and application status, without reading disk again.
    fn get(&self) -> BridgeReply<Result<DesktopChannelState, DesktopBridgeFailure>>;
    /// Persist and apply one explicit user choice. This does not authorize installation.
    fn set(
        &self,
        channel: DesktopUpdateChannel,
    ) -> BridgeReply<Result<DesktopChannelChangeResult, DesktopBridgeFailure>>;
    /// Receives changes made from any Desktop window; the result removes this window's subscription.
    fn subscribe(&self, listener: Box<dyn Fn(DesktopChannelState) + 'static>) -> Unsubscribe;
}

/// Optional carrier API; it cannot select artifacts or authorize installation.
pub trait DesktopUpdateBridge {
    fn channels(&self) -> Option<Rc<dyn DesktopChannelBridge>>;
    fn status(&self) -> BridgeReply<Result<DesktopUpdatePresentation, DesktopBridgeFailure>>;
    fn open(&self) -> BridgeReply<Result<(), DesktopBridgeFailure>>;
    fn subscribe(&self, listener: Box<dyn Fn(DesktopUpdatePresentation) + 'static>) -> Unsubscribe;
}

/// Runtime preferences projected to the client. The value is volatile in the
/// Host settings document: it may be absent or change outside this process.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GeneralPluginConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub welcome_notice_version: Option<String>,
}

/// Narrow native facade for the settings presentation dependency used by the
/// package entrypoint.
pub trait SettingsPresentation {
    fn configure_auto(&self, auto: bool);
}

/// Package entry behavior: use the shared settings form with automatic
/// presentation disabled. There is no other Host side effect in this plugin.
pub fn apply_general_host_entry(settings: &dyn SettingsPresentation) {
    settings.configure_auto(false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{json, to_value};

    #[test]
    fn update_presentation_uses_the_public_semantic_wire_names() {
        let value = to_value(DesktopUpdatePresentation {
            phase: DesktopUpdatePhase::Downloading,
            version: Some("1.2.3".into()),
            percent: Some(42.5),
            failure: Some(DesktopUpdateFailureKind::DownloadNetwork),
            configuration_error: None,
        })
        .unwrap();
        assert_eq!(
            value,
            json!({
                "phase": "downloading",
                "version": "1.2.3",
                "percent": 42.5,
                "failure": "download-network"
            })
        );
    }

    #[test]
    fn channel_result_keeps_failure_local_to_one_action() {
        let state = DesktopChannelState {
            channel: Some(DesktopUpdateChannel::Nightly),
            packaged_channel: DesktopUpdateChannel::Stable,
            changing: false,
            error: None,
        };
        let value = to_value(DesktopChannelChangeResult::Failed {
            state,
            reason: DesktopChannelChangeFailure::Apply,
        })
        .unwrap();
        assert_eq!(value["kind"], "failed");
        assert_eq!(value["reason"], "apply");
        assert_eq!(value["state"]["packagedChannel"], "stable");
    }

    #[test]
    fn welcome_notice_version_is_optional_and_camel_case() {
        let config = GeneralPluginConfig {
            welcome_notice_version: Some("2026.1".into()),
        };
        assert_eq!(
            to_value(config).unwrap(),
            json!({"welcomeNoticeVersion": "2026.1"})
        );
        let config: GeneralPluginConfig = dsh_prelude::serde_json::from_str("{}").unwrap();
        assert_eq!(config.welcome_notice_version, None);
    }
}
