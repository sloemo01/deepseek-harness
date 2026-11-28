//! Main-owned update confirmation coordination.
//!
//! The pixel-level GPUI renderer lives in `u012a`. This module ports the main-process ownership,
//! revision, replacement, cancellation, busy-action, and stale-response semantics of
//! `apps/desktop/src/update-dialog.ts`; native window/webview adapters only supply surfaces.

use std::time::Duration;

use dsh_prelude::serde::{Deserialize, Serialize};

pub use crate::units::u012a::UpdateDialogView;

pub const UPDATE_DIALOG_IPC_STATUS: &str = "dsh-update-dialog:status";
pub const UPDATE_DIALOG_IPC_CHANGED: &str = "dsh-update-dialog:changed";
pub const UPDATE_DIALOG_IPC_RESPOND: &str = "dsh-update-dialog:respond";
pub const UPDATE_DIALOG_PAGE: &str = "dsh-app://shell/update-dialog.html";
pub const UPDATE_DIALOG_CLOSE_FADE_MS: u64 = 150;
pub const UPDATE_DIALOG_BUSY_HOLD_MS: u64 = 500;

#[derive(Clone, Debug, Default)]
pub struct UpdateDialogOptions {
    pub title: Option<String>,
    pub message: String,
    pub detail: Option<String>,
    pub buttons: Option<Vec<String>>,
    pub cancel_id: Option<usize>,
    pub technical_details: Option<String>,
    pub keep_open_action_index: Option<usize>,
    pub action_index: Option<usize>,
    pub signal_aborted: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct MessageBoxReturnValue {
    pub response: usize,
    pub checkbox_checked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateDialogResponseError {
    Stale,
    Invalid,
}

impl std::fmt::Display for UpdateDialogResponseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => write!(f, "desktop update: stale dialog response"),
            Self::Invalid => write!(f, "desktop update: invalid dialog response"),
        }
    }
}

impl std::error::Error for UpdateDialogResponseError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DialogResponseDecision {
    /// The main-owned operation may finish with this response.
    Finish(usize),
    /// Run the synchronous auxiliary action and publish a fresh non-busy revision.
    KeepOpenAction(usize),
    /// Publish busy state, run the async main-owned action, and wait out the perceptual hold.
    MainAction(usize),
    /// The response is deliberately ignored while another action is busy.
    IgnoredBusy,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShownPrompt {
    pub view: UpdateDialogView,
    pub reused_surface: bool,
    pub immediate_cancellation: Option<MessageBoxReturnValue>,
}

/// Surface operations needed from a native dialog renderer. Implementations must be shell-owned,
/// isolated, deny navigation/window creation, and accept only `UPDATE_DIALOG_PAGE`.
pub trait UpdateDialogSurfaceAdapter {
    fn publish(&mut self, view: Option<UpdateDialogView>);
    fn destroy(&mut self);
    fn is_destroyed(&self) -> bool;
    fn focus(&mut self);
}

/// Revision and response coordinator. Surface reuse/destruction is deliberately explicit so the
/// adapter preserves the fade timing and never lets closing grant installation permission.
#[derive(Debug, Default)]
pub struct DesktopUpdateDialogCoordinator {
    disposed: bool,
    revision: u64,
    active: Option<UpdateDialogView>,
    cancel_id: usize,
}

impl DesktopUpdateDialogCoordinator {
    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_view(&self) -> Option<&UpdateDialogView> {
        self.active.as_ref()
    }

    pub fn dispose(&mut self) -> Option<MessageBoxReturnValue> {
        if self.disposed {
            return None;
        }
        self.disposed = true;
        self.cancel()
    }

    /// Build a new prompt publication. `parent_changed` requires the adapter to cancel and close
    /// the old surface before calling this method, matching the Electron implementation.
    pub fn show(
        &mut self,
        parent_alive: bool,
        reused_surface: bool,
        locale: &str,
        close_label: String,
        technical_details_label: String,
        acknowledge_label: String,
        options: UpdateDialogOptions,
    ) -> ShownPrompt {
        self.revision = self.revision.wrapping_add(1);
        let buttons = options
            .buttons
            .clone()
            .unwrap_or_else(|| vec![acknowledge_label]);
        let cancel_id = options.cancel_id.unwrap_or(buttons.len().saturating_sub(1));
        let view = UpdateDialogView {
            busy_button: None,
            revision: self.revision as u64,
            locale: locale.to_string(),
            title: options.title.clone().unwrap_or_default(),
            message: options.message.clone(),
            detail: options.detail.clone().unwrap_or_default(),
            buttons,
            cancel_id,
            close_label,
            technical_details: options.technical_details.clone().unwrap_or_default(),
            technical_details_label,
        };
        let immediate = (self.disposed || options.signal_aborted || !parent_alive).then(|| {
            MessageBoxReturnValue {
                response: cancel_id,
                checkbox_checked: false,
            }
        });
        if immediate.is_none() {
            // Replacement cancels the old prompt without granting its action. The completion is
            // returned by the adapter's outstanding prompt future; the newest state is authoritative here.
            self.active = Some(view.clone());
            self.cancel_id = cancel_id;
        }
        ShownPrompt {
            view,
            reused_surface,
            immediate_cancellation: immediate,
        }
    }

