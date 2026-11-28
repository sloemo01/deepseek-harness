//! Update prompt, configuration-error, and mandatory-policy authentication flow.

use crate::units::u016b::DesktopMessages;

/// Minimal update-state facts used by prompt decisions. The full coordinator
/// state is owned elsewhere; keeping the discriminated phases exact prevents UI
/// behavior from depending on presenter formatting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdatePhase {
    Idle,
    Checking,
    Available,
    Downloading,
    Verifying,
    Installing,
    Ready,
    Error,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailedOperation {
    Check,
    Download,
    Install,
    Configuration,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdatePromptState {
    pub phase: UpdatePhase,
    pub version: Option<String>,
    pub failed_operation: Option<FailedOperation>,
}

impl UpdatePromptState {
    pub fn idle() -> Self {
        Self {
            phase: UpdatePhase::Idle,
            version: None,
            failed_operation: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdatePromptOpen {
    ShowConfigurationError,
    FocusAuthentication,
    FocusDownloadDialog,
    ShowDownloadProgress { verifying: bool },
    StartPromptOperation { manual: bool },
    JoinPromptOperation,
}

/// Entry decisions for `openUpdatePrompt`. Configuration errors take precedence;
/// active authentication and download progress join their existing native UI.
pub fn open_update_prompt(
    configuration_error: bool,
    authentication_active: bool,
    mandatory: bool,
    update: &UpdatePromptState,
    update_dialog_open: bool,
    prompt_operation_active: bool,
    manual: bool,
) -> UpdatePromptOpen {
    if configuration_error {
        return UpdatePromptOpen::ShowConfigurationError;
    }
    if authentication_active {
        return UpdatePromptOpen::FocusAuthentication;
    }
    if !mandatory
        && matches!(
            update.phase,
            UpdatePhase::Downloading | UpdatePhase::Verifying
        )
    {
        if update_dialog_open {
            return UpdatePromptOpen::FocusDownloadDialog;
        }
        return UpdatePromptOpen::ShowDownloadProgress {
            verifying: update.phase == UpdatePhase::Verifying,
        };
    }
    if prompt_operation_active {
        UpdatePromptOpen::JoinPromptOperation
    } else {
        UpdatePromptOpen::StartPromptOperation { manual }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdatePromptResult {
    StaleRevision,
    FocusMandatory,
    ShowCheckFailure,
    ShowCurrentVersion,
    Install { version: String },
    ShowAvailableConfirmation { version: String },
    Download { version: String },
    None,
}

/// Reduce the settled check/download state exactly as the sequential prompt
/// operation does. A revision mismatch discards every user-visible result.
pub fn update_prompt_result(
    state: &UpdatePromptState,
    revision_changed: bool,
    mandatory: bool,
    manual: bool,
    available_confirmed: bool,
) -> UpdatePromptResult {
    if revision_changed {
        return UpdatePromptResult::StaleRevision;
    }
    if mandatory {
        return UpdatePromptResult::FocusMandatory;
    }
    if state.phase == UpdatePhase::Error && state.failed_operation == Some(FailedOperation::Check) {
        return UpdatePromptResult::ShowCheckFailure;
    }
    if state.phase == UpdatePhase::Idle {
        return UpdatePromptResult::ShowCurrentVersion;
    }
    if state.phase == UpdatePhase::Ready
        || (state.phase == UpdatePhase::Error
            && state.failed_operation == Some(FailedOperation::Install))
    {
        return state
            .version
            .clone()
            .map(|version| UpdatePromptResult::Install { version })
            .unwrap_or(UpdatePromptResult::None);
    }
    if state.phase != UpdatePhase::Available
        && !(state.phase == UpdatePhase::Error
            && state.failed_operation == Some(FailedOperation::Download))
    {
        return UpdatePromptResult::None;
    }
    let Some(version) = state.version.clone() else {
        return UpdatePromptResult::None;
    };
    if manual && !available_confirmed {
        return UpdatePromptResult::ShowAvailableConfirmation { version };
    }
    UpdatePromptResult::Download { version }
}

/// Whether a state transition should start the background check path inside a
/// prompt operation.
pub fn should_check_in_prompt(manual: bool, state: &UpdatePromptState) -> bool {
    manual
        || state.phase == UpdatePhase::Idle
        || (state.phase == UpdatePhase::Error
            && state.failed_operation == Some(FailedOperation::Check))
}

/// One-at-a-time prompt operation with the oracle's queued-authentication flush.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PromptOperationGate {
    active: bool,
}

impl PromptOperationGate {
    pub fn begin(&mut self) -> bool {
        if self.active {
            false
        } else {
            self.active = true;
            true
        }
    }

    pub fn finish(&mut self) {
        self.active = false;
    }

    pub fn active(&self) -> bool {
        self.active
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PolicyAuthenticationGate {
    prompt_operation_active: bool,
    authentication_active: bool,
    queued: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PolicyAuthenticationAction {
    Suppressed,
    FocusExisting,
    Queue,
    StartQueued,
    AlreadyQueued,
}

impl PolicyAuthenticationGate {
    pub fn queue(
        &mut self,
        allowed: bool,
        mandatory: bool,
        quitting: bool,
    ) -> PolicyAuthenticationAction {
        if !allowed {
            return PolicyAuthenticationAction::Suppressed;
        }
        if self.authentication_active {
            return PolicyAuthenticationAction::FocusExisting;
        }
        if self.queued {
            return PolicyAuthenticationAction::AlreadyQueued;
        }
        self.queued = true;
        if !self.prompt_operation_active && !self.authentication_active && !mandatory && !quitting {
            self.queued = false;
            self.authentication_active = true;
            PolicyAuthenticationAction::StartQueued
        } else {
            PolicyAuthenticationAction::Queue
        }
    }

    pub fn begin_authentication(&mut self) -> bool {
        if self.authentication_active {
            false
        } else {
            self.authentication_active = true;
            true
        }
    }

    pub fn finish_authentication(&mut self) {
        self.authentication_active = false;
    }

    pub fn finish_prompt_operation(&mut self, mandatory: bool, quitting: bool) -> bool {
        self.prompt_operation_active = false;
        self.flush(mandatory, quitting)
    }

    pub fn set_prompt_operation_active(&mut self, active: bool) {
        self.prompt_operation_active = active;
    }

    /// Flush one queued authentication only when no prompt/authentication is
    /// active, no mandatory block owns the UI, and the shell is not quitting.
    pub fn flush(&mut self, mandatory: bool, quitting: bool) -> bool {
        if !self.queued
            || self.prompt_operation_active
            || self.authentication_active
            || mandatory
            || quitting
        {
            return false;
        }
        self.queued = false;
        self.authentication_active = true;
        true
    }

    pub fn policy_state_not_authentication_required(&mut self) {
        self.queued = false;
    }

    pub fn queued(&self) -> bool {
        self.queued
    }

    pub fn authentication_active(&self) -> bool {
        self.authentication_active
    }
}

/// Progress-dialog copy selection for download versus verification.
pub fn download_progress_copy(
    messages: DesktopMessages,
    verifying: bool,
) -> (&'static str, &'static str) {
    if verifying {
        (messages.update_verifying, "")
    } else {
        (
            messages.update_download_in_progress,
            messages.update_download_detail,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u016b::EN;

    fn state(phase: UpdatePhase) -> UpdatePromptState {
        UpdatePromptState {
            phase,
            version: Some("2.0.0".into()),
            failed_operation: None,
        }
    }

    #[test]
    fn entry_prioritizes_configuration_authentication_and_existing_progress() {
        assert_eq!(
            open_update_prompt(
                true,
                true,
                false,
                &state(UpdatePhase::Idle),
                false,
                false,
                true
            ),
            UpdatePromptOpen::ShowConfigurationError
        );
        assert_eq!(
            open_update_prompt(
                false,
                true,
                false,
                &state(UpdatePhase::Idle),
                false,
                false,
                true
            ),
            UpdatePromptOpen::FocusAuthentication
        );
        assert_eq!(
            open_update_prompt(
                false,
                false,
                false,
                &state(UpdatePhase::Downloading),
                false,
                false,
                true
            ),
            UpdatePromptOpen::ShowDownloadProgress { verifying: false }
        );
        assert_eq!(
            open_update_prompt(
                false,
                false,
                false,
                &state(UpdatePhase::Verifying),
                true,
                false,
                true
            ),
            UpdatePromptOpen::FocusDownloadDialog
        );
        assert_eq!(
            open_update_prompt(
                false,
                false,
                false,
                &state(UpdatePhase::Idle),
                false,
                true,
                true
            ),
            UpdatePromptOpen::JoinPromptOperation
        );
    }

    #[test]
    fn settled_state_selects_exact_next_user_visible_action() {
        assert_eq!(
            update_prompt_result(&state(UpdatePhase::Idle), true, false, true, false),
            UpdatePromptResult::StaleRevision
        );
        assert_eq!(
            update_prompt_result(&state(UpdatePhase::Available), false, true, true, false),
            UpdatePromptResult::FocusMandatory
        );
        assert_eq!(
            update_prompt_result(&state(UpdatePhase::Idle), false, false, true, false),
            UpdatePromptResult::ShowCurrentVersion
        );
        assert_eq!(
            update_prompt_result(&state(UpdatePhase::Available), false, false, true, false),
            UpdatePromptResult::ShowAvailableConfirmation {
                version: "2.0.0".into(),
            }
        );
        assert_eq!(
            update_prompt_result(&state(UpdatePhase::Available), false, false, false, false),
            UpdatePromptResult::Download {
                version: "2.0.0".into(),
            }
        );
        assert_eq!(
            update_prompt_result(&state(UpdatePhase::Ready), false, false, true, false),
            UpdatePromptResult::Install {
                version: "2.0.0".into(),
            }
        );
        let failed_check = UpdatePromptState {
            phase: UpdatePhase::Error,
            version: None,
            failed_operation: Some(FailedOperation::Check),
        };
        assert!(should_check_in_prompt(false, &failed_check));
        assert_eq!(
            update_prompt_result(&failed_check, false, false, false, false),
            UpdatePromptResult::ShowCheckFailure
        );
    }

    #[test]
    fn policy_authentication_queue_flushes_once_when_operations_are_idle() {
        let mut gate = PolicyAuthenticationGate::default();
        assert_eq!(
            gate.queue(false, false, false),
            PolicyAuthenticationAction::Suppressed
        );
        gate.set_prompt_operation_active(true);
        assert_eq!(
            gate.queue(true, false, false),
            PolicyAuthenticationAction::Queue
        );
        assert!(gate.queued());
        assert_eq!(
            gate.queue(true, false, false),
            PolicyAuthenticationAction::AlreadyQueued
        );
        assert!(gate.finish_prompt_operation(false, false));
        assert!(gate.authentication_active());
        gate.finish_authentication();
        gate.policy_state_not_authentication_required();
        assert!(!gate.queued());
    }

    #[test]
    fn progress_copy_matches_download_and_verify_phases() {
        assert_eq!(
            download_progress_copy(EN, false),
            (EN.update_download_in_progress, EN.update_download_detail)
        );
        assert_eq!(download_progress_copy(EN, true), (EN.update_verifying, ""));
    }
}
