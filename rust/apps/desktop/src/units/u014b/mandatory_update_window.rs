//! Shell-owned modal policy UI state and action authorization.
//!
//! The Electron oracle wires this state machine to an isolated shell page and
//! native recovery dialogs. In the native rewrite the rendering surface is
//! GPUI-owned outside this unit, while this module preserves the action,
//! confirmation, deferral, navigation, and stale-revision behavior exactly.

use std::sync::Arc;

use dsh_prelude::anyhow::{bail, ensure};
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::sync::{Mutex, oneshot};

use super::mandatory_update_policy::{DesktopPolicyState, desktop_policy_page};

/// Desktop release update state rendered by desktop-owned UI.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopUpdateState {
    pub phase: DesktopUpdatePhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub technical_details: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_operation: Option<DesktopUpdateOperation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preparation_failure: Option<DesktopUpdatePreparationFailureKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_failure: Option<DesktopUpdateDownloadFailure>,
}

impl Default for DesktopUpdatePhase {
    fn default() -> Self {
        Self::Idle
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateOperation {
    Check,
    Download,
    Install,
    Configuration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum DesktopUpdatePreparationFailureKind {
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum DesktopUpdateDownloadFailure {
    Space,
    Permission,
    Busy,
}

/// A renderer action never carries a URL or authorizes a different version.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum MandatoryUpdateAction {
    Refresh,
    Download,
    Install,
    Later,
    Page,
    Copy,
}

impl MandatoryUpdateAction {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "refresh" => Self::Refresh,
            "download" => Self::Download,
            "install" => Self::Install,
            "later" => Self::Later,
            "page" => Self::Page,
            "copy" => Self::Copy,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MandatoryConfirmationView {
    pub version: String,
    pub active: bool,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", crate = "dsh_prelude::serde")]
pub enum MandatoryRestartState {
    StoppingTasks,
    Preparing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum MandatoryPageState {
    Requested,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", crate = "dsh_prelude::serde")]
pub enum MandatoryCopyState {
    Copied,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MandatoryNavigationView {
    pub page: MandatoryPageState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy: Option<MandatoryCopyState>,
}

/// Combined view rendered as text by the shell-owned page.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct MandatoryUpdateView {
    pub locale: Value,
    pub policy: DesktopPolicyState,
    pub update: DesktopUpdateState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmation: Option<MandatoryConfirmationView>,
    pub deferred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restart: Option<MandatoryRestartState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub navigation: Option<MandatoryNavigationView>,
}

/// Main-process operations owned by the policy client, updater, and lifecycle.
#[async_trait]
pub trait MandatoryUpdateOperations: Send + Sync {
    fn policy(&self) -> DesktopPolicyState;
    fn update(&self) -> DesktopUpdateState;
    fn locale(&self) -> Value;
    fn mandatory_action_failed_message(&self) -> String;
    fn allowed_page_origins(&self) -> Vec<String>;
    async fn refresh(&self) -> dsh_prelude::anyhow::Result<()>;
    async fn download(&self, version: &str) -> dsh_prelude::anyhow::Result<DesktopUpdateState>;
    async fn install(&self, version: &str) -> dsh_prelude::anyhow::Result<DesktopUpdateState>;
    async fn open_external(&self, url: &str) -> dsh_prelude::anyhow::Result<()>;
    async fn copy_text(&self, text: &str) -> dsh_prelude::anyhow::Result<()>;
    async fn attention_ready(
        &self,
        _version: &str,
        _active: bool,
    ) -> dsh_prelude::anyhow::Result<()> {
        Ok(())
    }
    async fn attention_clear(&self) {}
}

struct Confirmation {
    version: String,
    active: bool,
    revision: u64,
    resolve: oneshot::Sender<bool>,
}

#[derive(Default)]
struct WindowState {
    error: Option<String>,
    confirmation: Option<Confirmation>,
    confirmation_revision: u64,
    deferred: bool,
    restart: Option<MandatoryRestartState>,
    navigation: Option<MandatoryNavigationView>,
    navigation_url: Option<String>,
    navigation_epoch: u64,
    action_running: bool,
    disposed: bool,
}

/// Shell-owned update decision coordinator. It does not authorize downloads
/// implicitly and never accepts a URL from a renderer action.
pub struct DesktopMandatoryUpdateWindow {
    operations: Arc<dyn MandatoryUpdateOperations>,
    state: Mutex<WindowState>,
}

impl DesktopMandatoryUpdateWindow {
    pub fn new(operations: Arc<dyn MandatoryUpdateOperations>) -> Self {
        Self {
            operations,
            state: Mutex::new(WindowState::default()),
        }
    }

    async fn finish_confirmation(&self, approved: bool) {
        let confirmation = self.state.lock().await.confirmation.take();
        self.operations.attention_clear().await;
        if let Some(confirmation) = confirmation {
            let _ = confirmation.resolve.send(approved);
        }
    }

    /// Current shell-owned view. On Windows the oracle substitutes the ready
    /// detail string; locale projection remains the locale owner's responsibility.
    pub async fn view(&self) -> MandatoryUpdateView {
        let state = self.state.lock().await;
        MandatoryUpdateView {
            locale: self.operations.locale(),
            policy: self.operations.policy(),
            update: self.operations.update(),
            error: state.error.clone(),
            confirmation: state.confirmation.as_ref().map(|confirmation| {
                MandatoryConfirmationView {
                    version: confirmation.version.clone(),
                    active: confirmation.active,
                    revision: confirmation.revision,
                }
            }),
            deferred: state.deferred,
            restart: state.restart,
            navigation: state.navigation,
        }
    }

    /// Handle one validated renderer action.
    pub async fn action(
        &self,
        action: MandatoryUpdateAction,
        version: Option<&str>,
        confirmation_revision: Option<u64>,
    ) -> dsh_prelude::anyhow::Result<()> {
        ensure!(
            self.operations.policy().blocking,
            "desktop policy: no mandatory decision is active"
        );
        if matches!(
            action,
            MandatoryUpdateAction::Download
                | MandatoryUpdateAction::Install
                | MandatoryUpdateAction::Later
        ) {
            ensure!(
                version.is_some(),
                "desktop policy: missing confirmed version"
            );
        }
        if matches!(
            action,
            MandatoryUpdateAction::Page | MandatoryUpdateAction::Copy
        ) {
            return self.navigate(action).await;
        }

        let confirmation_result = {
            let state = self.state.lock().await;
            state.confirmation.as_ref().map(|confirmation| {
                (
                    confirmation.version.clone(),
                    confirmation.active,
                    confirmation.revision,
                )
            })
        };
        if let Some((expected_version, active, revision)) = confirmation_result {
            if matches!(
                action,
                MandatoryUpdateAction::Install | MandatoryUpdateAction::Later
            ) {
                ensure!(
                    version == Some(expected_version.as_str())
                        && confirmation_revision == Some(revision),
                    "desktop policy: stale installation confirmation"
                );
                if action == MandatoryUpdateAction::Later {
                    ensure!(active, "desktop policy: no task deferral is offered");
                }
                self.state.lock().await.deferred = action == MandatoryUpdateAction::Later;
                self.finish_confirmation(action == MandatoryUpdateAction::Install)
                    .await;
                return Ok(());
            }
        }
        ensure!(
            action != MandatoryUpdateAction::Later,
            "desktop policy: no installation confirmation"
        );

        let mut guard = self.state.lock().await;
        if guard.action_running {
            drop(guard);
            // Renderer callers join the visible busy state rather than starting a
            // second updater operation. Waiting for notification is integration-owned;
            // returning success preserves the no-duplicate authorization guarantee.
            return Ok(());
        }
        guard.action_running = true;
        guard.error = None;
        guard.restart = None;
        guard.deferred = false;
        guard.navigation = None;
        guard.navigation_url = None;
        guard.navigation_epoch += 1;
        drop(guard);

        let result = match action {
            MandatoryUpdateAction::Refresh => self.operations.refresh().await.map(|_| ()),
            MandatoryUpdateAction::Download => self
                .operations
                .download(version.expect("checked"))
                .await
                .map(|_| ()),
            MandatoryUpdateAction::Install => self
                .operations
                .install(version.expect("checked"))
                .await
                .map(|_| ()),
            MandatoryUpdateAction::Later
            | MandatoryUpdateAction::Page
            | MandatoryUpdateAction::Copy => unreachable!(),
        };
        let mut state = self.state.lock().await;
        state.action_running = false;
        if result.is_err() {
            state.error = Some(self.operations.mandatory_action_failed_message());
        }
        result
    }

    /// Ask the modal user to approve installation of a downloaded target.
    pub async fn confirm(&self, version: &str, active: bool) -> dsh_prelude::anyhow::Result<bool> {
        if !self.operations.policy().blocking || self.state.lock().await.disposed {
            return Ok(false);
        }
        self.finish_confirmation(false).await;
        let (tx, rx) = oneshot::channel();
        let revision = {
            let mut state = self.state.lock().await;
            state.deferred = false;
            state.restart = None;
            state.confirmation_revision += 1;
            let revision = state.confirmation_revision;
            state.confirmation = Some(Confirmation {
                version: version.to_owned(),
                active,
                revision,
                resolve: tx,
            });
            revision
        };
        if self
            .operations
            .attention_ready(version, active)
            .await
            .is_err()
        {
            let mut state = self.state.lock().await;
            if state
                .confirmation
                .as_ref()
                .is_some_and(|confirmation| confirmation.revision == revision)
            {
                drop(state);
                self.finish_confirmation(false).await;
            }
        }
        Ok(rx.await.unwrap_or(false))
    }

    pub async fn preparing_restart(&self, active: bool) {
        self.state.lock().await.restart = if active {
            Some(MandatoryRestartState::StoppingTasks)
        } else {
            Some(MandatoryRestartState::Preparing)
        };
        self.operations.attention_clear().await;
    }

    /// Publish the clearance transition; explicit approvals cannot survive it.
    pub async fn policy_cleared(&self) {
        self.finish_confirmation(false).await;
        self.operations.attention_clear().await;
        let mut state = self.state.lock().await;
        state.navigation = None;
        state.navigation_url = None;
        state.navigation_epoch += 1;
        state.restart = None;
        state.deferred = false;
        state.error = None;
    }

    /// Invalidate an old confirmation when the modal surface or updater target changes.
    pub async fn invalidate_confirmation(&self) {
        self.finish_confirmation(false).await;
    }

    async fn navigate(&self, action: MandatoryUpdateAction) -> dsh_prelude::anyhow::Result<()> {
        let page = self.operations.policy().page.unwrap_or_default();
        let url = desktop_policy_page(
            &Value::String(page),
            &self.operations.allowed_page_origins(),
        );
        let Some(url) = url else {
            bail!("desktop policy: no allowed download page");
        };
        let epoch = {
            let mut state = self.state.lock().await;
            if state.navigation_url.as_deref() != Some(url.as_str()) {
                state.navigation = None;
                state.navigation_url = Some(url.clone());
                state.navigation_epoch += 1;
            }
            if action == MandatoryUpdateAction::Page {
                state.navigation = Some(MandatoryNavigationView {
                    page: MandatoryPageState::Requested,
                    copy: state.navigation.and_then(|navigation| navigation.copy),
                });
                state.navigation_epoch += 1;
            }
            state.navigation_epoch
        };
        let result = if action == MandatoryUpdateAction::Copy {
            self.operations.copy_text(&url).await
        } else {
            self.operations.open_external(&url).await
        };
        let mut state = self.state.lock().await;
        if epoch != state.navigation_epoch || state.disposed {
            return result;
        }
        match (action, result.is_ok()) {
            (MandatoryUpdateAction::Copy, true) => {
                state.navigation = Some(MandatoryNavigationView {
                    page: state
                        .navigation
                        .map(|navigation| navigation.page)
                        .unwrap_or(MandatoryPageState::Requested),
                    copy: Some(MandatoryCopyState::Copied),
                });
            }
            (MandatoryUpdateAction::Copy, false) => {
                state.navigation = Some(MandatoryNavigationView {
                    page: state
                        .navigation
                        .map(|navigation| navigation.page)
                        .unwrap_or(MandatoryPageState::Requested),
                    copy: Some(MandatoryCopyState::Failed),
                });
            }
            (MandatoryUpdateAction::Page, false) => {
                state.navigation = Some(MandatoryNavigationView {
                    page: MandatoryPageState::Failed,
                    copy: state.navigation.and_then(|navigation| navigation.copy),
                });
            }
            _ => {}
        }
        result
    }

    /// Detach the modal during shutdown and reject outstanding confirmation.
    pub async fn dispose(&self) {
        self.state.lock().await.disposed = true;
        self.finish_confirmation(false).await;
        let mut state = self.state.lock().await;
        state.navigation = None;
        state.navigation_url = None;
        state.navigation_epoch += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_parser_is_closed() {
        assert_eq!(
            MandatoryUpdateAction::parse("copy"),
            Some(MandatoryUpdateAction::Copy)
        );
        assert_eq!(MandatoryUpdateAction::parse("open"), None);
    }
}
