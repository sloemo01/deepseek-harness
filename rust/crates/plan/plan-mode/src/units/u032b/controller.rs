//! Plan-mode controller state machine and the conditional `exit_plan_mode` tool.
//!
//! Cross-lane APIs that are still generated placeholders in this workspace
//! (Session, Agent, commands, tools, user questions, and projection readers)
//! are represented by the narrow facades in this file. They preserve the
//! oracle's operation order and failure boundaries without inventing those
//! neighboring crates' public APIs.

use std::collections::HashMap;
use std::fmt;

use dsh_prelude::anyhow;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use super::error::{PlanModeError, PlanModeErrorCode};
use super::types::{
    PlanContentBlock, PlanMessageSource, PlanReviewAnswers, PlanSessionKey, PlanUnitState,
    PlanUserMessage,
};

/// The model-facing exit tool's name, admitted once the Session enters plan mode.
pub const EXIT_PLAN_MODE: &str = "exit_plan_mode";

/// The review question's id, echoed in the answer this tool reads.
pub const REVIEW_ID: &str = "plan-review";

/// The review question's approve option label.
pub const APPROVE_LABEL: &str = "Approve";

/// The review question's keep-planning option label.
pub const KEEP_PLANNING_LABEL: &str = "Keep planning";

/// Model-facing tool description, verbatim from the oracle.
pub const EXIT_DESCRIPTION: &str = "Use only in plan mode. Present your plan for the user's review and, on approval, leave plan mode. The user may approve (carry out the plan from your next step) or keep planning — their feedback comes back in the tool result; revise and present again.";

/// Command definition id used by the `/plan` contribution.
pub const PLAN_COMMAND_DEFINITION_ID: &str = "@deepseek-ai/dsh-plan-mode";
/// Command name.
pub const PLAN_COMMAND_NAME: &str = "plan";
/// Command description, verbatim.
pub const PLAN_COMMAND_DESCRIPTION: &str = "Enter or leave plan mode";
/// Command input hint, verbatim.
pub const PLAN_COMMAND_INPUT_HINT: &str = "[off|message]";

/// Static registration metadata of one system-prompt section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanPromptSectionSpec {
    pub name: &'static str,
    pub retirement: &'static str,
    pub order: i64,
    pub replacement: Option<&'static str>,
}

/// The two prompt-section registrations, with placements resolved through the
/// system-prompt owner's order table (`SECTION_ORDERS.PLAN_POLICY` and the
/// oracle's adjacent `+ 1` status placement).
pub fn prompt_section_specs() -> [PlanPromptSectionSpec; 2] {
    let plan_policy_order = dsh_core_system_prompt::units::u042a::render::section_order("PLAN_POLICY")
        .expect("PLAN_POLICY is an owner-table section order key");
    [
        PlanPromptSectionSpec {
            name: "plan:policy",
            retirement: "Plan mode is no longer available. Its instructions no longer apply.",
            order: plan_policy_order,
            replacement: None,
        },
        PlanPromptSectionSpec {
            name: "plan:status",
            retirement: "Plan mode is inactive.",
            order: plan_policy_order + 1,
            replacement: Some(""),
        },
    ]
}

