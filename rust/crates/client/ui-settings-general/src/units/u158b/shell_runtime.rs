//! Deterministic settings-root interaction coordinators from `SettingsRoot.tsx`.
//!
//! React effects are replaced by explicit state transitions. GPUI adapters supply
//! timestamps and schedule the returned deadlines; the event ordering and minimum
//! visibility rules remain testable here.

use std::collections::BTreeSet;

use crate::units::u158c::{SettingsOnboardingStep, ShellConnectionState};

/// Recovery pill visibility (`RECOVERY_CONFIRMATION_MS`).
pub const RECOVERY_CONFIRMATION_MS: u64 = 2_000;
/// Minimum visible time for the connecting pill (`CONNECTING_MIN_VISIBLE_MS`).
pub const CONNECTING_MIN_VISIBLE_MS: u64 = 800;

/// Effective connection indicator state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionIndicatorState {
    Connecting,
    Disconnected,
    Recovered,
}

/// Connection transition timer and recovery coordinator.
#[derive(Clone, Debug, Default)]
pub struct ConnectionIndicatorController {
    previous: Option<ShellConnectionState>,
    connecting_since: Option<u64>,
    hold_until: Option<u64>,
    recovery_pending: bool,
    recovery_until: Option<u64>,
}

impl ConnectionIndicatorController {
    /// Apply a connection-state transition at `now_ms`. Repeated identical
    /// states are harmless; only entering/leaving `connecting` changes timing.
    pub fn transition(&mut self, state: ShellConnectionState, now_ms: u64) {
        if state == ShellConnectionState::Connecting && self.connecting_since.is_none() {
            self.connecting_since = Some(now_ms);
        }
        if state != ShellConnectionState::Connecting {
            if let Some(started) = self.connecting_since.take() {
                let elapsed = now_ms.saturating_sub(started);
                let remaining = CONNECTING_MIN_VISIBLE_MS.saturating_sub(elapsed);
                self.hold_until = (remaining > 0).then_some(now_ms + remaining);
            }
        }
        if state != ShellConnectionState::Connected {
            self.recovery_pending = false;
            self.recovery_until = None;
        } else if matches!(
            self.previous,
            Some(ShellConnectionState::Disconnected | ShellConnectionState::Connecting)
        ) {
            self.recovery_pending = true;
            self.recovery_until = None;
        }
        self.previous = Some(state);
    }

    /// Current indicator, advancing hold/recovery deadlines deterministically
    /// at the caller-supplied timestamp.
    pub fn indicator(
        &mut self,
        state: ShellConnectionState,
        now_ms: u64,
    ) -> Option<ConnectionIndicatorState> {
        if state == ShellConnectionState::Connecting {
            return Some(ConnectionIndicatorState::Connecting);
        }
        if let Some(until) = self.hold_until {
            if now_ms < until {
                return Some(ConnectionIndicatorState::Connecting);
            }
            self.hold_until = None;
            if self.recovery_pending && state == ShellConnectionState::Connected {
                self.recovery_pending = false;
                self.recovery_until = Some(now_ms + RECOVERY_CONFIRMATION_MS);
            }
        } else if self.recovery_pending && state == ShellConnectionState::Connected {
            self.recovery_pending = false;
            self.recovery_until = Some(now_ms + RECOVERY_CONFIRMATION_MS);
        }
        if state == ShellConnectionState::Disconnected {
            return Some(ConnectionIndicatorState::Disconnected);
        }
        if let Some(until) = self.recovery_until {
            if now_ms < until && state == ShellConnectionState::Connected {
                return Some(ConnectionIndicatorState::Recovered);
            }
            if now_ms >= until || state != ShellConnectionState::Connected {
                self.recovery_until = None;
            }
        }
        None
    }
}

/// Exact onboarding coordinator state owned locally by the settings root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnboardingCoordinator {
    pub requested: Option<String>,
    pub completed: BTreeSet<String>,
    seen_step: Option<String>,
}

