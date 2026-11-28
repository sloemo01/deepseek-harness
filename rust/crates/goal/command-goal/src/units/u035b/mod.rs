//! Human-facing `/goal` command over the persisted same-session goal domain.
//!
//! Rust port of `packages/goal/command-goal/src/index.ts`. The command parses
//! only the grammar owned by `/goal` (arbitrary other input is an objective),
//! renders direct UI output without exposing compare-and-set internals, and
//! executes through the domain that owns persistence.
//!
//! Cross-lane facades: [`CommandGoalService`] narrows the goal domain
//! service (`dsh-goal-goal`); [`CommandGoalAgent`] narrows the agent; the
//! integration layer registers [`goal_command_handler`] as a command
//! definition.

/// Usage line rendered with parse and precondition failures.
pub const USAGE: &str = "Usage: /goal [<objective>|clear|edit <objective>|pause|resume]";

/// Cordis plugin identity.
pub const NAME: &str = "command-goal";

/// Parsed grammar owned by `/goal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalCommand {
    Show,
    Create { objective: String },
    Edit { objective: String },
    InvalidEdit,
    Pause,
    Resume,
    Clear,
}

/// Parse only the grammar owned by `/goal`; arbitrary other input is an
/// objective.
pub fn parse_goal_command(raw_input: &str) -> GoalCommand {
    let input = raw_input.trim();
    if input.is_empty() {
        return GoalCommand::Show;
    }
    let control = input.to_lowercase();
    if control == "clear" {
        return GoalCommand::Clear;
    }
    if control == "pause" {
        return GoalCommand::Pause;
    }
    if control == "resume" {
        return GoalCommand::Resume;
    }
    if control == "edit" {
        return GoalCommand::InvalidEdit;
    }
    if input.len() > 4
        && input[..4].eq_ignore_ascii_case("edit")
        && input.as_bytes()[4].is_ascii_whitespace()
    {
        return GoalCommand::Edit {
            objective: input[4..].trim().to_string(),
        };
    }
    GoalCommand::Create {
        objective: input.to_string(),
    }
}

/// Human label for one durable goal phase.
pub fn phase_label(phase: &str) -> &str {
    // Goal phases serialize lowercase already; this is the closed mapping.
    match phase {
        "active" => "active",
        "paused" => "paused",
        "blocked" => "blocked",
        "complete" => "complete",
        other => other,
    }
}

/// Narrow goal view mirrored from the domain service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandGoalView {
    pub id: String,
    pub revision: u64,
    pub phase: String,
    pub objective: String,
    pub rounds_started: u64,
    pub max_goal_rounds: u64,
    pub activation: String,
    pub blocked_reason: Option<(String, String)>,
}

/// Commands that are meaningful from one exact live state.
pub fn command_hint(goal: &CommandGoalView) -> &'static str {
    if goal.phase == "active" {
        return if goal.activation == "armed" {
            "/goal edit <objective>, /goal pause, /goal clear"
        } else {
            "/goal edit <objective>, /goal resume, /goal clear"
        };
    }
    match goal.phase.as_str() {
        "paused" | "blocked" => "/goal edit <objective>, /goal resume, /goal clear",
        "complete" => "/goal <objective>, /goal clear",
        _ => "",
    }
}

/// Render direct UI output without exposing compare-and-set internals.
pub fn render_goal(title: &str, goal: &CommandGoalView) -> CommandOutput {
    let blocker = match (&goal.phase as &str, &goal.blocked_reason) {
        ("blocked", Some((code, message))) => Some(format!("Blocker: {code}: {message}")),
        _ => None,
    };
    let mut lines = vec![
        title.to_string(),
        format!("Status: {}", phase_label(&goal.phase)),
    ];
    if let Some(blocker) = blocker {
        lines.push(blocker);
    }
    lines.extend([
        format!("Objective: {}", goal.objective),
        format!("Rounds: {}/{}", goal.rounds_started, goal.max_goal_rounds),
        format!("Activation: {}", goal.activation),
        String::new(),
        format!("Commands: {}", command_hint(goal)),
    ]);
    CommandOutput::Success {
        text: lines.join("\n"),
    }
}

/// Command output kinds mirrored from `dsh-commands`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutput {
    Success { text: String },
    Error { text: String },
}

