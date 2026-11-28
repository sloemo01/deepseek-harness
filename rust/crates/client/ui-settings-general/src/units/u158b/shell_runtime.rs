//! Connection-state projection and timing rules for the settings trigger.
//!
//! The input is the real connection/backend state machine. This unit owns only
//! presentation timing: the 800 ms minimum connecting pill and the two-second
//! recovery confirmation measured from when that pill becomes visible.

use super::super::u158a::{CONNECTION_RECOVERY_FADE_MS, ConnectionIndicatorState, ConnectionState};

/// Platform-neutral connection projection with injectable milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionIndicatorRuntime {
    state: ConnectionState,
    previous: Option<ConnectionState>,
    connecting_since: Option<u64>,
    hold_connecting_until: Option<u64>,
    recovery_pending: bool,
    recovery_visible_since: Option<u64>,
}

impl Default for ConnectionIndicatorRuntime {
    fn default() -> Self {
        Self::new(ConnectionState::Connecting)
    }
}

impl ConnectionIndicatorRuntime {
    pub fn new(initial: ConnectionState) -> Self {
        Self {
            state: initial,
            previous: None,
            connecting_since: (initial == ConnectionState::Connecting).then_some(0),
            hold_connecting_until: None,
            recovery_pending: false,
            recovery_visible_since: None,
        }
    }

    pub fn state(&self) -> ConnectionState {
        self.state
    }

    /// Apply one state-machine transition at `now`. Repeated publication of the
    /// same state is not a new attempt and does not restart visible timing.
    pub fn transition(&mut self, next: ConnectionState, now: u64) {
        if next == self.state && self.previous.is_some() {
            return;
        }
        let previous = self.state;
        self.previous = Some(previous);
        self.state = next;
        match next {
            ConnectionState::Connecting => {
                self.connecting_since = Some(now);
                self.hold_connecting_until = None;
                self.recovery_pending = false;
                self.recovery_visible_since = None;
            }
            ConnectionState::Disconnected => {
                self.finish_connecting(now);
                self.recovery_pending = false;
                self.recovery_visible_since = None;
            }
            ConnectionState::Connected => {
                self.finish_connecting(now);
                if matches!(
                    previous,
                    ConnectionState::Disconnected | ConnectionState::Connecting
                ) {
                    self.recovery_pending = true;
                }
            }
        }
        self.settle(now);
    }

    /// Advance time-driven holds. Returns whether the visible projection changed.
    pub fn tick(&mut self, now: u64) -> bool {
        let before = self.indicator(now);
        self.settle(now);
        before != self.indicator(now)
    }

    /// Current trigger indicator. `now` is explicit so the shell and tests use
    /// the same clock-independent transition rules.
    pub fn indicator(&self, now: u64) -> Option<ConnectionIndicatorState> {
        if self.state == ConnectionState::Connecting
            || self.hold_connecting_until.is_some_and(|until| now < until)
        {
            return Some(ConnectionIndicatorState::Connecting);
        }
        if self.state == ConnectionState::Disconnected {
            return Some(ConnectionIndicatorState::Disconnected);
        }
        if self
            .recovery_visible_since
            .is_some_and(|since| now < since + super::super::u158a::RECOVERY_CONFIRMATION_MS)
        {
            return Some(ConnectionIndicatorState::Recovered);
        }
        None
    }

    /// Milliseconds after which `tick` can change the projection.
    pub fn next_deadline(&self, now: u64) -> Option<u64> {
        let mut deadlines = Vec::new();
        if let Some(until) = self.hold_connecting_until {
            deadlines.push(until);
        }
        if let Some(since) = self.recovery_visible_since {
            deadlines.push(since + super::super::u158a::RECOVERY_CONFIRMATION_MS);
        }
        deadlines
            .into_iter()
            .filter(|deadline| *deadline > now)
            .min()
    }