impl OnboardingCoordinator {
    /// Select the one mounted step: explicit request first, otherwise the
    /// first incomplete ordered step while the empty-main-session fact is active.
    pub fn active_step<'a>(
        &self,
        steps: &'a [SettingsOnboardingStep],
        onboarding_active: bool,
    ) -> Option<&'a SettingsOnboardingStep> {
        if let Some(requested) = &self.requested {
            return steps.iter().find(|step| step.id == *requested);
        }
        if onboarding_active {
            steps.iter().find(|step| !self.completed.contains(&step.id))
        } else {
            None
        }
    }

    /// The web effect clears completions whenever onboarding is no longer active.
    pub fn sync_activity(&mut self, onboarding_active: bool) {
        if !onboarding_active {
            self.completed.clear();
        }
    }

    /// Record the current mounted step. Returns `true` when a step newly
    /// appeared and therefore an open settings panel must close.
    pub fn observe_step(&mut self, step: Option<&str>) -> bool {
        let appeared = self.seen_step.is_none() && step.is_some();
        self.seen_step = step.map(str::to_owned);
        appeared
    }

    /// Complete one step, clearing only the explicit request identity.
    pub fn complete(&mut self, id: &str) {
        self.requested = None;
        self.completed.insert(id.to_owned());
    }

    /// Explicit launcher request: the settings panel closes and this step mounts.
    pub fn request(&mut self, id: impl Into<String>) {
        self.requested = Some(id.into());
    }

    pub fn reset_seen(&mut self) {
        self.seen_step = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connecting_has_minimum_visible_time_before_recovery() {
        let mut controller = ConnectionIndicatorController::default();
        controller.transition(ShellConnectionState::Connecting, 1_000);
        assert_eq!(
            controller.indicator(ShellConnectionState::Connecting, 1_000),
            Some(ConnectionIndicatorState::Connecting)
        );
        controller.transition(ShellConnectionState::Connected, 1_300);
        assert_eq!(
            controller.indicator(ShellConnectionState::Connected, 1_300),
            Some(ConnectionIndicatorState::Connecting)
        );
        assert_eq!(
            controller.indicator(ShellConnectionState::Connected, 1_799),
            Some(ConnectionIndicatorState::Connecting)
        );
        assert_eq!(
            controller.indicator(ShellConnectionState::Connected, 1_800),
            Some(ConnectionIndicatorState::Recovered)
        );
        assert_eq!(
            controller.indicator(ShellConnectionState::Connected, 3_799),
            Some(ConnectionIndicatorState::Recovered)
        );
        assert_eq!(
            controller.indicator(ShellConnectionState::Connected, 3_800),
            None
        );
    }

    #[test]
    fn disconnected_suppresses_recovery_and_connecting_restarts_clock() {
        let mut controller = ConnectionIndicatorController::default();
        controller.transition(ShellConnectionState::Disconnected, 0);
        assert_eq!(
            controller.indicator(ShellConnectionState::Disconnected, 0),
            Some(ConnectionIndicatorState::Disconnected)
        );
        controller.transition(ShellConnectionState::Connected, 10);
        assert_eq!(
            controller.indicator(ShellConnectionState::Connected, 10),
            Some(ConnectionIndicatorState::Recovered)
        );
        controller.transition(ShellConnectionState::Disconnected, 100);
        assert_eq!(
            controller.indicator(ShellConnectionState::Disconnected, 100),
            Some(ConnectionIndicatorState::Disconnected)
        );
    }

    #[test]
    fn onboarding_prefers_explicit_then_first_incomplete_and_closes_on_appearance() {
        let steps = vec![
            SettingsOnboardingStep {
                id: "models".into(),
                order: 0,
            },
            SettingsOnboardingStep {
                id: "account".into(),
                order: 1,
            },
        ];
        let mut coordinator = OnboardingCoordinator::default();
        assert_eq!(
            coordinator.active_step(&steps, true).map(|s| s.id.as_str()),
            Some("models")
        );
        assert!(coordinator.observe_step(Some("models")));
        assert!(!coordinator.observe_step(Some("models")));
        coordinator.complete("models");
        assert_eq!(
            coordinator.active_step(&steps, true).map(|s| s.id.as_str()),
            Some("account")
        );
        coordinator.request("models");
        assert_eq!(
            coordinator
                .active_step(&steps, false)
                .map(|s| s.id.as_str()),
            Some("models")
        );
        coordinator.sync_activity(false);
        assert!(coordinator.completed.is_empty());
    }
}
