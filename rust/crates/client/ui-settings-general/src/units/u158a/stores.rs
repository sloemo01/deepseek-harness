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
    mounted_onboarding: Option<String>,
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

    /// Coordinate one render turn exactly as the shell contract specifies: an
    /// inactive blank-Hero fact resets the completion memory, an explicitly
    /// requested step wins over automatic progression, and a newly appearing
    /// step takes down the settings panel because step chrome owns the stage.
    pub fn coordinate_onboarding<'a>(
        &mut self,
        steps: &'a [SettingsOnboardingStep],
        onboarding_active: bool,
    ) -> Option<&'a SettingsOnboardingStep> {
        if !onboarding_active {
            self.reset_onboarding_completions();
        }
        let step = self.active_onboarding(steps, onboarding_active);
        let appeared = step.is_some() && self.mounted_onboarding.is_none();
        self.mounted_onboarding = step.map(|step| step.id.clone());
        if appeared && self.open {
            self.close();
        }
        step
    }
}

/// Activation fact projected from the retained main Session list. Before the
/// main view has retained a Session there is no nonblank incumbent, so the
/// onboarding stage remains active exactly as it does for a blank main Hero.
pub fn blank_hero_onboarding_active(list_ready: bool, retained_main_blank: Option<bool>) -> bool {
    list_ready && retained_main_blank.unwrap_or(true)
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct SettingsOnboardingRegistration {
    token: u64,
    sequence: u64,
    step: SettingsOnboardingStep,
}

/// Native projection of the `settings.onboarding` slot ledger. Registration
/// order breaks equal-order ties, matching the stable ledger ordering of the
/// TypeScript slot projection; callers receive only the ordered public rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsOnboardingRegistry {
    entries: Vec<SettingsOnboardingRegistration>,
    next_token: u64,
}

impl SettingsOnboardingRegistry {
    /// Register or replace one step id. Re-registration keeps the id's first
    /// ledger position, just as a slot contribution update does not reorder
    /// equal-order contributions merely because its options changed.
    pub fn register(&mut self, id: impl Into<String>, order: i32) -> u64 {
        let id = id.into();
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.step.id == id) {
            entry.step.order = order;
            return entry.token;
        }
        self.next_token = self.next_token.saturating_add(1);
        let token = self.next_token;
        self.entries.push(SettingsOnboardingRegistration {
            token,
            sequence: token,
            step: SettingsOnboardingStep { id, order },
        });
        token
    }

    pub fn unregister(&mut self, token: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.token != token);
        self.entries.len() != before
    }

    pub fn steps(&self) -> Vec<SettingsOnboardingStep> {
        let mut entries = self.entries.iter().collect::<Vec<_>>();
        entries.sort_by_key(|entry| (entry.step.order, entry.sequence));
        entries
            .into_iter()
            .map(|entry| entry.step.clone())
            .collect()
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, order: i32) -> SettingsOnboardingStep {
        SettingsOnboardingStep {
            id: id.into(),
            order,
        }
    }

    #[test]
    fn onboarding_registry_projects_order_and_stable_equal_order_ties() {
        let mut registry = SettingsOnboardingRegistry::default();
        registry.register("credential", 0);
        registry.register("welcome", -100);
        registry.register("default-order", 0);
        assert_eq!(
            registry.steps(),
            vec![
                step("welcome", -100),
                step("credential", 0),
                step("default-order", 0)
            ]
        );
    }

    #[test]
    fn automatic_completion_transfers_to_the_next_registered_step_once() {
        let steps = vec![step("welcome", -100), step("credential", 0)];
        let mut shell = SettingsShellState::default();
        assert_eq!(
            shell
                .coordinate_onboarding(&steps, true)
                .map(|s| s.id.as_str()),
            Some("welcome")
        );
        shell.complete_onboarding("welcome");
        shell.complete_onboarding("welcome");
        assert_eq!(
            shell
                .coordinate_onboarding(&steps, true)
                .map(|s| s.id.as_str()),
            Some("credential")
        );
    }

    #[test]
    fn inactive_blank_hero_resets_completion_but_explicit_request_still_mounts() {
        let steps = vec![step("credential", 0)];
        let mut shell = SettingsShellState::default();
        shell.complete_onboarding("credential");
        assert!(shell.coordinate_onboarding(&steps, false).is_none());
        shell.request_onboarding("credential");
        let mounted = shell.coordinate_onboarding(&steps, false).unwrap();
        assert_eq!(mounted.id, "credential");
    }

    #[test]
    fn appearing_step_closes_an_open_settings_panel() {
        let steps = vec![step("credential", 0)];
        let mut shell = SettingsShellState::default();
        assert!(shell.coordinate_onboarding(&steps, false).is_none());
        shell.open();
        assert!(shell.coordinate_onboarding(&steps, true).is_some());
        assert!(!shell.open);
    }

    #[test]
    fn blank_hero_activation_includes_the_preretention_window() {
        assert!(blank_hero_onboarding_active(true, None));
        assert!(blank_hero_onboarding_active(true, Some(true)));
        assert!(!blank_hero_onboarding_active(true, Some(false)));
        assert!(!blank_hero_onboarding_active(false, None));
    }
}