/// Direct error for an operation that requires a current goal.
pub fn missing_goal(action: &str) -> CommandOutput {
    CommandOutput::Error {
        text: format!("No goal is currently set; /goal {action} requires one. {USAGE}"),
    }
}

/// Domain-service error surfaced from goal operations; the command runtime
/// distinguishes state-shape errors from corruption by code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandGoalFailure {
    pub code: String,
}

/// Narrow goal-domain facade used by the command.
pub trait CommandGoalService: Send + Sync {
    fn get(&self) -> Result<Option<CommandGoalView>, CommandGoalFailure>;
    fn create(&self, objective: &str) -> Result<CommandGoalView, CommandGoalFailure>;
    fn edit(
        &self,
        id: &str,
        revision: u64,
        objective: &str,
    ) -> Result<CommandGoalView, CommandGoalFailure>;
    fn pause(&self, id: &str, revision: u64) -> Result<CommandGoalView, CommandGoalFailure>;
    fn resume(&self, id: &str, revision: u64) -> Result<CommandGoalView, CommandGoalFailure>;
    fn clear(&self, id: &str, revision: u64) -> Result<(), CommandGoalFailure>;
}

/// Narrow agent facade for attachment submission.
pub trait CommandGoalAgent: Send + Sync {
    /// Submit the invocation's admitted composer attachments as one
    /// model-visible user message ahead of the goal's next round.
    fn submit_objective_attachments(&self);
}

/// Execute one parsed human command through the domain that owns persistence.
/// Attachments only accompany a goal objective; other commands reject them.
pub fn execute_goal_command(
    goals: &dyn CommandGoalService,
    agent: &dyn CommandGoalAgent,
    raw_input: &str,
    has_attachments: bool,
) -> Result<CommandOutput, CommandGoalFailure> {
    let command = parse_goal_command(raw_input);
    if has_attachments
        && !matches!(
            command,
            GoalCommand::Create { .. } | GoalCommand::Edit { .. }
        )
    {
        return Ok(CommandOutput::Error {
            text: "Attachments only accompany a goal objective: /goal <objective> or /goal edit <objective>."
                .to_string(),
        });
    }
    let outcome = (|| -> Result<CommandOutput, CommandGoalFailure> {
        let current = goals.get()?;
        match command {
            GoalCommand::Show => Ok(match current {
                None => CommandOutput::Success {
                    text: format!("No goal is currently set.\n{USAGE}"),
                },
                Some(goal) => render_goal("Goal", &goal),
            }),
            GoalCommand::InvalidEdit => Ok(CommandOutput::Error {
                text: format!("Goal editing requires a replacement objective.\n{USAGE}"),
            }),
            GoalCommand::Create { objective } => {
                if let Some(goal) = current.as_ref() {
                    if goal.phase != "complete" {
                        return Ok(CommandOutput::Error {
                            text: format!(
                                "A goal is already {}. Use /goal edit <objective> to change it or /goal clear before replacing it.",
                                phase_label(&goal.phase)
                            ),
                        });
                    }
                }
                let created = goals.create(&objective)?;
                agent.submit_objective_attachments();
                Ok(render_goal("Goal created", &created))
            }
            GoalCommand::Edit { objective } => {
                let Some(goal) = current else {
                    return Ok(missing_goal("edit"));
                };
                if goal.phase == "complete" {
                    let replaced = goals.create(&objective)?;
                    agent.submit_objective_attachments();
                    return Ok(render_goal("Goal created", &replaced));
                }
                let edited = goals.edit(&goal.id, goal.revision, &objective)?;
                agent.submit_objective_attachments();
                Ok(render_goal("Goal updated", &edited))
            }
            GoalCommand::Pause => {
                let Some(goal) = current else {
                    return Ok(missing_goal("pause"));
                };
                let paused = goals.pause(&goal.id, goal.revision)?;
                Ok(render_goal("Goal paused", &paused))
            }
            GoalCommand::Resume => {
                let Some(goal) = current else {
                    return Ok(missing_goal("resume"));
                };
                let resumed = goals.resume(&goal.id, goal.revision)?;
                Ok(render_goal("Goal resumed", &resumed))
            }
            GoalCommand::Clear => {
                let Some(goal) = current else {
                    return Ok(CommandOutput::Success {
                        text: "No goal to clear.".to_string(),
                    });
                };
                goals.clear(&goal.id, goal.revision)?;
                Ok(CommandOutput::Success {
                    text: "Goal cleared.".to_string(),
                })
            }
        }
    })();
    // Corrupt goal state is not a command-shape problem; every other domain
    // failure maps to the generic invalid-state error.
    match outcome {
        Err(failure) if failure.code != "GOAL_STATE_CORRUPT" => Ok(CommandOutput::Error {
            text: "The goal command is not valid for the current state. Run /goal to view available commands."
                .to_string(),
        }),
        other => other,
    }
}

