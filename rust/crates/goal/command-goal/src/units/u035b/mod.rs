//! Human-facing `/goal` command over the persisted same-session goal domain.
//!
//! Ported from `packages/goal/command-goal/src/index.ts`. The parse grammar,
//! rendering copy, error conversion, and attachment submission ordering mirror
//! the TypeScript oracle exactly. The cordis service seams (`commands` registry,
//! `goals` domain, agent `followup`) are modeled as explicit traits/values so the
//! command logic stays platform-neutral; integration with the native command
//! runtime binds them at the registry boundary.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

/// Loader-facing plugin export name (`export const name`).
pub const PLUGIN_NAME: &str = "command-goal";

/// Loader-facing injected services (`export const inject`).
pub const PLUGIN_INJECT: [&str; 2] = ["commands", "goals"];

/// Exact usage line shared by every command-shape error.
pub const USAGE: &str = "Usage: /goal [<objective>|clear|edit <objective>|pause|resume]";

/// Branded command definition id used at registration.
pub const COMMAND_DEFINITION_ID: &str = "@deepseek-ai/dsh-command-goal";

/// Registered slash-command name.
pub const COMMAND_NAME: &str = "goal";

/// Registered human-facing description.
pub const COMMAND_DESCRIPTION: &str = "Set or view the goal for a long-running task";

/// Registered input hint.
pub const COMMAND_INPUT_HINT: &str = "[<objective>|clear|edit <objective>|pause|resume]";

/// `GoalError` code for corrupt durable goal state; unlike every other domain
/// rejection this one is rethrown instead of becoming a command result.
pub const GOAL_STATE_CORRUPT: &str = "GOAL_STATE_CORRUPT";

/// Fixed trailing text block of the objective-attachment followup message.
pub const OBJECTIVE_ATTACHMENTS_TEXT: &str = "Reference attachments for the goal objective.";

/// Registration metadata exactly as `apply()` passes it to `ctx.commands.register`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandRegistration {
    pub definition_id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub input_hint: &'static str,
    pub attachments: bool,
}

/// The one registration this plugin contributes.
pub const REGISTRATION: CommandRegistration = CommandRegistration {
    definition_id: COMMAND_DEFINITION_ID,
    name: COMMAND_NAME,
    description: COMMAND_DESCRIPTION,
    input_hint: COMMAND_INPUT_HINT,
    attachments: true,
};

/// Durable goal phases owned by the goal domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum GoalPhase {
    Active,
    Paused,
    Blocked,
    Complete,
}

/// Whether the goal round driver is armed for the current goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum GoalActivation {
    Armed,
    Disarmed,
}

impl GoalActivation {
    /// Exact lowercase label rendered after `Activation: `.
    pub fn label(self) -> &'static str {
        match self {
            Self::Armed => "armed",
            Self::Disarmed => "disarmed",
        }
    }
}

/// Structured reason one blocked goal carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct BlockedReason {
    pub code: String,
    pub message: String,
}

/// Read model of the current goal exactly as the domain projects it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalView {
    pub id: String,
    pub revision: u64,
    pub objective: String,
    pub phase: GoalPhase,
    pub activation: GoalActivation,
    pub rounds_started: u64,
    pub max_goal_rounds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<BlockedReason>,
}

/// Exact compare-and-set ref for one domain mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GoalRef {
    pub id: String,
    pub revision: u64,
}

/// Exact current compare-and-set ref.
pub fn goal_ref(goal: &GoalView) -> GoalRef {
    GoalRef {
        id: goal.id.clone(),
        revision: goal.revision,
    }
}

/// Typed domain failure mirroring `GoalError` from `@deepseek-ai/dsh-goal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalError {
    pub message: String,
    pub code: String,
}

impl GoalError {
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
        }
    }

    pub fn corrupt(message: impl Into<String>) -> Self {
        Self::new(message, GOAL_STATE_CORRUPT)
    }
}

impl std::fmt::Display for GoalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for GoalError {}

