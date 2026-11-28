//! Shell lifecycle, close/quit decisions, activation routing, welcome account
//! transitions, and operation-report shutdown behavior from `main.ts`.

use std::time::Duration;

use dsh_prelude::tokio::{self, sync::watch, task::JoinHandle};

use super::windowing::DesktopPlatform;

/// Mutable process-wide flags whose ordering is externally visible in the
/// Electron shell. The type is platform-neutral; GPUI adapters perform the
/// returned effects on the application main thread.
#[derive(Clone, Debug)]
pub struct ShellLifecycle {
    pub platform: DesktopPlatform,
    pub shutting_down: bool,
    pub skip_quit_confirmation: bool,
    pub backend_ready: bool,
    pub quitting: bool,
    pub entered_workspace: bool,
    pub shell_installer_owns_quit: bool,
    pub session_ending: bool,
    pub raise_after_update: bool,
    pub recovery_active: bool,
}

impl ShellLifecycle {
    pub fn new(platform: DesktopPlatform, argv: &[String]) -> Self {
        Self {
            platform,
            shutting_down: false,
            skip_quit_confirmation: false,
            backend_ready: false,
            quitting: false,
            entered_workspace: false,
            shell_installer_owns_quit: false,
            session_ending: false,
            raise_after_update: platform.is_windows() && argv.iter().any(|arg| arg == "--updated"),
            recovery_active: false,
        }
    }

    /// Quit without task confirmation; the caller has already decided to stop.
    pub fn quit_without_confirmation(&mut self) -> ShellCommand {
        self.skip_quit_confirmation = true;
        ShellCommand::RequestQuit
    }

    /// Mirror the Host-ready flag exactly: it freezes while shutting down and
    /// returns to false when a restarting backend leaves ready.
    pub fn backend_state(&mut self, ready: bool, error: bool) -> BackendStateEffect {
        if error {
            return BackendStateEffect::ReportFatal;
        }
        if !self.shutting_down {
            self.backend_ready = ready;
        }
        BackendStateEffect::None
    }

    pub fn before_quit(&mut self) -> BeforeQuitDecision {
        if self.shell_installer_owns_quit {
            self.shutting_down = true;
            return BeforeQuitDecision::AllowInstallerTakeover;
        }
        if self.quitting {
            return BeforeQuitDecision::AllowAlreadyQuitting;
        }
        if self.skip_quit_confirmation || self.session_ending {
            self.finish_quit();
            return BeforeQuitDecision::PreventedFinishImmediately;
        }
        BeforeQuitDecision::PreventedConfirmWithUser
    }

    /// Begin final teardown. The returned effects are all required concurrently;
    /// quit is requested again only after every cleanup settles or is logged.
    pub fn finish_quit(&mut self) -> FinishQuitEffects {
        self.quitting = true;
        self.shutting_down = true;
        FinishQuitEffects {
            hide_welcome_window: true,
            hide_main_window: true,
            dispose_quit_confirmation: true,
            dispose_background_notice: true,
            dispose_tray: true,
            stop_account_watch: true,
            dispose_update_schedule: true,
            dispose_update_dialog: true,
            dispose_mandatory_ui: true,
            stop_operation_reports: true,
            dispose_mandatory_policy: true,
            close_backend_and_drain_operation_journal: true,
            dispose_platform_view: true,
            dispose_file_drag: true,
        }
    }

    pub fn close_main_window(
        &self,
        update_dialog_open: bool,
        background_notice: bool,
    ) -> CloseDecision {
        if self.quitting || self.shell_installer_owns_quit || self.session_ending {
            return CloseDecision::AllowClose;
        }
        if update_dialog_open {
            return CloseDecision::PreventAndFocusUpdateDialog;
        }
        CloseDecision::PreventAnd {
            action: if background_notice {
                CloseHideAction::AskBackgroundNotice
            } else {
                CloseHideAction::Hide
            },
        }
    }

    /// Only `dsh://open` and `dsh://open/` activate the existing instance.
    pub fn open_url(&self, url: &str) -> ActivationDecision {
        if matches!(url, "dsh://open" | "dsh://open/") {
            ActivationDecision::FocusPrimaryWindow
        } else {
            ActivationDecision::Ignore
        }
    }

