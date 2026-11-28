//! Turn/Step location resolution, ported from the TypeScript
//! `ConversationLocationIndex` scan algorithm.
//!
//! The index scans events in ascending `seq` order tracking the open
//! Turn/Step coordinates. Boundary events (`turn/start`, `turn/end`,
//! `step/start`, `step/end`) carry explicit `data.turn`/`data.step`
//! coordinates; any event payload may also carry explicit coordinates, and a
//! payload `session: true` pins the event to Session scope. Locations resolve
//! exactly as the oracle resolves them, because keyed node projections (for
//! example workflow-run abandonment) depend on the precise Turn an event
//! belongs to and on how that Turn eventually ended.

use std::collections::HashMap;

use dsh_prelude::serde_json::Value;

use crate::event::CentralEvent;

/// Engine-owned placement of one matched event in the Session hierarchy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CentralLocation {
    /// Session-level event outside every Turn.
    Session,
    /// Event inside a Turn but outside every Step.
    Turn {
        /// Owning Turn number.
        turn: u64,
    },
    /// Event inside one Agent Step.
    Step {
        /// Owning Turn number.
        turn: u64,
        /// Owning Step number inside the Turn.
        step: u64,
    },
    /// Placement could not be resolved inside the loaded window.
    Unresolved,
}

impl CentralLocation {
    /// Owning Turn number, when the event sits inside a Turn.
    pub fn turn_number(&self) -> Option<u64> {
        match self {
            Self::Turn { turn } | Self::Step { turn, .. } => Some(*turn),
            Self::Session | Self::Unresolved => None,
        }
    }
}

/// Resolved lifecycle facts of one Turn inside the loaded window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnFacts {
    /// Whether `turn/start` for this Turn is present in the window.
    pub started: bool,
    /// Whether `turn/end` for this Turn is present in the window.
    pub ended: bool,
    /// The persisted `data.reason.kind` of the Turn end, when present.
    pub end_reason_kind: Option<EndReasonKind>,
}

impl TurnFacts {
    /// Oracle `TurnLocation.status`: closed after end, open after start,
    /// unknown when only interior events are loaded.
    pub fn status(&self) -> TurnStatus {
        if self.ended {
            TurnStatus::Closed
        } else if self.started {
            TurnStatus::Open
        } else {
            TurnStatus::Unknown
        }
    }
}

/// Oracle `TurnLocation.status` union.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnStatus {
    /// `turn/start` loaded, no `turn/end` yet.
    Open,
    /// `turn/end` loaded.
    Closed,
    /// Neither boundary loaded inside the window.
    Unknown,
}

/// Closed union of the `turn/end` `data.reason.kind` values the central
/// surfaces classify. Unrecognized or absent kinds map to `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReasonKind {
    /// The Turn was interrupted (crash, abort, or user stop).
    Interrupted,
    /// The Turn ended because the Session was forked.
    Forked,
    /// Every other reason kind, including a missing reason object.
    Other,
}

impl EndReasonKind {
    /// Classify one persisted reason-kind string.
    pub fn classify(kind: Option<&str>) -> Self {
        match kind {
            Some("interrupted") => Self::Interrupted,
            Some("forked") => Self::Forked,
            _ => Self::Other,
        }
    }
}

#[derive(Default)]
struct TurnDraft {
    started: bool,
    ended: bool,
    end_reason_kind: Option<EndReasonKind>,
}

/// Incremental location index over the loaded event window.
///
/// Events are applied in ascending sequence order. The index mirrors the
/// oracle's single-pass scan: explicit payload coordinates move the open
/// position, boundary events both move it and record Turn lifecycle facts.
#[derive(Default)]
pub struct LocationIndex {
    locations: HashMap<u64, CentralLocation>,
    turns: HashMap<u64, TurnDraft>,
    current_turn: Option<u64>,
    current_step: Option<u64>,
}

fn payload_coordinates(data: &Value) -> (bool, Option<u64>, Option<u64>) {
    let session = data.get("session").and_then(Value::as_bool) == Some(true);
    let turn = data.get("turn").and_then(Value::as_u64);
    let step = data.get("step").and_then(Value::as_u64);
    (session, turn, step)
}

