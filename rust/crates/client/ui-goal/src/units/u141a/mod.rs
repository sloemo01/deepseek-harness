//! Goal activation, command projection, references, and composer strip state.

pub mod activation;
pub mod assembly;
pub mod command_input;
pub mod copy;
pub mod reference;
pub mod slots;
pub mod verbs;
mod view;

pub use activation::{
    ActivationHost, ActivationRead, ActivationSnapshot, GoalActivationSource, LiveActivation,
    create_goal_activation_source, same_snapshot,
};
pub use command_input::{
    CommandRun, GoalCommandInputData, GoalCommandInputState, GoalCommandViewNode, NodeLocation,
    build_view_node, goal_command_text, match_goal_command, start_command_input,
    update_command_input,
};
pub use reference::{CommandMatch, CommandRange, GoalCommandReference, match_command_reference};
pub use slots::{
    GoalActionResult, GoalActivationInjected, GoalActivationSnapshot, GoalBarActions,
    GoalBarInjected, GoalBarModel, SlotSnapshot, goal_dock_model,
};
pub use verbs::{ActionOutcome, GoalActions, GoalMutationHost, RemoteError};
pub use view::GoalStrip;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Compare-and-set identity for one exact goal revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct GoalRef {
    pub id: String,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum Phase {
    Active,
    Paused,
    Blocked,
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum Activation {
    Armed,
    Disarmed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalBlockReason {
    pub code: String,
    pub message: String,
}

/// Full durable state written by every non-clear goal mutation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalSnapshot {
    pub id: String,
    pub revision: u64,
    pub objective: String,
    pub phase: Phase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<GoalBlockReason>,
    pub max_goal_rounds: u64,
}

pub type Goal = GoalSnapshot;

/// Live goal read: durable state plus process-local activation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalView {
    #[serde(flatten)]
    pub snapshot: GoalSnapshot,
    pub rounds_started: u64,
    pub created_at: i64,
    pub updated_at: i64,
    pub activation: Activation,
}

/// Current durable goal projection. Activation is deliberately absent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalProjection {
    pub goal: GoalSnapshot,
    pub rounds_started: u64,
    pub created_at: i64,
    pub updated_at: i64,
}

pub fn active_ref(projection: Option<&GoalProjection>) -> Option<GoalRef> {
    let goal = &projection?.goal;
    (goal.phase == Phase::Active).then(|| GoalRef {
        id: goal.id.clone(),
        revision: goal.revision,
    })
}

/// Strip label for an active goal using its process-local activation.
pub fn active_label_key(activation: Option<Activation>) -> &'static str {
    if activation == Some(Activation::Disarmed) {
        "phase.active.disarmed"
    } else {
        "phase.active"
    }
}