/// The goal-domain seam the command drives. One instance is bound to one agent;
/// the native goal service adapter implements this against its durable store.
///
/// Every method may fail with a typed [`GoalError`]. The command converts all
/// expected rejections into command errors and rethrows `GOAL_STATE_CORRUPT`.
pub trait GoalDomain {
    fn get(&mut self) -> Result<Option<GoalView>, GoalError>;
    fn create(&mut self, objective: &str) -> Result<GoalView, GoalError>;
    fn edit(&mut self, reference: &GoalRef, objective: &str) -> Result<GoalView, GoalError>;
    fn pause(&mut self, reference: &GoalRef) -> Result<GoalView, GoalError>;
    fn resume(&mut self, reference: &GoalRef) -> Result<GoalView, GoalError>;
    fn clear(&mut self, reference: &GoalRef) -> Result<(), GoalError>;
}

/// Human command result kind, mirroring `CommandResult['kind']`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum CommandResultKind {
    Success,
    Error,
}

/// Direct UI output of one executed command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CommandResult {
    pub kind: CommandResultKind,
    pub text: String,
}

impl CommandResult {
    pub fn success(text: impl Into<String>) -> Self {
        Self {
            kind: CommandResultKind::Success,
            text: text.into(),
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            kind: CommandResultKind::Error,
            text: text.into(),
        }
    }
}

/// One admitted composer attachment. The blocks are opaque model-visible content
/// owned by the llm vocabulary; the command copies them verbatim into the
/// objective followup message. Kept as exact wire-shape JSON until the native
/// command runtime integrates the canonical `ContentBlock` type.
pub type AttachmentBlock = Value;

/// Invocation facts the command runtime passes to the handler.
#[derive(Debug, Clone, Default)]
pub struct CommandInvocation {
    /// Verbatim text after the command name (`parseCommand`'s split).
    pub raw_input: String,
    /// Admitted composer attachments as model-visible content blocks.
    pub attachments: Vec<AttachmentBlock>,
}

impl CommandInvocation {
    pub fn new(raw_input: impl Into<String>) -> Self {
        Self {
            raw_input: raw_input.into(),
            attachments: Vec::new(),
        }
    }

    pub fn with_attachments(mut self, attachments: Vec<AttachmentBlock>) -> Self {
        self.attachments = attachments;
        self
    }
}

/// The user followup message submitted ahead of the goal's next round:
/// the admitted attachments followed by one fixed text block, sourced as `user`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ObjectiveFollowup {
    pub content: Vec<Value>,
    pub source: ObjectiveFollowupSource,
}

/// Message source discriminator; the objective followup is always user-sourced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum ObjectiveFollowupSource {
    User,
}

/// Parsed grammar owned by `/goal`; arbitrary other input is an objective.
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

/// Case-insensitive exact match against one ASCII control word.
fn is_control(input: &str, word: &str) -> bool {
    input.eq_ignore_ascii_case(word)
}

/// Match the oracle regex `/^edit(?=\s)/iu`: the first four characters fold to
/// ASCII `edit` and a whitespace character follows. Returns the untrimmed rest.
fn edit_rest(input: &str) -> Option<&str> {
    let mut chars = input.char_indices();
    let mut folded = String::new();
    for _ in 0..4 {
        match chars.next() {
            Some((_, c)) => folded.push(c.to_ascii_lowercase()),
            None => return None,
        }
    }
    if folded != "edit" {
        return None;
    }
    match chars.next() {
        Some((_, c)) if c.is_whitespace() => {
            // The first four characters are ASCII, so the rest starts at byte 4.
            Some(&input[4..])
        }
        _ => None,
    }
}