/// Register the two dynamic plan-mode prompt sections with the production
/// system-prompt service, exactly as the oracle's `Service.init` does.
///
/// The providers are the controller's oracle-exact [`PlanModeController::policy_text`]
/// and [`PlanModeController::status_text`] composed with the host's per-assembly
/// session resolution (the oracle reads `context.agent?.session`; the Rust
/// assembly context gains agent identity with the session lane). Both
/// registrations are owned by `ctx`'s effect bag, so unloading the controller
/// retires the sections through the registry's ordinary disposal path.
pub fn register_prompt_sections(
    ctx: &dsh_cordis::Context,
    service: &dsh_core_system_prompt::units::u042a::SystemPrompt,
    scope: Option<dsh_core_scope::units::u041a::ScopeKey>,
    policy_text: std::sync::Arc<
        dyn Fn(
                &dsh_core_system_prompt::units::u042a::AssembleContext,
            ) -> Result<String, String>
            + Send
            + Sync,
    >,
    status_text: std::sync::Arc<
        dyn Fn(
                &dsh_core_system_prompt::units::u042a::AssembleContext,
            ) -> Result<String, String>
            + Send
            + Sync,
    >,
) -> anyhow::Result<()> {
    use dsh_core_system_prompt::units::u042a::{ContributionText, PromptSection};
    let [policy, status] = prompt_section_specs();
    service
        .section(
            ctx,
            scope,
            PromptSection {
                name: policy.name.to_owned(),
                order: policy.order,
                text: ContributionText::Dynamic(policy_text),
                interpolate: None,
                complete: None,
                replacement: policy.replacement.map(str::to_owned),
                retirement: Some(policy.retirement.to_owned()),
            },
        )
        .map_err(|error| dsh_prelude::anyhow::anyhow!("{error}"))?;
    service
        .section(
            ctx,
            scope,
            PromptSection {
                name: status.name.to_owned(),
                order: status.order,
                text: ContributionText::Dynamic(status_text),
                interpolate: None,
                complete: None,
                replacement: status.replacement.map(str::to_owned),
                retirement: Some(status.retirement.to_owned()),
            },
        )
        .map_err(|error| dsh_prelude::anyhow::anyhow!("{error}"))?;
    Ok(())
}

/// Command input registration metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanCommandInputSpec {
    pub hint: &'static str,
    pub attachments: bool,
}

/// Static `/plan` command registration metadata. Attachments are accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanCommandSpec {
    pub definition_id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub input: PlanCommandInputSpec,
}

pub const PLAN_COMMAND_SPEC: PlanCommandSpec = PlanCommandSpec {
    definition_id: PLAN_COMMAND_DEFINITION_ID,
    name: PLAN_COMMAND_NAME,
    description: PLAN_COMMAND_DESCRIPTION,
    input: PlanCommandInputSpec {
        hint: PLAN_COMMAND_INPUT_HINT,
        attachments: true,
    },
};

/// Deployment-owned plan guidance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanModeConfig {
    /// Guidance rendered as the `plan:policy` prompt section while plan mode is active.
    pub section: String,
}

/// Validate typed deployment-owned guidance.
pub fn resolve_config(config: &PlanModeConfig) -> Result<PlanModeConfig, String> {
    if trim_js_whitespace(&config.section).is_empty() {
        return Err("PlanModeConfig needs a non-empty `section`".to_owned());
    }
    Ok(config.clone())
}

/// Validate raw plugin configuration at the Loader boundary. Missing,
/// blank, non-string, or unknown fields fail at plugin load rather than being
/// ignored, with the oracle's exact diagnostics.
pub fn resolve_config_value(config: &Value) -> Result<PlanModeConfig, String> {
    let Some(object) = config.as_object() else {
        return Err("PlanModeConfig needs a string `section`".to_owned());
    };
    let section = match object.get("section") {
        Some(Value::String(section)) => section.clone(),
        _ => return Err("PlanModeConfig needs a string `section`".to_owned()),
    };
    if trim_js_whitespace(&section).is_empty() {
        return Err("PlanModeConfig needs a non-empty `section`".to_owned());
    }
    let unknown = object
        .keys()
        .filter(|key| key.as_str() != "section")
        .cloned()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(format!(
            "PlanModeConfig has unknown key(s) {} — config is {{ section }}",
            unknown.join(", ")
        ));
    }
    Ok(PlanModeConfig { section })
}

