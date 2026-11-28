//! Slot-facing data contracts and the pure GoalDock adapter.

use super::{
    ActionOutcome, Activation, ActivationSnapshot, Goal, GoalActions, GoalActivationSource,
    GoalProjection, GoalRef,
};

/// Framework projection values preserve the oracle's three states: loading
/// (`undefined`), no goal (`null`), and a ready projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotSnapshot<T> {
    Loading,
    Empty,
    Ready(T),
}

impl<T> SlotSnapshot<T> {
    pub fn as_ref(&self) -> SlotSnapshot<&T> {
        match self {
            Self::Loading => SlotSnapshot::Loading,
            Self::Empty => SlotSnapshot::Empty,
            Self::Ready(value) => SlotSnapshot::Ready(value),
        }
    }
}

/// Settled mutation result type carried by the injected action callbacks.
pub type GoalActionResult = ActionOutcome;

/// Oracle name for the process-local activation snapshot.
pub type GoalActivationSnapshot = ActivationSnapshot;

/// Oracle name for the four asynchronous mutation callbacks.
pub type GoalBarActions = GoalActions;

/// Registrant-private activation hook compartment.
#[derive(Clone)]
pub struct GoalActivationInjected {
    pub goal_activation: GoalActivationSource,
}

/// Complete inject face of the dock entry: mutation verbs plus the activation hook.
#[derive(Clone)]
pub struct GoalBarInjected {
    pub actions: GoalActions,
    pub hooks: GoalActivationInjected,
}

/// Pure input model of GoalBar after GoalDock overlays activation on the
/// durable projection. `Loading` and `Empty` both render no strip but remain
/// distinct at the slot boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalBarModel {
    pub goal: SlotSnapshot<Goal>,
    pub activation: Option<Activation>,
}

/// GoalDock behavior: unwrap the projected goal and expose activation only
/// when its id and revision match that exact goal.
pub fn goal_dock_model(
    projection: SlotSnapshot<GoalProjection>,
    activation: &ActivationSnapshot,
) -> GoalBarModel {
    let goal = match projection {
        SlotSnapshot::Loading => SlotSnapshot::Loading,
        SlotSnapshot::Empty => SlotSnapshot::Empty,
        SlotSnapshot::Ready(projection) => SlotSnapshot::Ready(projection.goal),
    };
    let selected = match goal.as_ref() {
        SlotSnapshot::Ready(goal) => activation.activation_for(&GoalRef {
            id: goal.id.clone(),
            revision: goal.revision,
        }),
        _ => None,
    };
    GoalBarModel {
        goal,
        activation: selected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u141a::Phase;

    fn projection(id: &str, revision: u64) -> GoalProjection {
        GoalProjection {
            goal: Goal {
                id: id.into(),
                revision,
                objective: "objective".into(),
                phase: Phase::Active,
                blocked_reason: None,
                max_goal_rounds: 8,
            },
            rounds_started: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn dock_preserves_loading_and_matches_activation_by_exact_revision() {
        let activation = ActivationSnapshot {
            id: Some("g".into()),
            revision: Some(1),
            activation: Some(Activation::Disarmed),
        };
        assert_eq!(
            goal_dock_model(SlotSnapshot::Loading, &activation).goal,
            SlotSnapshot::Loading
        );
        let ready = goal_dock_model(SlotSnapshot::Ready(projection("g", 1)), &activation);
        assert_eq!(ready.activation, Some(Activation::Disarmed));
        let stale = goal_dock_model(SlotSnapshot::Ready(projection("g", 2)), &activation);
        assert_eq!(stale.activation, None);
    }
}