    pub fn activate(&self, has_visible_windows: bool) -> ActivationDecision {
        if has_visible_windows {
            ActivationDecision::Ignore
        } else {
            ActivationDecision::FocusPrimaryWindow
        }
    }

    pub fn power_event(&mut self, event: ShellPowerEvent) {
        match event {
            ShellPowerEvent::WindowsSessionEnd if self.platform.is_windows() => {
                self.session_ending = true;
            }
            ShellPowerEvent::Shutdown if !self.platform.is_windows() => {
                self.session_ending = true;
            }
            ShellPowerEvent::Focus | ShellPowerEvent::Show if !self.platform.is_windows() => {
                self.session_ending = false;
            }
            _ => {}
        }
    }

    /// Account for entering the workspace. The caller performs the navigation
    /// first; this reducer owns the externally visible window state transition.
    pub fn entered_workspace(&mut self) -> EnterWorkspaceEffects {
        let was_in_workspace = self.entered_workspace;
        self.entered_workspace = true;
        let raise = self.raise_after_update;
        self.raise_after_update = false;
        EnterWorkspaceEffects {
            refresh_menu: !was_in_workspace,
            close_welcome_window: true,
            send_enter_workspace_to_renderer: true,
            move_top_and_focus: raise,
        }
    }

    /// A signed-out/expired transition can leave the workspace before the
    /// welcome window is shown. Menu availability changes immediately.
    pub fn left_workspace(&mut self) -> bool {
        let changed = self.entered_workspace;
        self.entered_workspace = false;
        changed
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellCommand {
    RequestQuit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendStateEffect {
    None,
    ReportFatal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BeforeQuitDecision {
    /// Installer preparation already stopped the Host and owns process exit.
    AllowInstallerTakeover,
    /// The final quit path is already running; do not intercept the repeated request.
    AllowAlreadyQuitting,
    /// The quit event must be cancelled and the user confirmation presented.
    PreventedConfirmWithUser,
    /// The quit event must be cancelled once while final asynchronous cleanup starts.
    PreventedFinishImmediately,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FinishQuitEffects {
    pub hide_welcome_window: bool,
    pub hide_main_window: bool,
    pub dispose_quit_confirmation: bool,
    pub dispose_background_notice: bool,
    pub dispose_tray: bool,
    pub stop_account_watch: bool,
    pub dispose_update_schedule: bool,
    pub dispose_update_dialog: bool,
    pub dispose_mandatory_ui: bool,
    pub stop_operation_reports: bool,
    pub dispose_mandatory_policy: bool,
    pub close_backend_and_drain_operation_journal: bool,
    pub dispose_platform_view: bool,
    pub dispose_file_drag: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloseHideAction {
    Hide,
    AskBackgroundNotice,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloseDecision {
    AllowClose,
    PreventAndFocusUpdateDialog,
    PreventAnd { action: CloseHideAction },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActivationDecision {
    Ignore,
    FocusPrimaryWindow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShellPowerEvent {
    WindowsSessionEnd,
    Shutdown,
    Focus,
    Show,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HideMainWindowPlan {
    HideNow,
    LeaveFullscreenThenHide,
}

/// Hiding a fullscreen macOS window leaves an empty black space, so the shell
/// leaves fullscreen first and hides in the transition callback.
pub fn hide_main_window_plan(platform: DesktopPlatform, fullscreen: bool) -> HideMainWindowPlan {
    if platform.is_macos() && fullscreen {
        HideMainWindowPlan::LeaveFullscreenThenHide
    } else {
        HideMainWindowPlan::HideNow
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnterWorkspaceEffects {
    pub refresh_menu: bool,
    pub close_welcome_window: bool,
    pub send_enter_workspace_to_renderer: bool,
    pub move_top_and_focus: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WelcomeCloseDecision {
    Ignore,
    DestroyMainWindow,
    QuitApplication,
}

/// The second welcome `closed` listener. macOS keeps its Dock convention by
/// destroying only the unused main window; other platforms quit the application.
pub fn welcome_closed_decision(
    platform: DesktopPlatform,
    entered_workspace: bool,
    recovery_active: bool,
) -> WelcomeCloseDecision {
    if entered_workspace || recovery_active {
        WelcomeCloseDecision::Ignore
    } else if platform.is_macos() {
        WelcomeCloseDecision::DestroyMainWindow
    } else {
        WelcomeCloseDecision::QuitApplication
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SignInPhase {
    WaitingBrowser { authorize_url: String },
    Failed,
    Expired,
    Succeeded,
    Starting,
    Exchanging,
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SignInAttempt {
    pub id: String,
    pub phase: SignInPhase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountStatus {
    SignedOut,
    CredentialStored,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AccountSnapshot {
    pub status: AccountStatus,
    pub attempt: Option<SignInAttempt>,
}

#[derive(Clone, Debug, Default)]
pub struct SignInReducer {
    opened_attempt: Option<String>,
    returned_attempt: Option<String>,
    previous_status: Option<AccountStatus>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SignInEffect {
    OpenAuthorizationInBrowser {
        attempt_id: String,
        authorize_url: String,
    },
    FocusPrimaryWindow {
        attempt_id: String,
    },
    EnterWorkspaceWithoutActivation,
    EvaluateSignedOutWelcome,
}

/// Reduce one account stream snapshot to shell effects. Transport failures are
/// intentionally absent: the stream reconnects and does not alter account state.
pub fn observe_account(
    reducer: &mut SignInReducer,
    snapshot: &AccountSnapshot,
    welcome_window_open: bool,
) -> Vec<SignInEffect> {
    let mut effects = Vec::new();
    if let Some(attempt) = &snapshot.attempt {
        match &attempt.phase {
            SignInPhase::WaitingBrowser { authorize_url }
                if reducer.opened_attempt.as_deref() != Some(attempt.id.as_str()) =>
            {
                reducer.opened_attempt = Some(attempt.id.clone());
                effects.push(SignInEffect::OpenAuthorizationInBrowser {
                    attempt_id: attempt.id.clone(),
                    authorize_url: authorize_url.clone(),
                });
            }
            SignInPhase::Failed | SignInPhase::Expired
                if reducer.returned_attempt.as_deref() != Some(attempt.id.as_str()) =>
            {
                reducer.returned_attempt = Some(attempt.id.clone());
                effects.push(SignInEffect::FocusPrimaryWindow {
                    attempt_id: attempt.id.clone(),
                });
            }
            SignInPhase::Succeeded
                if snapshot.status == AccountStatus::CredentialStored && welcome_window_open =>
            {
                effects.push(SignInEffect::EnterWorkspaceWithoutActivation);
            }
            _ => {}
        }
    }
    if reducer.previous_status == Some(AccountStatus::CredentialStored)
        && snapshot.status == AccountStatus::SignedOut
    {
        effects.push(SignInEffect::EvaluateSignedOutWelcome);
    }
    reducer.previous_status = Some(snapshot.status);
    effects
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperationReportStop {
    NoJob,
    Completed,
    TimedOut,
    JoinFailed,
}

/// Owns operation-report cancellation and the bounded shutdown wait. Starting a
/// job supplies a cancellation watch; stopping aborts that watch and waits at
/// most 500 ms before allowing application teardown to continue.
pub struct OperationReportSupervisor {
    stopping: bool,
    cancel: Option<watch::Sender<bool>>,
    job: Option<JoinHandle<()>>,
}

impl Default for OperationReportSupervisor {
    fn default() -> Self {
        Self {
            stopping: false,
            cancel: None,
            job: None,
        }
    }
}

impl OperationReportSupervisor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn stopping(&self) -> bool {
        self.stopping
    }

    pub fn has_job(&self) -> bool {
        self.job.is_some()
    }

    /// Whether crash persistence should plan an operation-history append.
    pub fn history_planned(&self, shutting_down: bool) -> bool {
        !shutting_down && !self.stopping
    }

    pub fn start<F>(&mut self, job: impl FnOnce(watch::Receiver<bool>) -> F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let (cancel, signal) = watch::channel(false);
        self.cancel = Some(cancel);
        self.job = Some(tokio::spawn(job(signal)));
    }

    /// Bounded wait used both by fatal recovery and normal application quit.
    pub async fn stop(&mut self) -> OperationReportStop {
        self.stopping = true;
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(true);
        }
        let Some(job) = self.job.take() else {
            return OperationReportStop::NoJob;
        };
        match tokio::time::timeout(Duration::from_millis(500), job).await {
            Ok(Ok(())) => OperationReportStop::Completed,
            Ok(Err(_)) => OperationReportStop::JoinFailed,
            Err(_) => OperationReportStop::TimedOut,
        }
    }

    /// Installer failure reopens operation-report collection only for a running shell.
    pub fn reset_after_failed_install(&mut self, shutting_down: bool) {
        self.stopping = shutting_down;
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CrashApplicationFacts {
    pub name: String,
    pub version: String,
    pub platform: String,
    pub arch: String,
    pub node: String,
    pub locale: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CrashReportFacts {
    pub operation_history_planned: bool,
    pub phase: &'static str,
    pub host_diagnostic: Option<String>,
    pub app: CrashApplicationFacts,
}

/// Assemble only the shell-owned facts `main.ts` passes to crash persistence.
pub fn crash_report_facts(
    reports: &OperationReportSupervisor,
    shutting_down: bool,
    backend_ready: bool,
    host_diagnostic: Option<String>,
    app: CrashApplicationFacts,
) -> CrashReportFacts {
    CrashReportFacts {
        operation_history_planned: reports.history_planned(shutting_down),
        phase: if backend_ready { "running" } else { "startup" },
        host_diagnostic,
        app,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv() -> Vec<String> {
        vec!["desktop".into()]
    }

    #[test]
    fn before_quit_installer_repeat_and_confirmation_paths_are_distinct() {
        let mut shell = ShellLifecycle::new(DesktopPlatform::Windows, &argv());
        assert_eq!(
            shell.before_quit(),
            BeforeQuitDecision::PreventedConfirmWithUser
        );
        shell.finish_quit();
        assert!(shell.quitting);
        assert!(shell.shutting_down);
        assert_eq!(
            shell.before_quit(),
            BeforeQuitDecision::AllowAlreadyQuitting
        );

        let mut shell = ShellLifecycle::new(DesktopPlatform::Windows, &argv());
        shell.shell_installer_owns_quit = true;
        assert_eq!(
            shell.before_quit(),
            BeforeQuitDecision::AllowInstallerTakeover
        );
        assert!(shell.shutting_down);
    }

    #[test]
    fn close_hides_or_focuses_but_session_end_allows_close() {
        let mut shell = ShellLifecycle::new(DesktopPlatform::Macos, &argv());
        assert_eq!(
            shell.close_main_window(false, false),
            CloseDecision::PreventAnd {
                action: CloseHideAction::Hide,
            }
        );
        assert_eq!(
            shell.close_main_window(false, true),
            CloseDecision::PreventAnd {
                action: CloseHideAction::AskBackgroundNotice,
            }
        );
        assert_eq!(
            shell.close_main_window(true, true),
            CloseDecision::PreventAndFocusUpdateDialog
        );
        shell.power_event(ShellPowerEvent::Shutdown);
        assert_eq!(
            shell.close_main_window(false, false),
            CloseDecision::AllowClose
        );
        shell.power_event(ShellPowerEvent::Focus);
        assert!(!shell.session_ending);
        assert_eq!(
            hide_main_window_plan(DesktopPlatform::Macos, true),
            HideMainWindowPlan::LeaveFullscreenThenHide
        );
        assert_eq!(
            hide_main_window_plan(DesktopPlatform::Windows, true),
            HideMainWindowPlan::HideNow
        );
    }

    #[test]
    fn deep_links_activation_update_raise_and_workspace_transition_are_exact() {
        let updated = vec!["desktop".into(), "--updated".into()];
        let mut shell = ShellLifecycle::new(DesktopPlatform::Windows, &updated);
        assert!(shell.raise_after_update);
        assert_eq!(
            shell.open_url("dsh://open"),
            ActivationDecision::FocusPrimaryWindow
        );
        assert_eq!(
            shell.open_url("dsh://open/"),
            ActivationDecision::FocusPrimaryWindow
        );
        assert_eq!(shell.open_url("dsh://other"), ActivationDecision::Ignore);
        assert_eq!(
            shell.activate(false),
            ActivationDecision::FocusPrimaryWindow
        );
        assert_eq!(shell.activate(true), ActivationDecision::Ignore);
        let effects = shell.entered_workspace();
        assert!(effects.refresh_menu);
        assert!(effects.close_welcome_window);
        assert!(effects.send_enter_workspace_to_renderer);
        assert!(effects.move_top_and_focus);
        assert!(!shell.raise_after_update);
        let effects = shell.entered_workspace();
        assert!(!effects.refresh_menu);
        assert!(shell.left_workspace());
        assert!(!shell.entered_workspace);
    }

    #[test]
    fn account_reducer_opens_once_focuses_once_and_detects_sign_out() {
        let mut reducer = SignInReducer::default();
        let attempt = SignInAttempt {
            id: "a".into(),
            phase: SignInPhase::WaitingBrowser {
                authorize_url: "https://platform.example/auth".into(),
            },
        };
        let snapshot = AccountSnapshot {
            status: AccountStatus::SignedOut,
            attempt: Some(attempt.clone()),
        };
        assert_eq!(
            observe_account(&mut reducer, &snapshot, true),
            vec![SignInEffect::OpenAuthorizationInBrowser {
                attempt_id: "a".into(),
                authorize_url: "https://platform.example/auth".into(),
            }]
        );
        assert!(observe_account(&mut reducer, &snapshot, true).is_empty());

        let failed = AccountSnapshot {
            status: AccountStatus::SignedOut,
            attempt: Some(SignInAttempt {
                id: "a".into(),
                phase: SignInPhase::Failed,
            }),
        };
        assert_eq!(
            observe_account(&mut reducer, &failed, true),
            vec![SignInEffect::FocusPrimaryWindow {
                attempt_id: "a".into(),
            }]
        );
        assert!(observe_account(&mut reducer, &failed, true).is_empty());

        let stored = AccountSnapshot {
            status: AccountStatus::CredentialStored,
            attempt: Some(SignInAttempt {
                id: "b".into(),
                phase: SignInPhase::Succeeded,
            }),
        };
        assert_eq!(
            observe_account(&mut reducer, &stored, true),
            vec![SignInEffect::EnterWorkspaceWithoutActivation]
        );
        let signed_out = AccountSnapshot {
            status: AccountStatus::SignedOut,
            attempt: None,
        };
        assert_eq!(
            observe_account(&mut reducer, &signed_out, false),
            vec![SignInEffect::EvaluateSignedOutWelcome]
        );
    }

    #[test]
    fn welcome_close_and_crash_facts_match_platform_and_phase_rules() {
        assert_eq!(
            welcome_closed_decision(DesktopPlatform::Macos, false, false),
            WelcomeCloseDecision::DestroyMainWindow
        );
        assert_eq!(
            welcome_closed_decision(DesktopPlatform::Windows, false, false),
            WelcomeCloseDecision::QuitApplication
        );
        assert_eq!(
            welcome_closed_decision(DesktopPlatform::Windows, true, false),
            WelcomeCloseDecision::Ignore
        );
        let reports = OperationReportSupervisor::new();
        let facts = crash_report_facts(
            &reports,
            false,
            true,
            Some("diagnostic".into()),
            CrashApplicationFacts {
                name: "DeepSeek Harness".into(),
                version: "1.0.0".into(),
                platform: "darwin".into(),
                arch: "arm64".into(),
                node: "24".into(),
                locale: "en".into(),
            },
        );
        assert_eq!(facts.phase, "running");
        assert!(facts.operation_history_planned);
        assert_eq!(facts.host_diagnostic.as_deref(), Some("diagnostic"));
    }
}
