//! The `approvalState` projection fold.
//!
//! State shape and transitions mirror the TypeScript projection definition:
//! the last `approval/policy` is the override, `turn/start` opens the turn
//! enclosure, and `turn/end` closes it. Unrelated events must not change the
//! state.

use dsh_prelude::serde::{Deserialize, Serialize};

use super::facades::{ApprovalSession, ApprovalSessionEvent};
use super::types::ApprovalPolicy;

/// Persisted-cache invalidation version of the TypeScript unit.
pub const APPROVAL_STATE_VERSION: u32 = 1;

/// Approval projection state for one Session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalState {
    /// The session's last durable override; absent means the configured
    /// deployment default applies.
    pub policy: Option<ApprovalPolicy>,
    /// Whether the committed log is currently enclosed by an open turn.
    pub turn_open: bool,
}

impl ApprovalState {
    pub fn initial() -> Self {
        Self {
            policy: None,
            turn_open: false,
        }
    }

    /// Pure transition for one committed event. Invalid policy payloads are
    /// ignored here because payload admission is the Session reader/parser
    /// boundary; valid committed events fold exactly like the oracle.
    pub fn apply(self, event: &ApprovalSessionEvent) -> Self {
        match event.kind.as_str() {
            "approval/policy" => {
                let policy = event
                    .data
                    .get("policy")
                    .and_then(dsh_prelude::serde_json::Value::as_str)
                    .and_then(ApprovalPolicy::parse);
                match policy {
                    Some(policy) if self.policy != Some(policy) => Self {
                        policy: Some(policy),
                        ..self
                    },
                    _ => self,
                }
            }
            "turn/start" if !self.turn_open => Self {
                turn_open: true,
                ..self
            },
            "turn/end" if self.turn_open => Self {
                turn_open: false,
                ..self
            },
            _ => self,
        }
    }

    /// Fold one committed prefix in order.
    pub fn fold(events: &[ApprovalSessionEvent]) -> Self {
        events.iter().fold(Self::initial(), Self::apply)
    }
}

/// Read the current approval state from a Session facade. This local fold is
/// the narrow replacement for `ProjectionHandle<ApprovalState>::stateOf` until
/// the session-projection lane exposes its registry in Rust.
pub fn approval_state_of(session: &dyn ApprovalSession) -> ApprovalState {
    ApprovalState::fold(&session.snapshot_events())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn fold_tracks_last_policy_and_turn_enclosure() {
        let events = vec![
            ApprovalSessionEvent::new("turn/start", json!({"turn":1})),
            ApprovalSessionEvent::new("approval/policy", json!({"policy":"never"})),
            ApprovalSessionEvent::new("approval/policy", json!({"policy":"ask"})),
        ];
        assert_eq!(
            ApprovalState::fold(&events),
            ApprovalState {
                policy: Some(ApprovalPolicy::Ask),
                turn_open: true,
            }
        );
        let mut closed = events;
        closed.push(ApprovalSessionEvent::new(
            "turn/end",
            json!({"turn":1,"reason":{"kind":"completed"}}),
        ));
        assert_eq!(ApprovalState::fold(&closed).turn_open, false);
    }
}