/// Command definition registration payload for the integration layer.
pub fn goal_command_definition() -> (&'static str, &'static str, &'static str) {
    (
        "goal",
        "Set or view the goal for a long-running task",
        "[<objective>|clear|edit <objective>|pause|resume]",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn parses_owned_grammar() {
        assert_eq!(parse_goal_command(""), GoalCommand::Show);
        assert_eq!(parse_goal_command("clear"), GoalCommand::Clear);
        assert_eq!(parse_goal_command("PAUSE"), GoalCommand::Pause);
        assert_eq!(parse_goal_command("resume"), GoalCommand::Resume);
        assert_eq!(parse_goal_command("edit"), GoalCommand::InvalidEdit);
        assert_eq!(
            parse_goal_command("edit ship the thing"),
            GoalCommand::Edit {
                objective: "ship the thing".to_string()
            }
        );
        // Arbitrary input is an objective, including "editing" which does not match.
        assert_eq!(
            parse_goal_command("write the migration"),
            GoalCommand::Create {
                objective: "write the migration".to_string()
            }
        );
    }

    struct FakeGoals {
        current: Mutex<Option<CommandGoalView>>,
    }
    impl CommandGoalService for FakeGoals {
        fn get(&self) -> Result<Option<CommandGoalView>, CommandGoalFailure> {
            Ok(self.current.lock().expect("poisoned").clone())
        }
        fn create(&self, objective: &str) -> Result<CommandGoalView, CommandGoalFailure> {
            Ok(CommandGoalView {
                id: "goal-1".to_string(),
                revision: 1,
                phase: "active".to_string(),
                objective: objective.to_string(),
                rounds_started: 0,
                max_goal_rounds: 256,
                activation: "armed".to_string(),
                blocked_reason: None,
            })
        }
        fn edit(
            &self,
            _id: &str,
            _rev: u64,
            objective: &str,
        ) -> Result<CommandGoalView, CommandGoalFailure> {
            let mut view = self.create(objective)?;
            view.revision = 2;
            Ok(view)
        }
        fn pause(&self, _id: &str, _rev: u64) -> Result<CommandGoalView, CommandGoalFailure> {
            let mut view = self.create("x")?;
            view.phase = "paused".to_string();
            view.activation = "disarmed".to_string();
            Ok(view)
        }
        fn resume(&self, id: &str, rev: u64) -> Result<CommandGoalView, CommandGoalFailure> {
            self.pause(id, rev).map(|mut v| {
                v.phase = "active".to_string();
                v.activation = "armed".to_string();
                v
            })
        }
        fn clear(&self, _id: &str, _rev: u64) -> Result<(), CommandGoalFailure> {
            *self.current.lock().expect("poisoned") = None;
            Ok(())
        }
    }
    struct FakeAgent;
    impl CommandGoalAgent for FakeAgent {
        fn submit_objective_attachments(&self) {}
    }

    #[test]
    fn renders_created_goal_with_exact_shape() {
        let goals = FakeGoals {
            current: Mutex::new(None),
        };
        let output =
            execute_goal_command(&goals, &FakeAgent, "finish the port", false).expect("ok");
        let CommandOutput::Success { text } = output else {
            panic!("success expected")
        };
        let expected = "Goal created\nStatus: active\nObjective: finish the port\nRounds: 0/256\nActivation: armed\n\nCommands: /goal edit <objective>, /goal pause, /goal clear";
        assert_eq!(text, expected);
    }

    #[test]
    fn rejects_attachments_on_non_objective_commands() {
        let goals = FakeGoals {
            current: Mutex::new(None),
        };
        let output = execute_goal_command(&goals, &FakeAgent, "pause", true).expect("ok");
        assert!(matches!(output, CommandOutput::Error { .. }));
    }
}