impl LocationIndex {
    /// Fold one event into the index. Events must arrive in ascending `seq`
    /// order within one contiguous window, matching the oracle scan.
    pub fn apply(&mut self, event: &CentralEvent) {
        let data = &event.data;
        let (explicit_session, explicit_turn, explicit_step) = payload_coordinates(data);
        let type_name = event.type_name.as_str();

        if type_name == "turn/start" {
            self.current_turn = explicit_turn;
            self.current_step = None;
        }
        if type_name == "step/start" {
            self.current_turn = explicit_turn;
            self.current_step = explicit_step;
        }
        if !explicit_session && explicit_turn.is_some() {
            if self.current_turn != explicit_turn {
                self.current_step = None;
            }
            self.current_turn = explicit_turn;
            if explicit_step.is_some() {
                self.current_step = explicit_step;
            }
        }

        let turn = if explicit_session {
            None
        } else {
            explicit_turn.or(self.current_turn)
        };
        let step = if explicit_session || type_name == "turn/start" || type_name == "turn/end" {
            None
        } else {
            explicit_step.or(if turn == self.current_turn {
                self.current_step
            } else {
                None
            })
        };

        // Oracle `resolve`: absent Turn coordinates resolve to the Session
        // location, not to Unresolved; Unresolved is reserved for coordinates
        // whose Turn is outside the loaded timeline.
        let location = match (turn, step) {
            (None, _) => CentralLocation::Session,
            (Some(turn), None) => CentralLocation::Turn { turn },
            (Some(turn), Some(step)) => CentralLocation::Step { turn, step },
        };
        self.locations.insert(event.seq, location);

        if let Some(turn_number) = turn {
            self.turns.entry(turn_number).or_default();
        }

        match type_name {
            "turn/start" => {
                if let Some(turn_number) = explicit_turn {
                    self.turns.entry(turn_number).or_default().started = true;
                }
            }
            "turn/end" => {
                if let Some(turn_number) = explicit_turn {
                    let draft = self.turns.entry(turn_number).or_default();
                    draft.ended = true;
                    let kind = data
                        .get("reason")
                        .and_then(|reason| reason.get("kind"))
                        .and_then(Value::as_str);
                    draft.end_reason_kind = Some(EndReasonKind::classify(kind));
                }
            }
            "step/start" | "step/end" => {}
            _ => {}
        }

        if type_name == "step/end"
            && self.current_turn == explicit_turn
            && self.current_step == explicit_step
        {
            self.current_step = None;
        }
        if type_name == "turn/end" && self.current_turn == explicit_turn {
            self.current_turn = None;
            self.current_step = None;
        }
    }

    /// Resolved location of one event by sequence number. Events without
    /// coordinates resolve to the Session location, matching the oracle
    /// `locationOf` fallback.
    pub fn location_of(&self, seq: u64) -> CentralLocation {
        self.locations
            .get(&seq)
            .copied()
            .unwrap_or(CentralLocation::Session)
    }

    /// Lifecycle facts of one Turn, when any of its events are loaded.
    pub fn turn_facts(&self, turn: u64) -> Option<TurnFacts> {
        self.turns.get(&turn).map(|draft| TurnFacts {
            started: draft.started,
            ended: draft.ended,
            end_reason_kind: draft.end_reason_kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn ev(type_name: &str, seq: u64, data: Value) -> CentralEvent {
        CentralEvent::durable(type_name, seq, seq as i64, data)
    }

    #[test]
    fn events_inside_open_step_resolve_to_step_location() {
        let mut index = LocationIndex::default();
        index.apply(&ev("turn/start", 1, json!({ "turn": 1 })));
        index.apply(&ev("step/start", 2, json!({ "turn": 1, "step": 1 })));
        index.apply(&ev("tool-workflow/run-start", 3, json!({ "runId": "r1" })));
        assert_eq!(
            index.location_of(3),
            CentralLocation::Step { turn: 1, step: 1 }
        );
    }

    #[test]
    fn turn_end_records_reason_kind() {
        let mut index = LocationIndex::default();
        index.apply(&ev("turn/start", 1, json!({ "turn": 1 })));
        index.apply(&ev(
            "turn/end",
            2,
            json!({ "turn": 1, "reason": { "kind": "interrupted" } }),
        ));
        let facts = index.turn_facts(1).expect("turn facts");
        assert_eq!(facts.status(), TurnStatus::Closed);
        assert_eq!(facts.end_reason_kind, Some(EndReasonKind::Interrupted));
    }

    #[test]
    fn events_after_step_end_stay_in_turn() {
        let mut index = LocationIndex::default();
        index.apply(&ev("turn/start", 1, json!({ "turn": 1 })));
        index.apply(&ev("step/start", 2, json!({ "turn": 1, "step": 1 })));
        index.apply(&ev("step/end", 3, json!({ "turn": 1, "step": 1 })));
        index.apply(&ev("tool-workflow/run-end", 4, json!({ "runId": "r1" })));
        assert_eq!(index.location_of(4), CentralLocation::Turn { turn: 1 });
    }

    #[test]
    fn events_after_turn_end_resolve_to_session_level() {
        let mut index = LocationIndex::default();
        index.apply(&ev("turn/start", 1, json!({ "turn": 1 })));
        index.apply(&ev(
            "turn/end",
            2,
            json!({ "turn": 1, "reason": { "kind": "completed" } }),
        ));
        index.apply(&ev("session/end", 3, json!({})));
        assert_eq!(index.location_of(3), CentralLocation::Session);
    }
}