/// Strip label key per visible phase; complete goals render nothing.
pub fn phase_label_key(phase: Phase, activation: Option<Activation>) -> Option<&'static str> {
    match phase {
        Phase::Active => Some(active_label_key(activation)),
        Phase::Paused => Some("phase.paused"),
        Phase::Blocked => Some("phase.blocked"),
        Phase::Complete => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verb {
    Edit(String),
    Pause,
    Resume,
    Clear,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub reference: GoalRef,
    pub verb: Verb,
}

/// Local interaction state of GoalBar. Successful mutations still arrive through
/// the durable projection; only the committed clear is hidden locally until then.
pub struct Strip {
    pub draft: Option<String>,
    pub error: Option<String>,
    goal_id: Option<String>,
    cleared: Option<String>,
    pending: bool,
}

impl Strip {
    pub fn new() -> Self {
        Self {
            draft: None,
            error: None,
            goal_id: None,
            cleared: None,
            pending: false,
        }
    }

    pub fn pending(&self) -> bool {
        self.pending
    }

    /// A goal identity change invalidates edit state, just like GoalBar's
    /// identity effect; it deliberately does not cancel an in-flight action.
    pub fn sync(&mut self, goal: Option<&Goal>) {
        let id = goal.map(|goal| goal.id.as_str());
        if self.goal_id.as_deref() == id {
            return;
        }
        self.goal_id = id.map(str::to_owned);
        self.draft = None;
        self.error = None;
        self.cleared = None;
    }

    pub fn visible(&self, goal: &Goal) -> bool {
        goal.phase != Phase::Complete && self.cleared.as_deref() != Some(goal.id.as_str())
    }

    pub fn toggle(goal: &Goal, activation: Option<Activation>) -> Option<Verb> {
        match goal.phase {
            Phase::Paused | Phase::Blocked => Some(Verb::Resume),
            Phase::Complete => None,
            Phase::Active => match activation? {
                Activation::Armed => Some(Verb::Pause),
                Activation::Disarmed => Some(Verb::Resume),
            },
        }
    }

    pub fn begin_edit(&mut self, goal: &Goal) -> bool {
        if self.pending || !self.visible(goal) {
            return false;
        }
        self.sync(Some(goal));
        self.draft = Some(goal.objective.clone());
        true
    }

    pub fn submit_edit(&mut self, goal: &Goal) -> Option<Command> {
        self.sync(Some(goal));
        let objective = self.draft.as_deref()?.trim();
        if objective.is_empty() {
            return None;
        }
        self.begin(goal, Verb::Edit(objective.to_owned()))
    }

    pub fn begin(&mut self, goal: &Goal, verb: Verb) -> Option<Command> {
        if self.pending || !self.visible(goal) {
            return None;
        }
        self.sync(Some(goal));
        self.error = None;
        self.pending = true;
        Some(Command {
            reference: GoalRef {
                id: goal.id.clone(),
                revision: goal.revision,
            },
            verb,
        })
    }

    /// Settle the one in-flight action. As in the React owner, a late outcome is
    /// not reinterpreted against whatever goal projection happens to be current.
    pub fn settle(&mut self, command: Command, outcome: Result<(), String>) {
        if !self.pending {
            return;
        }
        self.pending = false;
        match outcome {
            Ok(()) => match command.verb {
                Verb::Edit(_) => self.draft = None,
                Verb::Clear => self.cleared = Some(command.reference.id.clone()),
                _ => {}
            },
            Err(error) => self.error = Some(error),
        }
    }

    pub fn cancel_edit(&mut self) {
        self.draft = None;
    }
}

impl Default for Strip {
    fn default() -> Self {
        Self::new()
    }
}

/// Format the durable command line, removing only trailing parser whitespace.
pub fn command_text(name: &str, arguments: Option<&str>) -> Option<String> {
    (name == command_input::GOAL_COMMAND)
        .then(|| format!("/goal{}", arguments.unwrap_or_default().trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal() -> Goal {
        Goal {
            id: "goal-1".into(),
            revision: 3,
            phase: Phase::Active,
            objective: "Fix the app".into(),
            blocked_reason: None,
            max_goal_rounds: 8,
        }
    }

    #[test]
    fn toggle_matches_activation_only_at_the_same_revision_in_the_view() {
        let goal = goal();
        assert_eq!(Strip::toggle(&goal, None), None);
        assert_eq!(
            Strip::toggle(&goal, Some(Activation::Armed)),
            Some(Verb::Pause)
        );
        assert_eq!(
            Strip::toggle(&goal, Some(Activation::Disarmed)),
            Some(Verb::Resume)
        );
    }

    #[test]
    fn replacing_the_goal_drops_edit_state_but_not_action_pending() {
        let mut strip = Strip::new();
        let mut goal = goal();
        assert!(strip.begin_edit(&goal));
        strip.draft = Some("  Fix the editor   ".into());
        let command = strip.submit_edit(&goal).unwrap();
        assert_eq!(command.verb, Verb::Edit("Fix the editor".into()));
        assert!(strip.begin(&goal, Verb::Clear).is_none());
        goal.id = "goal-2".into();
        strip.sync(Some(&goal));
        assert!(strip.pending());
        assert!(strip.draft.is_none());
        strip.settle(command, Err("late failure".into()));
        assert_eq!(strip.error.as_deref(), Some("late failure"));
    }

    #[test]
    fn successful_clear_hides_only_the_committed_goal_identity() {
        let mut strip = Strip::new();
        let goal = goal();
        let command = strip.begin(&goal, Verb::Clear).unwrap();
        strip.settle(command, Ok(()));
        assert!(!strip.visible(&goal));
        let mut replacement = goal.clone();
        replacement.id = "goal-2".into();
        strip.sync(Some(&replacement));
        assert!(strip.visible(&replacement));

        let mut strip = Strip::new();
        let command = strip.begin(&goal, Verb::Clear).unwrap();
        strip.sync(Some(&replacement));
        strip.settle(command, Ok(()));
        assert!(strip.visible(&replacement));
    }

    #[test]
    fn command_text_trims_only_the_trailing_edge() {
        assert_eq!(
            command_text("goal", Some(" \nfirst\nsecond \n")).as_deref(),
            Some("/goal \nfirst\nsecond")
        );
        assert_eq!(command_text("goal", Some(" ")).as_deref(), Some("/goal"));
        assert_eq!(command_text("plan", Some(" x")), None);
    }
}