    /// Validate a renderer response and decide which main-owned path runs.
    pub fn respond(
        &mut self,
        revision: u64,
        index: usize,
        keep_open_action_index: Option<usize>,
        action_index: Option<usize>,
    ) -> Result<DialogResponseDecision, UpdateDialogResponseError> {
        let Some(active) = &self.active else {
            return Err(UpdateDialogResponseError::Stale);
        };
        if revision != active.revision {
            return Err(UpdateDialogResponseError::Stale);
        }
        if index != active.cancel_id && index >= active.buttons.len() {
            return Err(UpdateDialogResponseError::Invalid);
        }
        if active.busy_button.is_some() {
            return Ok(DialogResponseDecision::IgnoredBusy);
        }
        if keep_open_action_index == Some(index) {
            return Ok(DialogResponseDecision::KeepOpenAction(index));
        }
        if action_index == Some(index) {
            return Ok(DialogResponseDecision::MainAction(index));
        }
        Ok(DialogResponseDecision::Finish(index))
    }

    /// Publish a fresh revision after a synchronous keep-open action or failed main action.
    pub fn publish_unbusy(&mut self) -> Option<UpdateDialogView> {
        self.revision = self.revision.wrapping_add(1);
        let active = self.active.as_mut()?;
        active.busy_button = None;
        active.revision = self.revision;
        Some(active.clone())
    }

    /// Publish busy state for a main-owned action.
    pub fn publish_busy(&mut self, index: usize) -> Option<UpdateDialogView> {
        self.revision = self.revision.wrapping_add(1);
        let active = self.active.as_mut()?;
        active.busy_button = Some(index);
        active.revision = self.revision;
        Some(active.clone())
    }

    /// Complete a main action. `close` true finishes with the action index; false re-arms choices.
    pub fn complete_action(
        &mut self,
        index: usize,
        close: bool,
    ) -> (Option<UpdateDialogView>, Option<MessageBoxReturnValue>) {
        if close {
            (None, self.finish(index))
        } else {
            (self.publish_unbusy(), None)
        }
    }

    /// Finish the active prompt. The adapter sends `None`, waits 150 ms, and destroys the surface.
    pub fn finish(&mut self, response: usize) -> Option<MessageBoxReturnValue> {
        self.active.take()?;
        Some(MessageBoxReturnValue {
            response,
            checkbox_checked: false,
        })
    }

    /// Cancel the displayed prompt without authorizing any operation.
    pub fn cancel(&mut self) -> Option<MessageBoxReturnValue> {
        let cancel_id = self.active.as_ref()?.cancel_id;
        self.finish(cancel_id)
    }

    /// Abort signal handling is exactly cancellation of the active prompt.
    pub fn abort(&mut self) -> Option<MessageBoxReturnValue> {
        self.cancel()
    }

    pub fn current_cancel_id(&self) -> usize {
        self.cancel_id
    }
}

/// Native adapter helper for the 500 ms perceptual hold around fast local actions.
pub async fn run_main_action_with_hold(
    action: impl std::future::Future<Output = Result<bool, String>>,
) -> Result<bool, String> {
    let hold = dsh_prelude::tokio::time::sleep(Duration::from_millis(UPDATE_DIALOG_BUSY_HOLD_MS));
    let (result, ()) = dsh_prelude::tokio::join!(action, hold);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> UpdateDialogOptions {
        UpdateDialogOptions {
            title: Some("Update".into()),
            message: "Install?".into(),
            detail: None,
            buttons: Some(vec!["Later".into(), "Install".into()]),
            cancel_id: Some(0),
            technical_details: None,
            keep_open_action_index: None,
            action_index: Some(1),
            signal_aborted: false,
        }
    }

    fn coordinator() -> DesktopUpdateDialogCoordinator {
        let mut coordinator = DesktopUpdateDialogCoordinator::default();
        coordinator.show(
            true,
            false,
            "en",
            "Close".into(),
            "Technical details".into(),
            "OK".into(),
            options(),
        );
        coordinator
    }

    #[test]
    fn validates_stale_invalid_and_busy_responses() {
        let mut coordinator = coordinator();
        assert_eq!(
            coordinator.respond(0, 1, None, Some(1)).unwrap_err(),
            UpdateDialogResponseError::Stale
        );
        assert_eq!(
            coordinator.respond(1, 99, None, Some(1)).unwrap_err(),
            UpdateDialogResponseError::Invalid
        );
        assert_eq!(
            coordinator.respond(1, 1, None, Some(1)).unwrap(),
            DialogResponseDecision::MainAction(1)
        );
        coordinator.publish_busy(1);
        let revision = coordinator.active_view().unwrap().revision;
        assert_eq!(
            coordinator.respond(revision, 0, None, Some(1)).unwrap(),
            DialogResponseDecision::IgnoredBusy
        );
    }

    #[test]
    fn cancel_never_grants_action_index() {
        let mut coordinator = coordinator();
        let result = coordinator.cancel().unwrap();
        assert_eq!(result.response, 0);
        assert!(!coordinator.is_open());
    }

    #[test]
    fn failed_action_republishes_fresh_unbusy_revision() {
        let mut coordinator = coordinator();
        coordinator.publish_busy(1);
        let busy = coordinator.active_view().unwrap().revision;
        let (view, finish) = coordinator.complete_action(1, false);
        assert!(finish.is_none());
        let view = view.unwrap();
        assert_eq!(view.busy_button, None);
        assert!(view.revision > busy);
    }
}
