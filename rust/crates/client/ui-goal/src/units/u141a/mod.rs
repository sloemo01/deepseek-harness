//! Goal activation and composer strip state.

pub mod copy;
mod view;
pub use view::GoalStrip;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoalRef {
    pub id: String,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Active,
    Paused,
    Blocked,
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    Armed,
    Disarmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Goal {
    pub reference: GoalRef,
    pub phase: Phase,
    pub objective: String,
    pub blocked_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Live {
    pub reference: GoalRef,
    pub activation: Option<Activation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read(u64);

#[derive(Default)]
pub struct Source {
    projected_active: Option<GoalRef>,
    live: Option<Live>,
    running: Option<bool>,
    epoch: u64,
    waiting: Option<Read>,
}

impl Source {
    pub fn projected(&mut self, goal: Option<&Goal>) -> Option<Read> {
        self.projected_active = goal
            .filter(|goal| goal.phase == Phase::Active)
            .map(|goal| goal.reference.clone());
        if self.projected_active.as_ref() != self.live.as_ref().map(|live| &live.reference) {
            self.live = self.projected_active.clone().map(|reference| Live {
                reference,
                activation: None,
            });
        }
        self.refresh()
    }

    pub fn running(&mut self, running: bool) -> Option<Read> {
        if self.running.replace(running) == Some(running) {
            return None;
        }
        self.refresh()
    }

    pub fn refresh(&mut self) -> Option<Read> {
        self.waiting = None;
        self.projected_active.as_ref()?;
        self.epoch += 1;
        let read = Read(self.epoch);
        self.waiting = Some(read);
        Some(read)
    }

    pub fn settle(&mut self, read: Read, result: Result<Option<Live>, ()>) -> bool {
        if self.waiting != Some(read) {
            return false;
        }
        self.waiting = None;
        if let Ok(Some(live)) = result {
            if self.live.as_ref() == Some(&live) {
                return false;
            }
            self.live = Some(live);
            return true;
        }
        false
    }

    pub fn activation_changed(&mut self, live: Option<Live>) -> bool {
        self.stop();
        if self.live == live {
            return false;
        }
        self.live = live;
        true
    }

    pub fn stop(&mut self) {
        self.waiting = None;
    }

    pub fn activation_for(&self, reference: &GoalRef) -> Option<Activation> {
        self.live
            .as_ref()
            .filter(|live| &live.reference == reference)?
            .activation
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verb {
    Edit(String),
    Pause,
    Resume,
    Clear,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub reference: GoalRef,
    pub verb: Verb,
}

pub struct Strip {
    pub draft: Option<String>,
    pub error: Option<String>,
    goal_id: Option<String>,
    cleared: bool,
    pending: Option<GoalRef>,
}

impl Strip {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn new() -> Self {
        Self {
            draft: None,
            error: None,
            goal_id: None,
            cleared: false,
            pending: None,
        }
    }

    pub fn sync(&mut self, goal: Option<&Goal>) {
        let id = goal.map(|goal| goal.reference.id.as_str());
        if self.goal_id.as_deref() == id {
            return;
        }
        self.goal_id = id.map(str::to_owned);
        self.draft = None;
        self.error = None;
        self.cleared = false;
    }

    pub fn visible(&self, goal: &Goal) -> bool {
        goal.phase != Phase::Complete
            && !(self.cleared && self.goal_id.as_deref() == Some(&goal.reference.id))
    }

    pub fn toggle(goal: &Goal, live: &Source) -> Option<Verb> {
        match goal.phase {
            Phase::Paused | Phase::Blocked => Some(Verb::Resume),
            Phase::Complete => None,
            Phase::Active => match live.activation_for(&goal.reference)? {
                Activation::Armed => Some(Verb::Pause),
                Activation::Disarmed => Some(Verb::Resume),
            },
        }
    }

    pub fn begin_edit(&mut self, goal: &Goal) -> bool {
        if self.pending.is_some() || !self.visible(goal) {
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
        if self.pending.is_some() || !self.visible(goal) {
            return None;
        }
        self.sync(Some(goal));
        self.error = None;
        self.pending = Some(goal.reference.clone());
        Some(Command {
            reference: goal.reference.clone(),
            verb,
        })
    }

    pub fn settle(&mut self, command: Command, outcome: Result<(), String>) {
        if self.pending.as_ref() != Some(&command.reference) {
            return;
        }
        self.pending = None;
        if self.goal_id.as_ref() != Some(&command.reference.id) {
            return;
        }
        match outcome {
            Ok(()) => match command.verb {
                Verb::Edit(_) => self.draft = None,
                Verb::Clear => self.cleared = true,
                _ => {}
            },
            Err(error) => self.error = Some(error),
        }
    }
}

impl Default for Strip {
    fn default() -> Self {
        Self::new()
    }
}

pub fn command_text(name: &str, arguments: Option<&str>) -> Option<String> {
    (name == "goal").then(|| format!("/goal{}", arguments.unwrap_or_default().trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal() -> Goal {
        Goal {
            reference: GoalRef {
                id: "goal-1".into(),
                revision: 3,
            },
            phase: Phase::Active,
            objective: "Fix the app".into(),
            blocked_reason: None,
        }
    }

    #[test]
    fn a_live_edge_supersedes_a_pending_read_and_matches_only_its_revision() {
        let mut source = Source::default();
        let goal = goal();
        let read = source.projected(Some(&goal)).unwrap();
        assert_eq!(Strip::toggle(&goal, &source), None);
        assert!(source.activation_changed(Some(Live {
            reference: goal.reference.clone(),
            activation: Some(Activation::Armed)
        })));
        assert!(!source.settle(read, Ok(None)));
        assert_eq!(Strip::toggle(&goal, &source), Some(Verb::Pause));
        let mut changed = goal;
        changed.reference.revision += 1;
        assert_eq!(Strip::toggle(&changed, &source), None);
    }

    #[test]
    fn replacing_the_goal_drops_its_draft_and_late_failures() {
        let mut strip = Strip::new();
        let mut goal = goal();
        assert!(strip.begin_edit(&goal));
        strip.draft = Some("  Fix the editor   ".into());
        let command = strip.submit_edit(&goal).unwrap();
        assert_eq!(command.verb, Verb::Edit("Fix the editor".into()));
        assert!(strip.begin(&goal, Verb::Clear).is_none());
        goal.reference.id = "goal-2".into();
        strip.sync(Some(&goal));
        strip.settle(command, Err("old goal".into()));
        assert!(strip.error.is_none());
        assert!(strip.draft.is_none());
    }
}