/// JavaScript `\s`/`String.trim` whitespace includes Unicode White_Space and
/// U+FEFF (ZWNBSP).
fn is_js_regex_whitespace(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

fn trim_js_whitespace(value: &str) -> &str {
    value.trim_matches(is_js_regex_whitespace)
}

/// The plan's first markdown heading (any level), or `None` when it has none.
pub fn first_heading(plan: &str) -> Option<String> {
    for line in plan.split('\n') {
        let hashes = line.chars().take_while(|ch| *ch == '#').count();
        if !(1..=6).contains(&hashes) {
            continue;
        }
        let rest = &line[hashes..];
        if !rest.chars().next().is_some_and(is_js_regex_whitespace) {
            continue;
        }
        let heading = trim_js_whitespace(rest);
        if !heading.is_empty() {
            return Some(heading.to_owned());
        }
        // `/^#{1,6}\s+(.+?)\s*$/` has a corner case on a whitespace-only
        // title: the greedy leading `\s+` backtracks exactly one whitespace
        // character into the lazy capture. Preserve that regex behavior rather
        // than treating the heading as absent.
        if let Some(last) = rest.chars().last()
            && is_js_regex_whitespace(last)
        {
            return Some(last.to_string());
        }
    }
    None
}

/// Whether tool arguments satisfy the exact markdown-heading gate.
pub fn valid_exit_plan_markdown(plan: &str) -> bool {
    let trimmed = trim_js_whitespace(plan);
    let Some(rest) = trimmed.strip_prefix('#') else {
        return false;
    };
    let mut chars = rest.chars();
    chars.next().is_some_and(is_js_regex_whitespace) && chars.any(|ch| !is_js_regex_whitespace(ch))
}

/// Narrow facade over the agent/session/projection runtime. Implementations
/// must preserve the oracle's ordering: `append_plan_mode` is the durable
/// commit point; `inject_user_message` happens only after a successful append;
/// `has_open_turn` reads the same open-turn fold the agent registry exposes.
pub trait PlanSessionFacade {
    fn session_key(&self) -> PlanSessionKey;
    fn plan_projection_state(&self) -> anyhow::Result<PlanUnitState>;
    fn has_open_turn(&self) -> bool;
    fn append_plan_mode(&mut self, active: bool) -> anyhow::Result<()>;
    fn inject_user_message(&mut self, message: PlanUserMessage) -> anyhow::Result<()>;
    fn steer_user_message(&mut self, message: PlanUserMessage) -> anyhow::Result<()>;
}

/// What a public `set` selection did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanModeSetOutcome {
    /// Logged now.
    Committed,
    /// Awaiting the next accepted in-turn pre-step.
    Queued,
    /// An opposite pending selection was cleared; the logged state already matches.
    Cancelled,
    /// Already in that state.
    Noop,
}

/// Current state returned by `ctx.planMode.get`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanModeGet {
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
struct PendingIntent {
    active: bool,
    narrate: bool,
}

/// `/plan` command result kind and exact user-visible text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PlanCommandResult {
    Success { text: String },
    Error { text: String },
}

/// The `ctx.planMode` state machine. It is intentionally independent of the
/// unfinished Cordis service container; integration constructs one instance,
/// marks projection readiness after registration, and invokes `on_boundary`
/// from accepted, in-turn `agent/pre-step` decisions before request assembly.
pub struct PlanModeController {
    section: String,
    projection_ready: bool,
    pending_intents: HashMap<PlanSessionKey, PendingIntent>,
    disposed: bool,
}

impl PlanModeController {
    pub fn new(config: PlanModeConfig) -> Result<Self, String> {
        let config = resolve_config(&config)?;
        Ok(Self {
            section: config.section,
            projection_ready: false,
            pending_intents: HashMap::new(),
            disposed: false,
        })
    }

    /// Mark registration of the projection reader. Prompt and state reads fail
    /// with `PLAN_STATE_UNAVAILABLE` before this point.
    pub fn mark_projection_ready(&mut self) {
        self.projection_ready = true;
    }

