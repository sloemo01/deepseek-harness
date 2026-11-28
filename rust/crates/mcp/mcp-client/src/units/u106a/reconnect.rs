//! Pure reconnect outage decisions shared by live MCP connection supervisors.

use super::config::ResolvedReconnectPolicy;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReconnectDecision {
    /// No automatic reconnect is enabled. `connected` distinguishes the two
    /// user-visible explanations owned by the supervisor.
    Disabled { connected: bool },
    /// The consecutive-attempt budget for this outage is exhausted.
    GaveUp { max_attempts: u64 },
    /// Wait this long, then run the numbered attempt.
    Retry {
        attempt: u64,
        max_attempts: u64,
        delay_ms: u64,
    },
}

/// Decide the next step after a failed initial connect or a lost connection.
///
/// One outage shares one attempt budget. A connection that survived at least
/// `maxDelayMs` before being lost proves the endpoint was recently healthy and
/// resets the consecutive-failure count. Delays double from `initialDelayMs`
/// and cap at `maxDelayMs`.
pub fn decide_reconnect(
    policy: &ResolvedReconnectPolicy,
    connected_duration_ms: Option<u64>,
    prior_failed_attempts: u64,
) -> ReconnectDecision {
    let connected = connected_duration_ms.is_some();
    if !policy.enabled {
        return ReconnectDecision::Disabled { connected };
    }
    let reset = connected_duration_ms.is_some_and(|duration| duration >= policy.max_delay_ms);
    let failed_attempts = if reset {
        1
    } else {
        prior_failed_attempts.saturating_add(1)
    };
    if failed_attempts > policy.max_attempts {
        return ReconnectDecision::GaveUp {
            max_attempts: policy.max_attempts,
        };
    }
    let shift = failed_attempts.saturating_sub(1).min(63) as u32;
    let exponential = policy.initial_delay_ms.saturating_mul(1u64 << shift);
    ReconnectDecision::Retry {
        attempt: failed_attempts,
        max_attempts: policy.max_attempts,
        delay_ms: exponential.min(policy.max_delay_ms),
    }
}

/// The exact supervisor warning action for a retry state.
pub fn retry_action(connected_before_failure: bool) -> &'static str {
    if connected_before_failure {
        "connection lost; reconnecting"
    } else {
        "connection failed; retrying"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u106a::config::RECONNECT_DEFAULTS;

    #[test]
    fn backoff_doubles_and_caps() {
        assert_eq!(
            decide_reconnect(&RECONNECT_DEFAULTS, None, 0),
            ReconnectDecision::Retry {
                attempt: 1,
                max_attempts: 10,
                delay_ms: 500,
            }
        );
        assert_eq!(
            decide_reconnect(&RECONNECT_DEFAULTS, None, 2),
            ReconnectDecision::Retry {
                attempt: 3,
                max_attempts: 10,
                delay_ms: 2_000,
            }
        );
        assert_eq!(
            decide_reconnect(&RECONNECT_DEFAULTS, None, 9),
            ReconnectDecision::Retry {
                attempt: 10,
                max_attempts: 10,
                delay_ms: 30_000,
            }
        );
    }

    #[test]
    fn long_lived_connection_resets_outage_budget() {
        assert_eq!(
            decide_reconnect(&RECONNECT_DEFAULTS, Some(30_000), 9),
            ReconnectDecision::Retry {
                attempt: 1,
                max_attempts: 10,
                delay_ms: 500,
            }
        );
    }

    #[test]
    fn exhaustion_and_disablement_are_distinct() {
        assert_eq!(
            decide_reconnect(&RECONNECT_DEFAULTS, None, 10),
            ReconnectDecision::GaveUp { max_attempts: 10 }
        );
        let disabled = ResolvedReconnectPolicy {
            enabled: false,
            ..RECONNECT_DEFAULTS
        };
        assert_eq!(
            decide_reconnect(&disabled, Some(1), 0),
            ReconnectDecision::Disabled { connected: true }
        );
    }
}
