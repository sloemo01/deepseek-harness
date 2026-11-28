//! Session-scoped steering identity reconstruction.

use std::collections::HashSet;

use serde_json::Value;

use crate::units::u116c::framework::SessionEventLike;

/// Event-sourced copy of Session inbox state used by Chat steering behavior.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SteeringHistory {
    pub next_turn: Vec<Value>,
    pub next_step: Vec<Value>,
    pub claimed_next_step: HashSet<String>,
}

fn identities(value: Option<&Value>) -> Vec<Value> {
    value.and_then(Value::as_array).cloned().unwrap_or_default()
}

fn usize_index(value: Option<&Value>) -> Option<usize> {
    value
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
}

fn identity_id(value: &Value) -> Option<&str> {
    value.get("id").and_then(Value::as_str)
}

fn splice(
    target: &mut Vec<Value>,
    start: usize,
    remove: usize,
    inserted: Vec<Value>,
) -> Vec<Value> {
    let bounded_start = start.min(target.len());
    let bounded_remove = remove.min(target.len().saturating_sub(bounded_start));
    let removed: Vec<Value> = target
        .iter()
        .skip(bounded_start)
        .take(bounded_remove)
        .cloned()
        .collect();
    let tail: Vec<Value> = target
        .iter()
        .skip(bounded_start + bounded_remove)
        .cloned()
        .collect();
    target.truncate(bounded_start);
    target.extend(inserted);
    target.extend(tail);
    removed
}

impl SteeringHistory {
    /// Clear all replay state before rebuilding a history window.
    pub fn reset(&mut self) {
        self.next_turn.clear();
        self.next_step.clear();
        self.claimed_next_step.clear();
    }

    /// Apply one event and report whether it is a durable human steering message.
    pub fn apply(&mut self, event: &SessionEventLike) -> bool {
        if event.event_type == "agent/inbox/spliced" {
            self.apply_splice(&event.data);
            return false;
        }
        if event.event_type != "user/message" {
            return false;
        }
        let Some(id) = event.data.get("id").and_then(Value::as_str) else {
            return false;
        };
        if !self.claimed_next_step.remove(id) {
            return false;
        }
        event
            .data
            .get("source")
            .and_then(|source| source.get("kind"))
            .and_then(Value::as_str)
            == Some("user")
    }

    /// Replay one host-validated inbox splice.
    pub fn apply_splice(&mut self, data: &Value) {
        let target = data.get("target").and_then(Value::as_str);
        let start = usize_index(data.get("start")).unwrap_or(0);
        let remove =
            usize_index(data.get("removedCount").or_else(|| data.get("removeCount"))).unwrap_or(0);
        let inserted = identities(data.get("inserted"));
        let canceled = data.get("outcome").and_then(Value::as_str) == Some("canceled");
        for identity in &inserted {
            if let Some(id) = identity_id(identity) {
                self.claimed_next_step.remove(id);
            }
        }
        let target_vec = match target {
            Some("next-turn") | Some("nextTurn") => &mut self.next_turn,
            Some("next-step") | Some("nextStep") => &mut self.next_step,
            _ => return,
        };
        let next_step = matches!(target, Some("next-step") | Some("nextStep"));
        let removed = splice(target_vec, start, remove, inserted);
        if !next_step || canceled {
            return;
        }
        for identity in removed {
            if let Some(id) = identity_id(&identity) {
                self.claimed_next_step.insert(id.to_owned());
            }
        }
    }

    /// Fold a complete durable prefix and return ids of steering messages.
    pub fn from_events(events: &[SessionEventLike]) -> (Self, Vec<String>) {
        let mut history = Self::default();
        let mut steering = Vec::new();
        for event in events {
            if history.apply(event)
                && let Some(id) = event.data.get("id").and_then(Value::as_str)
            {
                steering.push(id.to_owned());
            }
        }
        (history, steering)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn human_message_claimed_from_next_step_is_steering() {
        let mut history = SteeringHistory::default();
        history.apply_splice(
            &json!({"target":"next-step","start":0,"removedCount":0,"inserted":[{"id":"m"}]}),
        );
        history
            .apply_splice(&json!({"target":"next-step","start":0,"removedCount":1,"inserted":[]}));
        assert!(history.apply(&SessionEventLike::new(
            "user/message",
            2,
            2,
            json!({"id":"m","source":{"kind":"user"}}),
        )));
        assert!(!history.apply(&SessionEventLike::new(
            "user/message",
            3,
            3,
            json!({"id":"m","source":{"kind":"user"}}),
        )));
    }

    #[test]
    fn canceled_next_step_removal_is_not_a_claim() {
        let mut history = SteeringHistory::default();
        history.apply_splice(
            &json!({"target":"next-step","start":0,"removedCount":0,"inserted":[{"id":"m"}]}),
        );
        history.apply_splice(&json!({"target":"next-step","start":0,"removedCount":1,"inserted":[],"outcome":"canceled"}));
        assert!(!history.apply(&SessionEventLike::new(
            "user/message",
            2,
            2,
            json!({"id":"m","source":{"kind":"user"}}),
        )));
    }
}