/// Parse only the grammar owned by `/goal`; arbitrary other input is an objective.
///
/// `raw_input` is the verbatim text after the command name, exactly as the
/// command runtime's `parseCommand` split provides it.
pub fn parse_goal_command(raw_input: &str) -> GoalCommand {
    let input = raw_input.trim();
    if input.is_empty() {
        return GoalCommand::Show;
    }
    if is_control(input, "clear") {
        return GoalCommand::Clear;
    }
    if is_control(input, "pause") {
        return GoalCommand::Pause;
    }
    if is_control(input, "resume") {
        return GoalCommand::Resume;
    }
    if is_control(input, "edit") {
        return GoalCommand::InvalidEdit;
    }
    if let Some(rest) = edit_rest(input) {
        return GoalCommand::Edit {
            objective: rest.trim().to_owned(),
        };
    }
    GoalCommand::Create {
        objective: input.to_owned(),
    }
}

/// Human label for one durable goal phase.
pub fn phase_label(phase: GoalPhase) -> &'static str {
    match phase {
        GoalPhase::Active => "active",
        GoalPhase::Paused => "paused",
        GoalPhase::Blocked => "blocked",
        GoalPhase::Complete => "complete",
    }
}

/// Commands that are meaningful from one exact live state.
pub fn command_hint(goal: &GoalView) -> &'static str {
    if goal.phase == GoalPhase::Active {
        return match goal.activation {
            GoalActivation::Armed => "/goal edit <objective>, /goal pause, /goal clear",
            GoalActivation::Disarmed => "/goal edit <objective>, /goal resume, /goal clear",
        };
    }
    match goal.phase {
        GoalPhase::Paused | GoalPhase::Blocked => {
            "/goal edit <objective>, /goal resume, /goal clear"
        }
        GoalPhase::Complete => "/goal <objective>, /goal clear",
        GoalPhase::Active => unreachable!("the active phase is handled above"),
    }
}

/// Render direct UI output without exposing compare-and-set internals.
///
/// Panics when a blocked goal is missing its reason, mirroring the oracle's
/// `TypeError`: durable replay guarantees every blocked goal carries one.
pub fn render_goal(title: &str, goal: &GoalView) -> CommandResult {
    let reason = if goal.phase == GoalPhase::Blocked {
        Some(
            goal.blocked_reason
                .as_ref()
                .expect("blocked goal is missing its reason"),
        )
    } else {
        None
    };
    let mut lines = vec![
        title.to_owned(),
        format!("Status: {}", phase_label(goal.phase)),
    ];
    if let Some(reason) = reason {
        lines.push(format!("Blocker: {}: {}", reason.code, reason.message));
    }
    lines.push(format!("Objective: {}", goal.objective));
    lines.push(format!(
        "Rounds: {}/{}",
        goal.rounds_started, goal.max_goal_rounds
    ));
    lines.push(format!("Activation: {}", goal.activation.label()));
    lines.push(String::new());
    lines.push(format!("Commands: {}", command_hint(goal)));
    CommandResult::success(lines.join("\n"))
}

/// Direct error for an operation that requires a current goal.
pub fn missing_goal(action: &str) -> CommandResult {
    CommandResult::error(format!(
        "No goal is currently set; /goal {action} requires one. {USAGE}"
    ))
}

/// Command result produced when the domain rejects the operation as invalid
/// for the current state (any typed `GoalError` except corruption).
pub const INVALID_STATE_TEXT: &str =
    "The goal command is not valid for the current state. Run /goal to view available commands.";

/// Command result produced when attachments accompany a non-objective sub-command.
pub const ATTACHMENTS_REQUIRE_OBJECTIVE_TEXT: &str =
    "Attachments only accompany a goal objective: /goal <objective> or /goal edit <objective>.";

/// Build the exact followup message for admitted objective attachments, or
/// `None` when the invocation carries none. The attachments precede a fixed
/// text block naming their role, so a later goal round reads them from ordinary
/// session history without the goal domain storing attachment state.
pub fn objective_followup(attachments: &[AttachmentBlock]) -> Option<ObjectiveFollowup> {
    if attachments.is_empty() {
        return None;
    }
    let mut content = attachments.to_vec();
    content.push(json!({ "type": "text", "text": OBJECTIVE_ATTACHMENTS_TEXT }));
    Some(ObjectiveFollowup {
        content,
        source: ObjectiveFollowupSource::User,
    })
}

