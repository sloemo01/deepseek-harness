//! State machines for the settings shell, document action, desktop updates,
//! update channel selector, connection indicator, and host release prompt.

use std::collections::BTreeSet;

/// Settings dialog open state and active section selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsShellState {
    pub open: bool,
    pub active_id: Option<String>,
    pub requested_onboarding: Option<String>,
    pub completed_onboarding: BTreeSet<String>,
}

impl SettingsShellState {
    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.active_id = None;
    }

    pub fn select(&mut self, id: impl Into<String>) {
        self.active_id = Some(id.into());
    }

    pub fn open_section(&mut self, id: impl Into<String>) {
        self.active_id = Some(id.into());
        self.open = true;
    }

    pub fn request_onboarding(&mut self, step_id: impl Into<String>) {
        self.close();
        self.requested_onboarding = Some(step_id.into());
    }

    pub fn complete_onboarding(&mut self, step_id: &str) {
        self.requested_onboarding = None;
        self.completed_onboarding.insert(step_id.to_string());
    }

    pub fn reset_onboarding_completions(&mut self) {
        self.completed_onboarding.clear();
    }

    /// Resolve the active section id, falling back to the first available row.
    pub fn resolved_active<'a>(&'a self, rows: &'a [SettingsSectionRow]) -> Option<&'a str> {
        if let Some(id) = &self.active_id {
            if rows.iter().any(|r| r.id == *id) {
                return Some(id.as_str());
            }
        }
        rows.first().map(|r| r.id.as_str())
    }

    /// Determine which onboarding step should currently mount, if any.
    pub fn active_onboarding<'a>(
        &self,
        steps: &'a [SettingsOnboardingStep],
        onboarding_active: bool,
    ) -> Option<&'a SettingsOnboardingStep> {
        if let Some(req) = &self.requested_onboarding {
            return steps.iter().find(|s| s.id == *req);
        }
        if onboarding_active {
            steps
                .iter()
                .find(|s| !self.completed_onboarding.contains(&s.id))
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSectionRow {
    pub id: String,
    pub order: i32,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsOnboardingStep {
    pub id: String,
    pub order: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsDocumentStatus {
    #[default]
    Idle,
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsDocumentState {
    pub status: SettingsDocumentStatus,
    pub opening: bool,
    pub error: Option<String>,
}

impl SettingsDocumentState {
    pub fn begin_load(&mut self) {
        self.status = SettingsDocumentStatus::Loading;
        self.error = None;
    }

    pub fn apply_describe(&mut self, has_document: Option<bool>, error: Option<String>) {
        match has_document {
            Some(true) => {
                self.status = SettingsDocumentStatus::Ready;
                self.error = None;
            }
            Some(false) => {
                self.status = SettingsDocumentStatus::Unavailable;
                self.error = None;
            }
            None => {
                if let Some(err) = error {
                    self.status = SettingsDocumentStatus::Unavailable;
                    self.error = Some(err);
                }
            }
        }
    }

    pub fn begin_open(&mut self) -> bool {
        if self.status != SettingsDocumentStatus::Ready || self.opening {
            return false;
        }
        self.opening = true;
        self.error = None;
        true
    }

    pub fn finish_open(&mut self, error: Option<String>) {
        self.opening = false;
        self.error = error;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopUpdatePhase {
    Idle,
    Checking,
    Available,
    Downloading,
    Verifying,
    Ready,
    Installing,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopUpdatePresentation {
    pub phase: DesktopUpdatePhase,
    pub version: Option<String>,
    pub progress_percent: Option<u8>,
    pub configuration_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopUpdateView {
    pub presentation: Option<DesktopUpdatePresentation>,
    pub failed: bool,
    pub opening: bool,
}

impl DesktopUpdateView {
    pub fn receive_presentation(&mut self, presentation: DesktopUpdatePresentation) {
        let started_download = presentation.phase == DesktopUpdatePhase::Downloading
            && self.presentation.as_ref().map(|p| p.phase) != Some(DesktopUpdatePhase::Downloading);
        self.presentation = Some(presentation);
        self.failed = false;
        if started_download {
            self.opening = false;
        }
    }

    pub fn can_open(&self) -> bool {
        if self.opening {
            return false;
        }
        if let Some(p) = &self.presentation {
            if p.configuration_error.is_none()
                && matches!(
                    p.phase,
                    DesktopUpdatePhase::Checking
                        | DesktopUpdatePhase::Verifying
                        | DesktopUpdatePhase::Installing
                )
            {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopUpdateChannel {
    Stable,
    Nightly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopChannelState {
    pub channel: DesktopUpdateChannel,
    pub changing: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelNoticeOutcome {
    Configuration,
    Applied,
    Save,
    Uncertain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelNotice {
    pub sequence: u64,
    pub outcome: ChannelNoticeOutcome,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopChannelSnapshot {
    pub state: Option<DesktopChannelState>,
    pub failed: bool,
    pub pending: Option<DesktopUpdateChannel>,
    pub notice: Option<ChannelNotice>,
    sequence: u64,
}

impl DesktopChannelSnapshot {
    pub fn receive(&mut self, state: DesktopChannelState) {
        let own_save_failure = self.pending.is_some()
            || self.notice.map(|n| n.outcome) == Some(ChannelNoticeOutcome::Uncertain);
        let prev_err = self.state.as_ref().and_then(|s| s.error.as_deref());
        let notify = !own_save_failure
            && state.error.is_some()
            && state.error.as_deref() != Some("cleanup")
            && state.error.as_deref() != prev_err;
        self.state = Some(state);
        self.failed = false;
        if notify {
            self.sequence += 1;
            self.notice = Some(ChannelNotice {
                sequence: self.sequence,
                outcome: ChannelNoticeOutcome::Configuration,
            });
        }
    }

    pub fn begin_select(&mut self, channel: DesktopUpdateChannel) -> bool {
        if self.pending.is_some() {
            return false;
        }
        if let Some(st) = &self.state {
            if st.channel == channel && st.error.is_none() && !st.changing {
                return false;
            }
        }
        self.notice = None;
        self.pending = Some(channel);
        true
    }

    pub fn finish_select(
        &mut self,
        new_state: Option<DesktopChannelState>,
        outcome: Option<ChannelNoticeOutcome>,
    ) {
        self.pending = None;
        if let Some(st) = new_state {
            self.state = Some(st);
            self.failed = false;
        }
        if let Some(outcome) = outcome {
            self.sequence += 1;
            self.notice = Some(ChannelNotice {
                sequence: self.sequence,
                outcome,
            });
        }
    }

    pub fn dismiss_notice(&mut self, sequence: u64) {
        if self.notice.map(|n| n.sequence) == Some(sequence) {
            self.notice = None;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionState {
    #[default]
    Connected,
    Connecting,
    Disconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionIndicatorState {
    Connecting,
    Disconnected,
    Recovered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostReleaseChange {
    pub previous_release: String,
    pub next_release: String,
    pub dismissed: bool,
}