    /// Mark service-fiber disposal. A review that outlives the fiber then fails
    /// as `PLAN_REVIEW_INTERRUPTED`, matching the oracle.
    pub fn dispose(&mut self) {
        self.disposed = true;
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed
    }

    pub fn section(&self) -> &str {
        &self.section
    }

    fn plan_state(&self, session: &dyn PlanSessionFacade) -> anyhow::Result<PlanUnitState> {
        if !self.projection_ready {
            return Err(PlanModeError::new(
                "plan mode is not ready; await plugin activation before running an agent",
                PlanModeErrorCode::StateUnavailable,
            )
            .into());
        }
        session.plan_projection_state()
    }

    fn logged_active(&self, session: &dyn PlanSessionFacade) -> anyhow::Result<bool> {
        Ok(self.plan_state(session)?.active)
    }

    /// The state a proposed step presents: a pending selection, else the logged state.
    fn selected_active(&self, session: &dyn PlanSessionFacade) -> anyhow::Result<bool> {
        Ok(match self.pending_intents.get(&session.session_key()) {
            Some(pending) => pending.active,
            None => self.logged_active(session)?,
        })
    }

    /// Read the logged plan state and any selected state awaiting the next
    /// accepted in-turn pre-step.
    pub fn get(&self, session: &dyn PlanSessionFacade) -> anyhow::Result<PlanModeGet> {
        let active = self.logged_active(session)?;
        let pending = self
            .pending_intents
            .get(&session.session_key())
            .map(|pending| pending.active);
        Ok(PlanModeGet { active, pending })
    }

    /// Build the notice accompanying a committed user-selected transition.
    pub fn narration(target: bool) -> PlanUserMessage {
        let text = if target {
            "The user switched this session to plan mode."
        } else {
            "The user switched this session back to the default mode."
        };
        PlanUserMessage::new(
            vec![PlanContentBlock::text(text)],
            PlanMessageSource::PlanMode {
                form: "notice".to_owned(),
                summary: text.to_owned(),
            },
        )
    }

    /// Select whether plan mode should be active. During an open turn the
    /// selection remains pending until the next accepted in-turn pre-step;
    /// between turns it appends `plan/mode` immediately.
    pub fn set(
        &mut self,
        session: &mut dyn PlanSessionFacade,
        active: bool,
    ) -> anyhow::Result<PlanModeSetOutcome> {
        let key = session.session_key();
        let pending = self.pending_intents.get(&key).copied();
        let target = match pending {
            Some(pending) => pending.active,
            None => self.logged_active(session)?,
        };
        if active == target {
            return Ok(PlanModeSetOutcome::Noop);
        }
        if session.has_open_turn() {
            self.pending_intents.insert(
                key,
                PendingIntent {
                    active,
                    narrate: true,
                },
            );
            return Ok(if self.logged_active(session)? == active {
                PlanModeSetOutcome::Cancelled
            } else {
                PlanModeSetOutcome::Queued
            });
        }

        if active == self.logged_active(session)? {
            self.pending_intents.remove(&key);
            return Ok(PlanModeSetOutcome::Cancelled);
        }
        session.append_plan_mode(active)?;
        // Delete only after append succeeds so a failed durable write leaves
        // the selection retryable, not dropped.
        self.pending_intents.remove(&key);
        session.inject_user_message(Self::narration(active))?;
        Ok(PlanModeSetOutcome::Committed)
    }

    /// The oracle's `agent/pre-step` listener tail. The host waterfall first
    /// resolves the rest of the chain; this method must be invoked only with
    /// the resulting rejection/aborted flags. Rejected or aborted decisions are
    /// inert. For accepted decisions a successful flush returns the narration
    /// to append to the decision's message batch; an append failure is
    /// returned so the host can log it and proceed with the original decision
    /// without dropping the pending intent.
    pub fn pre_step_flush(
        &mut self,
        session: &mut dyn PlanSessionFacade,
        decision_rejected: bool,
        signal_aborted: bool,
    ) -> anyhow::Result<Option<PlanUserMessage>> {
        if decision_rejected || signal_aborted {
            return Ok(None);
        }
        self.on_boundary(session)
    }