    fn finish_connecting(&mut self, now: u64) {
        let Some(started) = self.connecting_since.take() else {
            self.hold_connecting_until = None;
            return;
        };
        let elapsed = now.saturating_sub(started);
        self.hold_connecting_until = (elapsed < super::super::u158a::CONNECTING_MIN_VISIBLE_MS)
            .then_some(started + super::super::u158a::CONNECTING_MIN_VISIBLE_MS);
    }

    fn settle(&mut self, now: u64) {
        if self.hold_connecting_until.is_some_and(|until| now >= until) {
            self.hold_connecting_until = None;
            if self.recovery_pending && self.state == ConnectionState::Connected {
                self.recovery_pending = false;
                self.recovery_visible_since = Some(now);
            }
        }
        if self.recovery_pending
            && self.state == ConnectionState::Connected
            && self.hold_connecting_until.is_none()
        {
            self.recovery_pending = false;
            self.recovery_visible_since = Some(now);
        }
        if self
            .recovery_visible_since
            .is_some_and(|since| now >= since + super::super::u158a::RECOVERY_CONFIRMATION_MS)
        {
            self.recovery_visible_since = None;
        }
    }
}

/// Oracle millisecond constants re-exported for adapters.
pub const TIMING: (u64, u64, u64) = (
    super::super::u158a::CONNECTING_MIN_VISIBLE_MS,
    super::super::u158a::RECOVERY_CONFIRMATION_MS,
    CONNECTION_RECOVERY_FADE_MS,
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u158a::{CONNECTING_MIN_VISIBLE_MS, RECOVERY_CONFIRMATION_MS};

    #[test]
    fn timing_tuple_preserves_oracle_milliseconds() {
        assert_eq!(TIMING, (800, 2_000, 150));
    }

    #[test]
    fn instant_recovery_waits_for_the_connecting_minimum_then_confirms() {
        let mut runtime = ConnectionIndicatorRuntime::new(ConnectionState::Connected);
        runtime.transition(ConnectionState::Disconnected, 100);
        assert_eq!(
            runtime.indicator(100),
            Some(ConnectionIndicatorState::Disconnected)
        );
        runtime.transition(ConnectionState::Connecting, 200);
        assert_eq!(
            runtime.indicator(200),
            Some(ConnectionIndicatorState::Connecting)
        );
        runtime.transition(ConnectionState::Connected, 250);
        assert_eq!(
            runtime.indicator(250),
            Some(ConnectionIndicatorState::Connecting)
        );
        assert!(!runtime.tick(999));
        assert!(runtime.tick(1_000));
        assert_eq!(
            runtime.indicator(1_000),
            Some(ConnectionIndicatorState::Recovered)
        );
        assert_eq!(
            runtime.indicator(1_000 + RECOVERY_CONFIRMATION_MS - 1),
            Some(ConnectionIndicatorState::Recovered)
        );
        runtime.tick(1_000 + RECOVERY_CONFIRMATION_MS);
        assert_eq!(runtime.indicator(1_000 + RECOVERY_CONFIRMATION_MS), None);
        assert_eq!(CONNECTING_MIN_VISIBLE_MS, 800);
    }

    #[test]
    fn long_attempt_confirms_immediately() {
        let mut runtime = ConnectionIndicatorRuntime::new(ConnectionState::Connected);
        runtime.transition(ConnectionState::Connecting, 10);
        runtime.transition(ConnectionState::Connected, 810);
        assert_eq!(
            runtime.indicator(810),
            Some(ConnectionIndicatorState::Recovered)
        );
    }

    #[test]
    fn disconnect_cancels_pending_recovery() {
        let mut runtime = ConnectionIndicatorRuntime::new(ConnectionState::Connected);
        runtime.transition(ConnectionState::Connecting, 10);
        runtime.transition(ConnectionState::Disconnected, 20);
        assert_eq!(
            runtime.indicator(800),
            Some(ConnectionIndicatorState::Connecting)
        );
        runtime.tick(810);
        assert_eq!(
            runtime.indicator(810),
            Some(ConnectionIndicatorState::Disconnected)
        );
    }
}