/// Execute one parsed human command through the domain that owns persistence.
///
/// `followup` receives the user message carrying objective attachments; it is
/// the integration point for `agent.followup(createUserMessage(...))` in the
/// oracle. It is only invoked after a successful create/edit mutation, never
/// for refused or non-objective commands.
///
/// Returns `Err` only for failures the oracle rethrows: corrupt goal state
/// (`GOAL_STATE_CORRUPT`). Every other typed domain rejection becomes a direct
/// command error result.
pub fn execute_goal_command(
    domain: &mut dyn GoalDomain,
    invocation: &CommandInvocation,
    followup: &mut dyn FnMut(ObjectiveFollowup),
) -> Result<CommandResult, GoalError> {
    let command = parse_goal_command(&invocation.raw_input);
    if !invocation.attachments.is_empty()
        && !matches!(
            command,
            GoalCommand::Create { .. } | GoalCommand::Edit { .. }
        )
    {
        return Ok(CommandResult::error(ATTACHMENTS_REQUIRE_OBJECTIVE_TEXT));
    }

    /// Submit the invocation's admitted composer attachments as one
    /// model-visible user message ahead of the goal's next round.
    fn submit_objective_attachments(
        invocation: &CommandInvocation,
        followup: &mut dyn FnMut(ObjectiveFollowup),
    ) {
        if let Some(message) = objective_followup(&invocation.attachments) {
            followup(message);
        }
    }

    // The oracle wraps the whole dispatch in one try/catch: typed domain
    // rejections convert to a single invalid-state command error, while
    // corruption rethrows. `dispatch` below is that try body.
    fn dispatch(
        domain: &mut dyn GoalDomain,
        invocation: &CommandInvocation,
        command: &GoalCommand,
        followup: &mut dyn FnMut(ObjectiveFollowup),
    ) -> Result<CommandResult, GoalError> {
        let current = domain.get()?;
        match command {
            GoalCommand::Show => Ok(match current {
                None => CommandResult::success(format!("No goal is currently set.\n{USAGE}")),
                Some(goal) => render_goal("Goal", &goal),
            }),
            GoalCommand::InvalidEdit => Ok(CommandResult::error(format!(
                "Goal editing requires a replacement objective.\n{USAGE}"
            ))),
            GoalCommand::Create { objective } => {
                if let Some(current) = &current {
                    if current.phase != GoalPhase::Complete {
                        return Ok(CommandResult::error(format!(
                            "A goal is already {}. Use /goal edit <objective> to change it or /goal clear before replacing it.",
                            phase_label(current.phase)
                        )));
                    }
                }
                let created = domain.create(objective)?;
                submit_objective_attachments(invocation, followup);
                Ok(render_goal("Goal created", &created))
            }
            GoalCommand::Edit { objective } => {
                let Some(current) = current else {
                    return Ok(missing_goal("edit"));
                };
                if current.phase == GoalPhase::Complete {
                    let replaced = domain.create(objective)?;
                    submit_objective_attachments(invocation, followup);
                    return Ok(render_goal("Goal created", &replaced));
                }
                let edited = domain.edit(&goal_ref(&current), objective)?;
                submit_objective_attachments(invocation, followup);
                Ok(render_goal("Goal updated", &edited))
            }
            GoalCommand::Pause => {
                let Some(current) = current else {
                    return Ok(missing_goal("pause"));
                };
                let paused = domain.pause(&goal_ref(&current))?;
                Ok(render_goal("Goal paused", &paused))
            }
            GoalCommand::Resume => {
                let Some(current) = current else {
                    return Ok(missing_goal("resume"));
                };
                let resumed = domain.resume(&goal_ref(&current))?;
                Ok(render_goal("Goal resumed", &resumed))
            }
            GoalCommand::Clear => {
                let Some(current) = current else {
                    return Ok(CommandResult::success("No goal to clear."));
                };
                domain.clear(&goal_ref(&current))?;
                Ok(CommandResult::success("Goal cleared."))
            }
        }
    }

    match dispatch(domain, invocation, &command, followup) {
        Ok(result) => Ok(result),
        // Corrupt goal state is not a command-shape problem; the command
        // runtime reports its cause, so it propagates untouched.
        Err(error) if error.code == GOAL_STATE_CORRUPT => Err(error),
        Err(_) => Ok(CommandResult::error(INVALID_STATE_TEXT)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory exact-state goal domain mirroring the oracle's service
    /// semantics closely enough to exercise every command path.
    struct TestDomain {
        current: Option<GoalView>,
        next_id: u64,
        get_error: Option<GoalError>,
    }

    impl TestDomain {
        fn new() -> Self {
            Self {
                current: None,
                next_id: 0,
                get_error: None,
            }
        }

        fn mutate(&mut self, reference: &GoalRef, phase: GoalPhase) -> Result<GoalView, GoalError> {
            let goal = self.current.as_mut().expect("test goal exists");
            assert_eq!(goal.id, reference.id);
            assert_eq!(goal.revision, reference.revision);
            let legal = matches!(
                (goal.phase, phase),
                (GoalPhase::Active, GoalPhase::Paused)
                    | (GoalPhase::Paused, GoalPhase::Active)
                    | (GoalPhase::Blocked, GoalPhase::Active)
            );
            if !legal {
                return Err(GoalError::new(
                    "invalid transition",
                    "GOAL_INVALID_TRANSITION",
                ));
            }
            goal.phase = phase;
            goal.activation = match phase {
                GoalPhase::Active => GoalActivation::Armed,
                _ => GoalActivation::Disarmed,
            };
            goal.revision += 1;
            Ok(goal.clone())
        }
    }

    impl GoalDomain for TestDomain {
        fn get(&mut self) -> Result<Option<GoalView>, GoalError> {
            if let Some(error) = self.get_error.take() {
                return Err(error);
            }
            Ok(self.current.clone())
        }

        fn create(&mut self, objective: &str) -> Result<GoalView, GoalError> {
            self.next_id += 1;
            let goal = GoalView {
                id: format!("goal-{}", self.next_id),
                revision: 1,
                objective: objective.to_owned(),
                phase: GoalPhase::Active,
                activation: GoalActivation::Armed,
                rounds_started: 0,
                max_goal_rounds: 256,
                blocked_reason: None,
            };
            self.current = Some(goal.clone());
            Ok(goal)
        }

        fn edit(&mut self, reference: &GoalRef, objective: &str) -> Result<GoalView, GoalError> {
            let goal = self.current.as_mut().expect("test goal exists");
            assert_eq!(goal.id, reference.id);
            assert_eq!(goal.revision, reference.revision);
            goal.objective = objective.to_owned();
            goal.revision += 1;
            Ok(goal.clone())
        }

        fn pause(&mut self, reference: &GoalRef) -> Result<GoalView, GoalError> {
            self.mutate(reference, GoalPhase::Paused)
        }

        fn resume(&mut self, reference: &GoalRef) -> Result<GoalView, GoalError> {
            self.mutate(reference, GoalPhase::Active)
        }

        fn clear(&mut self, reference: &GoalRef) -> Result<(), GoalError> {
            let goal = self.current.as_ref().expect("test goal exists");
            assert_eq!(goal.id, reference.id);
            self.current = None;
            Ok(())
        }
    }

    fn run(domain: &mut TestDomain, suffix: &str) -> Result<CommandResult, GoalError> {
        let mut followups = Vec::new();
        let result =
            execute_goal_command(domain, &CommandInvocation::new(suffix), &mut |message| {
                followups.push(message)
            });
        assert!(followups.is_empty(), "no attachments means no followup");
        result
    }

    #[test]
    fn parses_exact_control_words_and_objectives() {
        assert_eq!(parse_goal_command(""), GoalCommand::Show);
        assert_eq!(parse_goal_command("  \n "), GoalCommand::Show);
        assert_eq!(parse_goal_command("clear"), GoalCommand::Clear);
        assert_eq!(parse_goal_command(" CLEAR "), GoalCommand::Clear);
        assert_eq!(parse_goal_command("pause"), GoalCommand::Pause);
        assert_eq!(parse_goal_command("RESUME"), GoalCommand::Resume);
        assert_eq!(parse_goal_command("edit"), GoalCommand::InvalidEdit);
        assert_eq!(parse_goal_command(" Edit\t"), GoalCommand::InvalidEdit);
        // Only exact control words are controls; longer text is an objective.
        assert_eq!(
            parse_goal_command(" pause everything only after verification"),
            GoalCommand::Create {
                objective: "pause everything only after verification".into()
            }
        );
        assert_eq!(
            parse_goal_command("clearly finish it"),
            GoalCommand::Create {
                objective: "clearly finish it".into()
            }
        );
        assert_eq!(
            parse_goal_command("EDIT\n  second  "),
            GoalCommand::Edit {
                objective: "second".into()
            }
        );
        assert_eq!(
            parse_goal_command("edit\ttabbed"),
            GoalCommand::Edit {
                objective: "tabbed".into()
            }
        );
        // `edit` without following whitespace is an ordinary objective.
        assert_eq!(
            parse_goal_command("editorial review"),
            GoalCommand::Create {
                objective: "editorial review".into()
            }
        );
    }

    #[test]
    fn shows_empty_status_without_a_goal() {
        let mut domain = TestDomain::new();
        let result = run(&mut domain, "").unwrap();
        assert_eq!(
            result,
            CommandResult::success(format!("No goal is currently set.\n{USAGE}"))
        );
    }

    #[test]
    fn creates_trimmed_objective_and_refuses_silent_replacement() {
        let mut domain = TestDomain::new();
        let created = run(&mut domain, "\n  finish the release  ").unwrap();
        assert_eq!(created.kind, CommandResultKind::Success);
        assert!(created.text.starts_with("Goal created\nStatus: active\n"));
        assert!(created.text.contains("Objective: finish the release"));
        assert!(created.text.contains("Rounds: 0/256"));
        assert!(created.text.contains("Activation: armed"));
        assert!(
            created
                .text
                .contains("Commands: /goal edit <objective>, /goal pause, /goal clear")
        );

        let replaced = run(&mut domain, " replacement").unwrap();
        assert_eq!(
            replaced,
            CommandResult::error(
                "A goal is already active. Use /goal edit <objective> to change it or /goal clear before replacing it."
            )
        );
    }

    #[test]
    fn edits_inline_and_requires_an_objective() {
        let mut empty = TestDomain::new();
        let invalid = run(&mut empty, " edit").unwrap();
        assert_eq!(invalid.kind, CommandResultKind::Error);
        assert!(invalid.text.contains("requires a replacement objective"));
        assert!(invalid.text.ends_with(USAGE));
        let missing = run(&mut empty, " edit replacement").unwrap();
        assert_eq!(missing.kind, CommandResultKind::Error);
        assert!(missing.text.contains("/goal edit requires one"));

        let mut domain = TestDomain::new();
        run(&mut domain, " first").unwrap();
        let first_id = domain.current.as_ref().unwrap().id.clone();
        let updated = run(&mut domain, " EDIT\n  second  ").unwrap();
        assert!(updated.text.starts_with("Goal updated"));
        let goal = domain.current.as_ref().unwrap();
        assert_eq!(goal.id, first_id);
        assert_eq!(goal.objective, "second");
        assert_eq!(goal.revision, 2);
    }

    #[test]
    fn edit_on_complete_goal_creates_a_fresh_goal() {
        let mut domain = TestDomain::new();
        run(&mut domain, " first").unwrap();
        let first_id = domain.current.as_ref().unwrap().id.clone();
        domain.current.as_mut().unwrap().phase = GoalPhase::Complete;
        let replaced = run(&mut domain, " edit third").unwrap();
        assert!(replaced.text.starts_with("Goal created"));
        let goal = domain.current.as_ref().unwrap();
        assert_ne!(goal.id, first_id);
        assert_eq!(goal.objective, "third");
        assert_eq!(goal.revision, 1);
    }

    #[test]
    fn missing_state_results_for_pause_resume_and_clear() {
        let mut domain = TestDomain::new();
        let pause = run(&mut domain, " pause").unwrap();
        assert!(pause.text.contains("/goal pause requires one"));
        let resume = run(&mut domain, " resume").unwrap();
        assert!(resume.text.contains("/goal resume requires one"));
        assert_eq!(
            run(&mut domain, " clear").unwrap(),
            CommandResult::success("No goal to clear.")
        );
    }

    #[test]
    fn pauses_resumes_clears_and_converts_domain_rejections() {
        let mut domain = TestDomain::new();
        run(&mut domain, " work").unwrap();
        // Resuming an already-active goal is an illegal transition: converted.
        let redundant = run(&mut domain, " RESUME").unwrap();
        assert_eq!(redundant, CommandResult::error(INVALID_STATE_TEXT));

        let paused = run(&mut domain, " PAUSE").unwrap();
        assert!(paused.text.starts_with("Goal paused"));
        assert!(paused.text.contains("Status: paused"));
        assert!(paused.text.contains("Activation: disarmed"));
        assert!(
            paused
                .text
                .contains("Commands: /goal edit <objective>, /goal resume, /goal clear")
        );

        let resumed = run(&mut domain, " resume").unwrap();
        assert!(resumed.text.starts_with("Goal resumed"));
        assert!(resumed.text.contains("Status: active"));
        assert!(resumed.text.contains("Activation: armed"));

        assert_eq!(
            run(&mut domain, " clear").unwrap(),
            CommandResult::success("Goal cleared.")
        );
        assert!(domain.current.is_none());
    }

    #[test]
    fn renders_blocked_and_complete_phases() {
        let mut domain = TestDomain::new();
        run(&mut domain, " state matrix").unwrap();
        run(&mut domain, " pause").unwrap();
        {
            let goal = domain.current.as_mut().unwrap();
            goal.phase = GoalPhase::Blocked;
            goal.blocked_reason = Some(BlockedReason {
                code: "upstream-unavailable".into(),
                message: "Provider unavailable".into(),
            });
        }
        let blocked = run(&mut domain, "").unwrap();
        assert!(blocked.text.contains("Status: blocked"));
        assert!(
            blocked
                .text
                .contains("Blocker: upstream-unavailable: Provider unavailable")
        );

        {
            let goal = domain.current.as_mut().unwrap();
            goal.phase = GoalPhase::Complete;
            goal.blocked_reason = None;
        }
        let complete = run(&mut domain, "").unwrap();
        assert!(complete.text.contains("Status: complete"));
        assert!(
            complete
                .text
                .contains("Commands: /goal <objective>, /goal clear")
        );
    }

    #[test]
    fn create_replacement_after_completion_is_allowed() {
        let mut domain = TestDomain::new();
        run(&mut domain, " finished work").unwrap();
        domain.current.as_mut().unwrap().phase = GoalPhase::Complete;
        let created = run(&mut domain, " new work").unwrap();
        assert_eq!(created.kind, CommandResultKind::Success);
        assert!(created.text.starts_with("Goal created"));
    }

    #[test]
    fn corrupt_state_is_rethrown_not_converted() {
        let mut domain = TestDomain::new();
        domain.get_error = Some(GoalError::corrupt(
            "goal replay failed at session event 3: invalid goal stream",
        ));
        let error = run(&mut domain, "").unwrap_err();
        assert_eq!(error.code, GOAL_STATE_CORRUPT);
    }

    #[test]
    #[should_panic(expected = "blocked goal is missing its reason")]
    fn blocked_goal_without_reason_is_a_type_error() {
        let goal = GoalView {
            id: "g".into(),
            revision: 1,
            objective: "x".into(),
            phase: GoalPhase::Blocked,
            activation: GoalActivation::Disarmed,
            rounds_started: 0,
            max_goal_rounds: 256,
            blocked_reason: None,
        };
        render_goal("Goal", &goal);
    }

    fn attachments() -> Vec<AttachmentBlock> {
        vec![
            json!({ "type": "image", "mediaType": "image/png", "data": "AAAA", "name": "ref.png" }),
            json!({ "type": "file", "receiptId": "receipt-notes" }),
        ]
    }

    fn run_with_attachments(
        domain: &mut TestDomain,
        suffix: &str,
        attachments: Vec<AttachmentBlock>,
    ) -> (Result<CommandResult, GoalError>, Vec<ObjectiveFollowup>) {
        let mut followups = Vec::new();
        let invocation = CommandInvocation::new(suffix).with_attachments(attachments);
        let result =
            execute_goal_command(domain, &invocation, &mut |message| followups.push(message));
        (result, followups)
    }

    #[test]
    fn submits_one_user_followup_with_attachments_before_text() {
        let mut domain = TestDomain::new();
        let (result, followups) =
            run_with_attachments(&mut domain, " rebuild the cathedral", attachments());
        assert_eq!(result.unwrap().kind, CommandResultKind::Success);
        assert_eq!(followups.len(), 1);
        let message = &followups[0];
        assert_eq!(message.source, ObjectiveFollowupSource::User);
        assert_eq!(message.content.len(), 3);
        assert_eq!(message.content[0]["type"], json!("image"));
        assert_eq!(message.content[1]["type"], json!("file"));
        assert_eq!(
            message.content[2],
            json!({ "type": "text", "text": OBJECTIVE_ATTACHMENTS_TEXT })
        );
    }

    #[test]
    fn accompanies_edit_and_post_complete_recreate() {
        let mut domain = TestDomain::new();
        run(&mut domain, " initial objective").unwrap();
        let (result, followups) =
            run_with_attachments(&mut domain, " edit refined objective", attachments());
        assert_eq!(result.unwrap().kind, CommandResultKind::Success);
        assert_eq!(followups.len(), 1);

        domain.current.as_mut().unwrap().phase = GoalPhase::Complete;
        let (result, followups) =
            run_with_attachments(&mut domain, " edit replacement", attachments());
        assert!(result.unwrap().text.starts_with("Goal created"));
        assert_eq!(followups.len(), 1);
    }

    #[test]
    fn rejects_attachments_on_non_objective_subcommands() {
        let mut domain = TestDomain::new();
        run(&mut domain, " active objective").unwrap();
        for suffix in [" pause", "", " clear", " edit"] {
            let (result, followups) = run_with_attachments(&mut domain, suffix, attachments());
            assert_eq!(
                result.unwrap(),
                CommandResult::error(ATTACHMENTS_REQUIRE_OBJECTIVE_TEXT),
                "suffix {suffix:?}"
            );
            assert!(followups.is_empty());
        }
        // The domain is untouched.
        assert_eq!(domain.current.as_ref().unwrap().phase, GoalPhase::Active);
    }

    #[test]
    fn does_not_submit_attachments_when_creation_is_refused() {
        let mut domain = TestDomain::new();
        run(&mut domain, " existing objective").unwrap();
        let (result, followups) =
            run_with_attachments(&mut domain, " replacement objective", attachments());
        assert_eq!(result.unwrap().kind, CommandResultKind::Error);
        assert!(followups.is_empty());
    }

    #[test]
    fn registration_metadata_matches_the_oracle() {
        assert_eq!(PLUGIN_NAME, "command-goal");
        assert_eq!(PLUGIN_INJECT, ["commands", "goals"]);
        assert_eq!(
            REGISTRATION,
            CommandRegistration {
                definition_id: "@deepseek-ai/dsh-command-goal",
                name: "goal",
                description: "Set or view the goal for a long-running task",
                input_hint: "[<objective>|clear|edit <objective>|pause|resume]",
                attachments: true,
            }
        );
    }
}