    /// Commit a pending transition and return its notice for user selections.
    /// A failed durable append leaves the pending intent in place for a later
    /// accepted in-turn pre-step, exactly as in the oracle.
    pub fn on_boundary(
        &mut self,
        session: &mut dyn PlanSessionFacade,
    ) -> anyhow::Result<Option<PlanUserMessage>> {
        let key = session.session_key();
        let Some(pending) = self.pending_intents.get(&key).copied() else {
            return Ok(None);
        };
        if pending.active == self.logged_active(session)? {
            self.pending_intents.remove(&key);
            return Ok(None);
        }
        session.append_plan_mode(pending.active)?;
        self.pending_intents.remove(&key);
        Ok(pending.narrate.then(|| Self::narration(pending.active)))
    }

    /// `plan:policy` prompt-section text. `None` for the session models the
    /// oracle's agentless prompt assembly, which contributes no plan text.
    pub fn policy_text(&self, session: Option<&dyn PlanSessionFacade>) -> anyhow::Result<String> {
        let Some(session) = session else {
            return Ok(String::new());
        };
        let state = self.plan_state(session)?;
        let pending_active = self
            .pending_intents
            .get(&session.session_key())
            .is_some_and(|pending| pending.active);
        Ok(if state.entered || pending_active {
            format!(
                "The following instructions apply only while plan mode is active.\n\n{}",
                self.section
            )
        } else {
            String::new()
        })
    }

    /// `plan:status` prompt-section text.
    pub fn status_text(&self, session: Option<&dyn PlanSessionFacade>) -> anyhow::Result<String> {
        let Some(session) = session else {
            return Ok(String::new());
        };
        let state = self.plan_state(session)?;
        let active = self
            .pending_intents
            .get(&session.session_key())
            .map(|pending| pending.active)
            .unwrap_or(state.active);
        if !state.entered && !active {
            return Ok(String::new());
        }
        Ok(if active {
            "Plan mode is active. Follow the plan-mode instructions.".to_owned()
        } else {
            "Plan mode is inactive. The plan-mode instructions no longer apply.".to_owned()
        })
    }

    /// Whether `exit_plan_mode` is admitted. Admission follows the selected
    /// state or any historical activation, and therefore outlives plan mode.
    pub fn exit_tool_admitted(&self, session: &dyn PlanSessionFacade) -> anyhow::Result<bool> {
        Ok(self.selected_active(session)? || self.plan_state(session)?.entered)
    }

    /// The `/plan` command handler, including its exact success/error copy,
    /// `off` attachment rejection, and command-carried user steering.
    pub fn handle_plan_command(
        &mut self,
        session: &mut dyn PlanSessionFacade,
        raw_input: &str,
        attachments: Vec<Value>,
    ) -> anyhow::Result<PlanCommandResult> {
        let message = trim_js_whitespace(raw_input);
        if message == "off" && !attachments.is_empty() {
            return Ok(PlanCommandResult::Error {
                text: "Attachments cannot accompany /plan off.".to_owned(),
            });
        }
        if message == "off" {
            return Ok(match self.set(session, false)? {
                PlanModeSetOutcome::Committed => PlanCommandResult::Success {
                    text: "Plan mode off.".to_owned(),
                },
                PlanModeSetOutcome::Queued => PlanCommandResult::Success {
                    text: "Leaving plan mode (applies from the next step).".to_owned(),
                },
                PlanModeSetOutcome::Cancelled => PlanCommandResult::Success {
                    text: "Plan mode entry cancelled.".to_owned(),
                },
                PlanModeSetOutcome::Noop => {
                    if self.logged_active(session)? {
                        PlanCommandResult::Success {
                            text: "Leaving plan mode (applies from the next step).".to_owned(),
                        }
                    } else {
                        PlanCommandResult::Success {
                            text: "Plan mode is already inactive.".to_owned(),
                        }
                    }
                }
            });
        }

        let outcome = self.set(session, true)?;
        if !message.is_empty() || !attachments.is_empty() {
            let mut content = attachments
                .into_iter()
                .map(PlanContentBlock::Raw)
                .collect::<Vec<_>>();
            if !message.is_empty() {
                content.push(PlanContentBlock::text(message));
            }
            session.steer_user_message(PlanUserMessage::new(content, PlanMessageSource::User))?;
        }
        Ok(PlanCommandResult::Success {
            text: if outcome == PlanModeSetOutcome::Committed {
                "Plan mode on. Use /plan off to leave.".to_owned()
            } else {
                "Entering plan mode (applies from the next step). Use /plan off to leave."
                    .to_owned()
            },
        })
    }

