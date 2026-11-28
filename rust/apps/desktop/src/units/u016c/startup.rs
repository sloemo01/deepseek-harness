//! Startup window selection, navigation deduplication, and primary-window focus
//! behavior extracted from the main orchestration path.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WelcomeAuthentication {
    pub logged_in: bool,
    pub has_api_key: bool,
}

/// true only when neither authentication route is configured.
pub fn needs_welcome(authentication: WelcomeAuthentication) -> bool {
    !authentication.logged_in && !authentication.has_api_key
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InitialWindow {
    None,
    Welcome,
    Workspace,
}

/// Choose the first visible window after Host readiness. An already entered
/// workspace is never replaced merely because credentials disappeared before
/// the account stream's signed-out transition is evaluated.
pub fn initial_window(
    quitting: bool,
    recovery_active: bool,
    backend_ready: bool,
    entered_workspace: bool,
    authentication: WelcomeAuthentication,
) -> InitialWindow {
    if quitting || recovery_active || !backend_ready {
        return InitialWindow::None;
    }
    if !entered_workspace && needs_welcome(authentication) {
        InitialWindow::Welcome
    } else {
        InitialWindow::Workspace
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NavigationRequest {
    Ignore,
    Start { window_id: u64, url: String },
    Join { window_id: u64, url: String },
}

/// Main-window navigation deduplication. A repeated load of the same URL in the
/// same live window joins the original promise; crashes and explicit generation
/// replacement clear the entry externally.
#[derive(Clone, Debug, Default)]
pub struct NavigationCoordinator {
    active: Option<(u64, String)>,
}

impl NavigationCoordinator {
    pub fn navigate(
        &mut self,
        quitting: bool,
        window_id: Option<u64>,
        window_destroyed: bool,
        url: &str,
    ) -> NavigationRequest {
        if quitting || window_id.is_none() || window_destroyed {
            return NavigationRequest::Ignore;
        }
        let window_id = window_id.expect("checked above");
        if self.active.as_ref() == Some(&(window_id, url.to_string())) {
            return NavigationRequest::Join {
                window_id,
                url: url.into(),
            };
        }
        self.active = Some((window_id, url.into()));
        NavigationRequest::Start {
            window_id,
            url: url.into(),
        }
    }

    /// Renderer crashes and backend replacement explicitly invalidate the entry.
    pub fn clear(&mut self) {
        self.active = None;
    }

    pub fn active(&self) -> Option<(u64, &str)> {
        self.active
            .as_ref()
            .map(|(window, url)| (*window, url.as_str()))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusPrimaryWindow {
    IgnoreQuitting,
    FocusMandatory,
    RecreateWindow { backend_ready: bool },
    KeepStartupWindowHidden,
    RestoreShowFocus,
}

/// Focus behavior for tray, deep links, browser-return, and macOS activation.
/// A main window created only as an offscreen startup owner stays hidden until
/// welcome/workspace selection permits it to appear.
pub fn focus_primary_window(
    quitting: bool,
    mandatory_blocking: bool,
    window_exists: bool,
    window_destroyed: bool,
    window_is_main: bool,
    entered_workspace: bool,
    minimized: bool,
    backend_ready: bool,
) -> FocusPrimaryWindow {
    if quitting {
        return FocusPrimaryWindow::IgnoreQuitting;
    }
    if mandatory_blocking {
        return FocusPrimaryWindow::FocusMandatory;
    }
    if !window_exists || window_destroyed {
        return FocusPrimaryWindow::RecreateWindow { backend_ready };
    }
    if window_is_main && !entered_workspace {
        return FocusPrimaryWindow::KeepStartupWindowHidden;
    }
    let _ = minimized;
    FocusPrimaryWindow::RestoreShowFocus
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WelcomeShow {
    IgnoreQuitting,
    ShowFocusExisting { track_page_view: bool },
    JoinOpening,
    StartOpening,
}

/// Concurrent welcome opens join; an existing hidden window emits exactly one
/// analytics page-view when it becomes visible again.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WelcomeWindowGate {
    opening: bool,
}

impl WelcomeWindowGate {
    pub fn show(
        &mut self,
        quitting: bool,
        exists: bool,
        destroyed: bool,
        visible: bool,
    ) -> WelcomeShow {
        if quitting {
            return WelcomeShow::IgnoreQuitting;
        }
        if exists && !destroyed {
            return WelcomeShow::ShowFocusExisting {
                track_page_view: !visible,
            };
        }
        if self.opening {
            WelcomeShow::JoinOpening
        } else {
            self.opening = true;
            WelcomeShow::StartOpening
        }
    }

    pub fn finish_opening(&mut self) {
        self.opening = false;
    }

    pub fn opening(&self) -> bool {
        self.opening
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FatalReportAction {
    PersistOnly,
    RecoveryDialog,
}

/// Fatal reports never open another dialog during shutdown, but still record
/// the teardown failure in the crash report.
pub fn fatal_report_action(shutting_down: bool) -> FatalReportAction {
    if shutting_down {
        FatalReportAction::PersistOnly
    } else {
        FatalReportAction::RecoveryDialog
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_window_requires_ready_backend_and_authentication() {
        assert_eq!(
            initial_window(
                false,
                false,
                true,
                false,
                WelcomeAuthentication {
                    logged_in: false,
                    has_api_key: false
                }
            ),
            InitialWindow::Welcome
        );
        assert_eq!(
            initial_window(
                false,
                false,
                true,
                false,
                WelcomeAuthentication {
                    logged_in: true,
                    has_api_key: false
                }
            ),
            InitialWindow::Workspace
        );
        assert_eq!(
            initial_window(
                false,
                false,
                true,
                true,
                WelcomeAuthentication {
                    logged_in: false,
                    has_api_key: false
                }
            ),
            InitialWindow::Workspace
        );
        assert_eq!(
            initial_window(
                false,
                false,
                false,
                false,
                WelcomeAuthentication {
                    logged_in: false,
                    has_api_key: false
                }
            ),
            InitialWindow::None
        );
        assert!(needs_welcome(WelcomeAuthentication {
            logged_in: false,
            has_api_key: false
        }));
        assert!(!needs_welcome(WelcomeAuthentication {
            logged_in: false,
            has_api_key: true
        }));
    }

    #[test]
    fn navigation_joins_same_window_url_and_replaces_or_ignores_correctly() {
        let mut navigation = NavigationCoordinator::default();
        assert_eq!(
            navigation.navigate(false, Some(1), false, "dsh-app://app/"),
            NavigationRequest::Start {
                window_id: 1,
                url: "dsh-app://app/".into(),
            }
        );
        assert_eq!(
            navigation.navigate(false, Some(1), false, "dsh-app://app/"),
            NavigationRequest::Join {
                window_id: 1,
                url: "dsh-app://app/".into(),
            }
        );
        assert_eq!(
            navigation.navigate(true, Some(1), false, "dsh-app://app/"),
            NavigationRequest::Ignore
        );
        navigation.clear();
        assert_eq!(navigation.active(), None);
    }

    #[test]
    fn focus_preserves_startup_visibility_and_mandatory_priority() {
        assert_eq!(
            focus_primary_window(true, false, true, false, true, true, false, true),
            FocusPrimaryWindow::IgnoreQuitting
        );
        assert_eq!(
            focus_primary_window(false, true, true, false, true, true, false, true),
            FocusPrimaryWindow::FocusMandatory
        );
        assert_eq!(
            focus_primary_window(false, false, false, false, true, true, false, true),
            FocusPrimaryWindow::RecreateWindow {
                backend_ready: true
            }
        );
        assert_eq!(
            focus_primary_window(false, false, true, false, true, false, false, true),
            FocusPrimaryWindow::KeepStartupWindowHidden
        );
        assert_eq!(
            focus_primary_window(false, false, true, false, true, true, true, true),
            FocusPrimaryWindow::RestoreShowFocus
        );
    }

    #[test]
    fn welcome_gate_joins_opening_and_tracks_only_hidden_reopen() {
        let mut gate = WelcomeWindowGate::default();
        assert_eq!(
            gate.show(false, false, false, false),
            WelcomeShow::StartOpening
        );
        assert_eq!(
            gate.show(false, false, false, false),
            WelcomeShow::JoinOpening
        );
        gate.finish_opening();
        assert_eq!(
            gate.show(false, true, false, false),
            WelcomeShow::ShowFocusExisting {
                track_page_view: true,
            }
        );
        assert_eq!(
            gate.show(false, true, false, true),
            WelcomeShow::ShowFocusExisting {
                track_page_view: false,
            }
        );
        assert_eq!(
            gate.show(true, true, false, false),
            WelcomeShow::IgnoreQuitting
        );
        assert_eq!(
            fatal_report_action(false),
            FatalReportAction::RecoveryDialog
        );
        assert_eq!(fatal_report_action(true), FatalReportAction::PersistOnly);
    }
}