    /// Execute the review portion of `exit_plan_mode`. Tool admission is owned
    /// by [`Self::exit_tool_admitted`]; execution independently checks the
    /// committed state, as in the oracle.
    pub async fn execute_exit_plan_mode(
        &mut self,
        session: Option<&mut dyn PlanSessionFacade>,
        args: &ExitPlanModeArgs,
        interaction: Option<&dyn PlanReviewChannel>,
        call_id: &str,
        turn_concluder: &mut dyn TurnConcluder,
    ) -> Result<ExitPlanModeResult, ExitPlanModeFailure> {
        let Some(session) = session else {
            return Err(ExitPlanModeFailure::ToolContextUnavailable(format!(
                "{EXIT_PLAN_MODE} requires a calling agent"
            )));
        };
        if !self
            .logged_active(session)
            .map_err(ExitPlanModeFailure::runtime)?
        {
            return Err(PlanModeError::new(
                format!("{EXIT_PLAN_MODE} is only available in plan mode"),
                PlanModeErrorCode::NotActive,
            )
            .into());
        }
        validate_exit_plan_args(args)?;
        let Some(interaction) = interaction else {
            return Err(ExitPlanModeFailure::ToolContextUnavailable(
                "no user-questions channel is available to review the plan; ask the user to switch the session mode instead".to_owned(),
            ));
        };

        let answer = match interaction
            .ask_plan_review(args.review_request(call_id))
            .await
        {
            Ok(answer) => answer,
            Err(UserQuestionFailure::Cancelled) => {
                turn_concluder.conclude_turn();
                return Ok(ExitPlanModeResult {
                    approved: false,
                    concluded_turn: true,
                });
            }
            Err(error) => return Err(ExitPlanModeFailure::UserQuestion(error)),
        };

        if self.disposed {
            return Err(PlanModeError::new(
                "the plan-mode service was reloaded while the plan was under review; present the plan again",
                PlanModeErrorCode::ReviewInterrupted,
            )
            .into());
        }

        let review_items = answer
            .answers
            .iter()
            .filter(|entry| entry.id == REVIEW_ID)
            .collect::<Vec<_>>();
        let item = (review_items.len() == 1).then_some(review_items[0]);
        let approved = item.is_some_and(|item| {
            item.selected.len() == 1
                && item
                    .selected
                    .first()
                    .is_some_and(|label| label == APPROVE_LABEL)
                && item.custom.is_none()
        });
        if !approved {
            let feedback = item
                .and_then(|item| item.custom.clone())
                .unwrap_or_default();
            return Err(PlanModeError::new(
                if feedback.is_empty() {
                    "The user chose to keep planning; revise the plan and present it again."
                        .to_owned()
                } else {
                    format!("The user chose to keep planning; their feedback: {feedback}")
                },
                PlanModeErrorCode::RevisionRequested,
            )
            .into());
        }

        self.pending_intents.insert(
            session.session_key(),
            PendingIntent {
                active: false,
                narrate: false,
            },
        );
        Ok(ExitPlanModeResult {
            approved: true,
            concluded_turn: false,
        })
    }
}

/// Arguments of the exit tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExitPlanModeArgs {
    /// The complete plan, as markdown, starting with a `#` heading that names it.
    pub plan: String,
}

impl ExitPlanModeArgs {
    /// The exact question payload sent to the user-questions channel.
    pub fn review_request(&self, call_id: &str) -> PlanReviewRequest {
        PlanReviewRequest {
            questions: vec![PlanReviewQuestion {
                id: REVIEW_ID.to_owned(),
                header: "Plan review".to_owned(),
                question: "Approve this plan and leave plan mode?".to_owned(),
                detail: self.plan.clone(),
                options: vec![
                    PlanReviewOption {
                        label: APPROVE_LABEL.to_owned(),
                        description: "Leave plan mode; the plan is carried out from the next step."
                            .to_owned(),
                    },
                    PlanReviewOption {
                        label: KEEP_PLANNING_LABEL.to_owned(),
                        description: "Stay in plan mode; feedback goes back to the model."
                            .to_owned(),
                    },
                ],
                intent: json!({
                    "kind": "plan-review",
                    "approve": APPROVE_LABEL,
                    "callId": call_id,
                }),
            }],
        }
    }
}

/// Validate the tool's markdown argument, raising the oracle's `ToolArgsError`
/// shape at the parser/execution boundary.
pub fn validate_exit_plan_args(args: &ExitPlanModeArgs) -> Result<(), ExitPlanModeFailure> {
    if valid_exit_plan_markdown(&args.plan) {
        Ok(())
    } else {
        Err(ExitPlanModeFailure::ToolArgs(vec![format!(
            "{EXIT_PLAN_MODE} requires a non-empty markdown plan starting with a # heading"
        )]))
    }
}

/// Static serializable declaration of the conditional exit tool. Execution,
/// admission, rendering, and presentation remain behavior methods on
/// [`PlanModeController`] and the free functions below.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitPlanModeToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
    pub output_schema: Value,
}

/// The exact tool declaration metadata registered with the tools lane.
pub fn exit_plan_mode_tool_spec() -> ExitPlanModeToolSpec {
    ExitPlanModeToolSpec {
        name: EXIT_PLAN_MODE,
        description: EXIT_DESCRIPTION,
        parameters: exit_plan_mode_parameters_schema(),
        output_schema: exit_plan_mode_output_schema(),
    }
}

/// JSON schema of the tool parameters.
pub fn exit_plan_mode_parameters_schema() -> Value {
    json!({
        "plan": {
            "type": "string",
            "required": true,
            "description": "The complete plan, as markdown, starting with a # heading that names it."
        }
    })
}

/// JSON schema of the typed tool output.
pub fn exit_plan_mode_output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "approved": { "type": "boolean", "required": true }
        }
    })
}

/// One review option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanReviewOption {
    pub label: String,
    pub description: String,
}

/// The review question payload, excluding agent and signal owned by callers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanReviewQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    pub detail: String,
    pub options: Vec<PlanReviewOption>,
    pub intent: Value,
}

/// User-questions request payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanReviewRequest {
    pub questions: Vec<PlanReviewQuestion>,
}

/// Failure surface of the optional user-questions facade. `Cancelled` is the
/// `UserQuestionError` code `ASK_CANCELLED`; all other failures propagate.
#[derive(Debug, Error)]
pub enum UserQuestionFailure {
    #[error("the user dismissed the question")]
    Cancelled,
    #[error("{0}")]
    Other(#[from] anyhow::Error),
}

/// Narrow asynchronous facade over `ctx.userQuestions`. Integrators append the
/// caller's agent identity, tool call id in `intent.callId`, and cancellation
/// signal at this boundary.
#[dsh_prelude::async_trait]
pub trait PlanReviewChannel: Send + Sync {
    async fn ask_plan_review(
        &self,
        request: PlanReviewRequest,
    ) -> Result<PlanReviewAnswers, UserQuestionFailure>;
}

/// Narrow facade over the tool execution context's turn conclusion operation.
pub trait TurnConcluder {
    fn conclude_turn(&mut self);
}

/// Typed result of the exit tool; `concluded_turn` is host execution metadata,
/// not part of the serialized tool output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitPlanModeResult {
    pub approved: bool,
    pub concluded_turn: bool,
}

/// Failure of `execute_exit_plan_mode`, preserving the oracle's distinct
/// `ToolArgsError`, `ToolContextUnavailableError`, `PlanModeError`, cancellation,
/// and passthrough user-question failure classes.
#[derive(Debug, Error)]
pub enum ExitPlanModeFailure {
    #[error("{0}")]
    PlanMode(#[from] PlanModeError),
    #[error("{}", .0.join("\n"))]
    ToolArgs(Vec<String>),
    #[error("{0}")]
    ToolContextUnavailable(String),
    #[error("{0}")]
    UserQuestion(#[from] UserQuestionFailure),
    #[error("{0}")]
    Runtime(anyhow::Error),
}

impl ExitPlanModeFailure {
    fn runtime(error: anyhow::Error) -> Self {
        Self::Runtime(error)
    }

    /// Stable error class name the host tool executor publishes in `error.info`.
    pub fn error_name(&self) -> &'static str {
        match self {
            Self::PlanMode(_) => "PlanModeError",
            Self::ToolArgs(_) => "ToolArgsError",
            Self::ToolContextUnavailable(_) => "ToolContextUnavailableError",
            Self::UserQuestion(_) => "UserQuestionError",
            Self::Runtime(_) => "Error",
        }
    }

    /// Stable machine-routable code when the failure class defines one locally.
    pub fn error_code(&self) -> Option<String> {
        match self {
            Self::PlanMode(error) => Some(error.code().as_str().to_owned()),
            Self::ToolArgs(_) => Some("INVALID_ARGS".to_owned()),
            Self::ToolContextUnavailable(_) => Some("TOOL_CONTEXT_UNAVAILABLE".to_owned()),
            Self::UserQuestion(_) | Self::Runtime(_) => None,
        }
    }
}

/// The serialized typed output crossing the tool-result boundary.
pub fn exit_plan_mode_output_value(result: ExitPlanModeResult) -> Value {
    json!({ "approved": result.approved })
}

/// Text the model receives for the serialized output value.
pub fn exit_plan_mode_rendered_output(approved: bool) -> &'static str {
    if approved {
        "Plan approved — plan mode exited; carry out the plan starting with your next step."
    } else {
        "The user dismissed the plan review to reply in their own words; plan mode remains active."
    }
}

/// Host presentation of one exit-tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitPlanModeCallPresentation {
    pub card: String,
    pub title: String,
    pub kind: String,
    pub content: Vec<PlanContentBlock>,
}

/// `presentCall` exactly as declared by the oracle.
pub fn present_exit_plan_mode_call(args: &ExitPlanModeArgs) -> ExitPlanModeCallPresentation {
    ExitPlanModeCallPresentation {
        card: "generic".to_owned(),
        title: first_heading(&args.plan).unwrap_or_else(|| "Plan".to_owned()),
        kind: "other".to_owned(),
        content: vec![PlanContentBlock::text(args.plan.clone())],
    }
}

/// Host presentation of the tool result. The content is already model-visible
/// text in the oracle and passes through unchanged.
pub fn present_exit_plan_mode_result(content: Vec<PlanContentBlock>) -> Value {
    json!({
        "card": "generic",
        "title": "Plan review",
        "content": content,
    })
}

impl fmt::Debug for PlanModeController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlanModeController")
            .field("projection_ready", &self.projection_ready)
            .field("disposed", &self.disposed)
            .finish_non_exhaustive()
    }
}
