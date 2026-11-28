//! Model-facing `get_goal`, `create_goal`, and `update_goal` tool behavior.

use std::sync::Arc;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};

use super::authority::{completion_authority, goal_tool_execution, require_direct_human};
use super::types::{
    Config, ContentBlock, CreateGoalRequest, EditGoalRequest, GenericCallView, GoalBlockReason,
    GoalRef, GoalToolAuthority, GoalToolHost, GoalToolSpec, GoalToolSuccess, GoalToolValue,
    GoalValue, GoalView, HarnessError, MAX_SAFE_INTEGER, MessageSource, ResolvedConfig,
    ToolRunContext, bound_context_summary, create_user_message,
};
use super::wrapup::render_wrapup_context;

pub const PLUGIN_NAME: &str = "tool-goal";
pub const PLUGIN_INJECT: [&str; 4] = ["agents", "goals", "tools", "systemPrompt"];
pub const TOOL_GOAL_SECTION_NAME: &str = "tool:goal";
pub const TOOL_GOAL_SECTION_ORDER: u64 = 2400;
pub const TOOL_GOAL_SECTION_RETIREMENT: &str =
    "The goal-management tools are no longer available. Their guidance no longer applies.";

pub const GET_GOAL_TOOL_NAME: &str = "get_goal";
pub const CREATE_GOAL_TOOL_NAME: &str = "create_goal";
pub const UPDATE_GOAL_TOOL_NAME: &str = "update_goal";

pub const CREATE_DESCRIPTION: &str = "Create a persisted goal that keeps this session working across automatic continuation rounds. \
Use it when the direct human request is a long-running objective, even if the user did not say \"goal\"; \
not for single-turn work.";
pub const GET_DESCRIPTION: &str =
    "Read the current session goal, including the id and revision that update_goal requires.";
pub const UPDATE_DESCRIPTION: &str = "Update the current goal.";

pub const GOAL_TOOL_INVALID_UPDATE: &str = "GOAL_TOOL_INVALID_UPDATE";
pub const GOAL_TOOL_RESUME_PAUSED: &str = "GOAL_TOOL_RESUME_PAUSED";
pub const GOAL_TOOL_BLOCK_THRESHOLD: &str = "GOAL_TOOL_BLOCK_THRESHOLD";

/// State-changing actions accepted by `update_goal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum UpdateAction {
    Edit,
    Pause,
    Resume,
    Complete,
    Blocked,
}

impl UpdateAction {
    pub const VALUES: [Self; 5] = [
        Self::Edit,
        Self::Pause,
        Self::Resume,
        Self::Complete,
        Self::Blocked,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Complete => "complete",
            Self::Blocked => "blocked",
        }
    }

    fn from_str_exact(value: &str) -> Option<Self> {
        match value {
            "edit" => Some(Self::Edit),
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            "complete" => Some(Self::Complete),
            "blocked" => Some(Self::Blocked),
            _ => None,
        }
    }

    fn present_title(self) -> &'static str {
        match self {
            Self::Edit => "Edit goal",
            Self::Pause => "Pause goal",
            Self::Resume => "Resume goal",
            Self::Complete => "Complete goal",
            Self::Blocked => "Mark goal",
        }
    }
}

/// Validated `create_goal` arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub struct CreateGoalArgs {
    pub objective: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_goal_rounds: Option<f64>,
}

/// Validated `update_goal` arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "snake_case")]
pub struct UpdateGoalArgs {
    pub goal_id: String,
    pub revision: f64,
    pub action: UpdateAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_goal_rounds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
}

/// System-prompt contribution installed by the plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SystemPromptSectionContribution {
    pub name: String,
    pub order: u64,
    pub text: String,
    pub retirement: String,
}

fn is_positive_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER && value >= 1.0
}

/// Render policy guidance with its deployment-selected blocked threshold.
pub fn guidance(blocked_after: u64) -> String {
    format!(
        "create_goal may infer goal intent from a direct human request in any language. \
After session resume or fork, an active goal is disarmed: when \
a human asks to continue or resume in any wording or language, use update_goal action \
resume to rearm it. Mark complete only when the objective is actually achieved. Mark \
blocked only after the same blocking condition persists for at least {blocked_after} \
consecutive goal rounds, and report that concrete condition in blocked_reason; difficulty, uncertainty, \
or useful remaining work is not blocked."
    )
}

fn js_display(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(value) => value.to_string(),
        Value::Number(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Array(values) => values.iter().map(js_display).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

fn js_number_display(value: f64) -> String {
    if value == 0.0 && value.is_sign_negative() {
        return "0".into();
    }
    value.to_string()
}

/// Normalize the loader-facing Schemastery `Config` object for this package.
///
/// This models the exported `z.object({ blockedAfterConsecutiveRounds:
/// z.number().step(1).min(1).default(3) })` normalization: a missing or null
/// field receives the default, unknown object fields do not affect the plugin,
/// and number/min/step validation happens before `apply` performs its direct-call
/// safe-integer validation.
pub fn normalize_loader_config(value: &Value) -> Result<Config, super::types::GoalToolConfigError> {
    if value.is_null() {
        return Ok(Config {
            blocked_after_consecutive_rounds: Some(3.0),
        });
    }
    let Some(object) = value.as_object() else {
        return Err(super::types::GoalToolConfigError(format!(
            "expected object but got {}",
            js_display(value)
        )));
    };
    let Some(raw) = object.get("blockedAfterConsecutiveRounds") else {
        return Ok(Config {
            blocked_after_consecutive_rounds: Some(3.0),
        });
    };
    if raw.is_null() {
        return Ok(Config {
            blocked_after_consecutive_rounds: Some(3.0),
        });
    }
    let Some(number) = raw.as_f64() else {
        return Err(super::types::GoalToolConfigError(format!(
            "$.blockedAfterConsecutiveRounds expected number but got {}",
            js_display(raw)
        )));
    };
    if number < 1.0 {
        return Err(super::types::GoalToolConfigError(format!(
            "$.blockedAfterConsecutiveRounds expected number >= 1 but got {}",
            js_number_display(number)
        )));
    }
    if !number.is_finite() || number.fract() != 0.0 {
        return Err(super::types::GoalToolConfigError(format!(
            "$.blockedAfterConsecutiveRounds expected number multiple of 1 but got {}",
            js_number_display(number)
        )));
    }
    Ok(Config {
        blocked_after_consecutive_rounds: Some(number),
    })
}

/// Validate config even when apply is called directly outside Loader normalization.
pub fn resolve_config(config: Config) -> Result<ResolvedConfig, super::types::GoalToolConfigError> {
    let blocked_after = config.blocked_after_consecutive_rounds.unwrap_or(3.0);
    if !is_positive_safe_integer(blocked_after) {
        return Err(super::types::GoalToolConfigError(
            "blockedAfterConsecutiveRounds must be a positive safe integer".into(),
        ));
    }
    Ok(ResolvedConfig {
        blocked_after_consecutive_rounds: blocked_after as u64,
    })
}

/// Whether optional text is meaningful rather than a strict-schema empty filler.
pub fn has_text(value: Option<&str>) -> bool {
    value.is_some_and(|text| !text.is_empty())
}

/// Whether an optional round cap is meaningful rather than a strict-schema zero filler.
pub fn has_round_cap(value: Option<f64>) -> bool {
    value.is_some_and(|rounds| rounds != 0.0)
}

/// Build the exact compare-and-set ref from model arguments.
pub fn goal_ref(goal_id: &str, revision: f64) -> Result<GoalRef, HarnessError> {
    if goal_id.is_empty() || goal_id != goal_id.trim() || !is_positive_safe_integer(revision) {
        return Err(HarnessError::new(
            "goal_id must be non-empty and revision must be a positive safe integer",
            GOAL_TOOL_INVALID_UPDATE,
        ));
    }
    Ok(GoalRef {
        id: goal_id.to_owned(),
        revision: revision as u64,
    })
}

/// Stable compact model result; activation is an observation, not replay state.
pub fn goal_value(goal: Option<&GoalView>) -> GoalToolValue {
    let Some(goal) = goal else {
        return GoalToolValue::NoGoal;
    };
    GoalToolValue::Current {
        goal: GoalValue {
            id: goal.id.clone(),
            revision: goal.revision,
            objective: goal.objective.clone(),
            phase: goal.phase,
            rounds_started: goal.rounds_started,
            max_goal_rounds: goal.max_goal_rounds,
            blocked_reason: goal.blocked_reason.clone(),
        },
        activation: goal.activation,
    }
}

/// Canonical output schema after `defineTool`'s author-schema compilation.
pub fn goal_output_schema() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "goal": { "type": "null" }
                },
                "required": ["goal"]
            },
            {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "goal": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "id": { "type": "string" },
                            "revision": { "type": "integer" },
                            "objective": { "type": "string" },
                            "phase": { "type": "string", "enum": ["active", "paused", "blocked", "complete"] },
                            "roundsStarted": { "type": "integer" },
                            "maxGoalRounds": { "type": "integer" },
                            "blockedReason": {
                                "type": "object",
                                "additionalProperties": false,
                                "properties": {
                                    "code": { "type": "string" },
                                    "message": { "type": "string" }
                                },
                                "required": ["code", "message"]
                            }
                        },
                        "required": ["id", "revision", "objective", "phase", "roundsStarted", "maxGoalRounds"]
                    },
                    "activation": { "type": "string", "enum": ["armed", "disarmed"] }
                },
                "required": ["goal", "activation"]
            }
        ]
    })
}

/// Compiled JSON schema of `get_goal` parameters.
pub fn get_goal_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {}
    })
}

/// Compiled JSON schema of `create_goal` parameters.
pub fn create_goal_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "objective": {
                "type": "string",
                "description": "The concrete completion objective inferred from the direct human request."
            },
            "max_goal_rounds": {
                "type": "number",
                "description": "Optional positive safe-integer limit on automatic continuation rounds."
            }
        },
        "required": ["objective"]
    })
}

/// Compiled JSON schema of `update_goal` parameters.
pub fn update_goal_parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "goal_id": {
                "type": "string",
                "description": "Exact id returned by get_goal."
            },
            "revision": {
                "type": "number",
                "description": "Exact positive revision returned by get_goal."
            },
            "action": {
                "type": "string",
                "enum": ["edit", "pause", "resume", "complete", "blocked"],
                "description": "edit, pause, and resume require a direct top-level human request. complete and blocked are also allowed during an automatic continuation of this goal; blocked is rejected before the configured minimum round count."
            },
            "objective": {
                "type": "string",
                "description": "Replacement objective; valid only with action edit."
            },
            "max_goal_rounds": {
                "type": "number",
                "description": "Replacement cap; valid only with action edit."
            },
            "blocked_reason": {
                "type": "string",
                "description": "Required only with action blocked: the concrete condition that persisted across rounds and blocks progress."
            }
        },
        "required": ["goal_id", "revision", "action"]
    })
}

/// Render the compact model result exactly as Native JSON text.
pub fn render_goal_output(value: &GoalToolValue) -> Vec<ContentBlock> {
    vec![ContentBlock::Text {
        text: dsh_prelude::serde_json::to_string(value)
            .expect("canonical goal-tool values are serializable"),
    }]
}

fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        return Value::from(value as i64);
    }
    dsh_prelude::serde_json::Number::from_f64(value)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

/// Generic, args-only pending presentation shared by the goal tools.
pub fn present(title: &str, kind: &str, raw_input: Option<Value>) -> GenericCallView {
    GenericCallView {
        card: "generic".into(),
        title: title.into(),
        kind: kind.into(),
        raw_input,
    }
}

fn root_object(args: &Value) -> Option<&Map<String, Value>> {
    args.as_object()
}

fn push_missing(violations: &mut Vec<String>, key: &str) {
    violations.push(format!("missing required property \"{key}\""));
}

fn validate_string_property(violations: &mut Vec<String>, object: &Map<String, Value>, key: &str) {
    if let Some(value) = object.get(key)
        && !value.is_string()
    {
        violations.push(format!("\"{key}\" must be a string"));
    }
}

fn validate_number_property(violations: &mut Vec<String>, object: &Map<String, Value>, key: &str) {
    if let Some(value) = object.get(key) {
        if !value.is_number() {
            violations.push(format!("\"{key}\" must be a number"));
        } else if value.as_f64().is_some_and(|number| {
            !number.is_finite() || (number == 0.0 && number.is_sign_negative())
        }) {
            violations.push(format!("\"{key}\" must be a finite JSON number"));
        }
    }
}

/// Validate arguments exactly against the compiled open-object `get_goal` schema.
pub fn validate_get_goal_args(args: &Value) -> Vec<String> {
    if root_object(args).is_none() {
        return vec!["\"arguments\" must be an object".into()];
    }
    Vec::new()
}

/// Validate arguments exactly against the compiled open-object `create_goal` schema.
pub fn validate_create_goal_args(args: &Value) -> Vec<String> {
    let Some(object) = root_object(args) else {
        return vec!["\"arguments\" must be an object".into()];
    };
    let mut violations = Vec::new();
    if !object.contains_key("objective") {
        push_missing(&mut violations, "objective");
    }
    validate_string_property(&mut violations, object, "objective");
    validate_number_property(&mut violations, object, "max_goal_rounds");
    violations
}

/// Validate arguments exactly against the compiled open-object `update_goal` schema.
pub fn validate_update_goal_args(args: &Value) -> Vec<String> {
    let Some(object) = root_object(args) else {
        return vec!["\"arguments\" must be an object".into()];
    };
    let mut violations = Vec::new();
    for key in ["goal_id", "revision", "action"] {
        if !object.contains_key(key) {
            push_missing(&mut violations, key);
        }
    }
    validate_string_property(&mut violations, object, "goal_id");
    validate_number_property(&mut violations, object, "revision");
    if let Some(action) = object.get("action") {
        if !action.is_string() {
            violations.push("\"action\" must be a string".into());
        } else if action
            .as_str()
            .and_then(UpdateAction::from_str_exact)
            .is_none()
        {
            violations.push(
                "\"action\" must be one of [\"edit\",\"pause\",\"resume\",\"complete\",\"blocked\"]"
                    .into(),
            );
        }
    }
    validate_string_property(&mut violations, object, "objective");
    validate_number_property(&mut violations, object, "max_goal_rounds");
    validate_string_property(&mut violations, object, "blocked_reason");
    violations
}

fn invalid_args(violations: &[String]) -> HarnessError {
    HarnessError::new(
        format!("invalid arguments: {}", violations.join("; ")),
        "INVALID_ARGS",
    )
}

/// Softly parse replayed `get_goal` arguments using the tool's open object schema.
pub fn parse_get_goal_args(args: &Value) -> Option<()> {
    validate_get_goal_args(args).is_empty().then_some(())
}

/// Softly parse replayed `create_goal` arguments using the tool schema.
pub fn parse_create_goal_args(args: &Value) -> Option<CreateGoalArgs> {
    if !validate_create_goal_args(args).is_empty() {
        return None;
    }
    let object = args.as_object()?;
    let objective = object.get("objective")?.as_str()?.to_owned();
    let max_goal_rounds = match object.get("max_goal_rounds") {
        None => None,
        Some(value) => Some(value.as_f64()?),
    };
    Some(CreateGoalArgs {
        objective,
        max_goal_rounds,
    })
}

/// Softly parse replayed `update_goal` arguments using the tool schema.
pub fn parse_update_goal_args(args: &Value) -> Option<UpdateGoalArgs> {
    if !validate_update_goal_args(args).is_empty() {
        return None;
    }
    let object = args.as_object()?;
    let goal_id = object.get("goal_id")?.as_str()?.to_owned();
    let revision = object.get("revision")?.as_f64()?;
    let action = UpdateAction::from_str_exact(object.get("action")?.as_str()?)?;
    let objective = match object.get("objective") {
        None => None,
        Some(value) => Some(value.as_str()?.to_owned()),
    };
    let max_goal_rounds = match object.get("max_goal_rounds") {
        None => None,
        Some(value) => Some(value.as_f64()?),
    };
    let blocked_reason = match object.get("blocked_reason") {
        None => None,
        Some(value) => Some(value.as_str()?.to_owned()),
    };
    Some(UpdateGoalArgs {
        goal_id,
        revision,
        action,
        objective,
        max_goal_rounds,
        blocked_reason,
    })
}

/// Pure pending-state presenter for `get_goal`.
pub fn present_get_goal_call(args: &Value) -> Option<GenericCallView> {
    parse_get_goal_args(args)?;
    Some(present("Read current goal", "read", None))
}

/// Pure pending-state presenter for `create_goal`.
pub fn present_create_goal_call(args: &Value) -> Option<GenericCallView> {
    let parsed = parse_create_goal_args(args)?;
    Some(present(
        "Create goal",
        "other",
        Some(Value::String(parsed.objective)),
    ))
}

/// Pure pending-state presenter for `update_goal`.
pub fn present_update_goal_call(args: &Value) -> Option<GenericCallView> {
    let parsed = parse_update_goal_args(args)?;
    let raw_input =
        if parsed.action == UpdateAction::Blocked && has_text(parsed.blocked_reason.as_deref()) {
            Value::String(parsed.blocked_reason.clone().unwrap_or_default())
        } else if parsed.action == UpdateAction::Edit && has_text(parsed.objective.as_deref()) {
            Value::String(parsed.objective.clone().unwrap_or_default())
        } else if parsed.action == UpdateAction::Edit && has_round_cap(parsed.max_goal_rounds) {
            json_number(parsed.max_goal_rounds.unwrap_or_default())
        } else {
            Value::String(parsed.goal_id.clone())
        };
    Some(present(
        parsed.action.present_title(),
        "other",
        Some(raw_input),
    ))
}

fn tool_spec(name: &str, description: &str, parameters: Value) -> GoalToolSpec {
    GoalToolSpec {
        name: name.into(),
        description: description.into(),
        parameters,
        output_schema: goal_output_schema(),
        execution_mode: "exclusive".into(),
    }
}

/// Static declarations of the three goal tools in registration order.
pub fn goal_tool_specs() -> Vec<GoalToolSpec> {
    vec![
        tool_spec(GET_GOAL_TOOL_NAME, GET_DESCRIPTION, get_goal_parameters()),
        tool_spec(
            CREATE_GOAL_TOOL_NAME,
            CREATE_DESCRIPTION,
            create_goal_parameters(),
        ),
        tool_spec(
            UPDATE_GOAL_TOOL_NAME,
            UPDATE_DESCRIPTION,
            update_goal_parameters(),
        ),
    ]
}

/// System-prompt section contributed by `apply`.
pub fn system_prompt_section(resolved: ResolvedConfig) -> SystemPromptSectionContribution {
    SystemPromptSectionContribution {
        name: TOOL_GOAL_SECTION_NAME.into(),
        order: TOOL_GOAL_SECTION_ORDER,
        text: guidance(resolved.blocked_after_consecutive_rounds),
        retirement: TOOL_GOAL_SECTION_RETIREMENT.into(),
    }
}

/// Registered goal-tool plugin instance bound to its narrow host seams.
pub struct GoalToolPlugin {
    host: Arc<dyn GoalToolHost>,
    resolved_config: ResolvedConfig,
}

impl GoalToolPlugin {
    pub fn resolved_config(&self) -> ResolvedConfig {
        self.resolved_config
    }

    pub fn system_prompt_section(&self) -> SystemPromptSectionContribution {
        system_prompt_section(self.resolved_config)
    }

    pub fn tool_specs(&self) -> Vec<GoalToolSpec> {
        goal_tool_specs()
    }

    pub fn dispatcher(&self) -> GoalToolDispatcher {
        GoalToolDispatcher {
            host: self.host.clone(),
            resolved_config: self.resolved_config,
        }
    }
}

/// Bind the plugin to its runtime host after validating all configuration.
/// Validation happens before any contribution is exposed, matching the
/// source behavior that invalid direct configuration registers nothing.
pub fn apply(
    host: Arc<dyn GoalToolHost>,
    config: Config,
) -> Result<GoalToolPlugin, super::types::GoalToolConfigError> {
    let resolved_config = resolve_config(config)?;
    Ok(GoalToolPlugin {
        host,
        resolved_config,
    })
}

/// Goal-tool executor over the narrow authority and domain host seams.
#[derive(Clone)]
pub struct GoalToolDispatcher {
    host: Arc<dyn GoalToolHost>,
    resolved_config: ResolvedConfig,
}

impl GoalToolDispatcher {
    pub fn new(host: Arc<dyn GoalToolHost>, resolved_config: ResolvedConfig) -> Self {
        Self {
            host,
            resolved_config,
        }
    }

    fn success(&self, value: GoalToolValue, exec: &mut ToolRunContext) -> GoalToolSuccess {
        GoalToolSuccess {
            content: render_goal_output(&value),
            value,
            additional_contexts: exec.take_deferred_contexts(),
        }
    }

    /// Execute `get_goal` after exact live-driver authentication.
    pub async fn execute_get(
        &self,
        exec: &mut ToolRunContext,
    ) -> Result<GoalToolSuccess, HarnessError> {
        let execution = goal_tool_execution(self.host.as_ref(), exec)?;
        let goal = self.host.get_goal(&execution.agent)?;
        Ok(self.success(goal_value(goal.as_ref()), exec))
    }

    /// Execute `create_goal` under direct top-level human authority.
    pub async fn execute_create(
        &self,
        args: &CreateGoalArgs,
        exec: &mut ToolRunContext,
    ) -> Result<GoalToolSuccess, HarnessError> {
        let execution = goal_tool_execution(self.host.as_ref(), exec)?;
        require_direct_human(self.host.as_ref(), &execution)?;
        let goal = self.host.create_goal(
            &execution.agent,
            CreateGoalRequest {
                objective: args.objective.clone(),
                max_goal_rounds: args.max_goal_rounds,
            },
        )?;
        Ok(self.success(goal_value(Some(&goal)), exec))
    }

    /// Execute `update_goal` with exact compare-and-set, authority, threshold,
    /// terminal-round wrap-up context, and ignored-field behavior.
    pub async fn execute_update(
        &self,
        args: &UpdateGoalArgs,
        exec: &mut ToolRunContext,
    ) -> Result<GoalToolSuccess, HarnessError> {
        let execution = goal_tool_execution(self.host.as_ref(), exec)?;
        let reference = goal_ref(&args.goal_id, args.revision)?;

        if args.action == UpdateAction::Edit {
            require_direct_human(self.host.as_ref(), &execution)?;
            let goal = self.host.edit_goal(
                &execution.agent,
                &reference,
                EditGoalRequest {
                    objective: if has_text(args.objective.as_deref()) {
                        args.objective.clone()
                    } else {
                        None
                    },
                    max_goal_rounds: if has_round_cap(args.max_goal_rounds) {
                        args.max_goal_rounds
                    } else {
                        None
                    },
                },
            )?;
            return Ok(self.success(goal_value(Some(&goal)), exec));
        }

        if args.action == UpdateAction::Pause || args.action == UpdateAction::Resume {
            require_direct_human(self.host.as_ref(), &execution)?;
            let current = self.host.get_goal(&execution.agent)?;
            if args.action == UpdateAction::Resume
                && current.as_ref().is_some_and(|goal| {
                    goal.id == reference.id
                        && goal.revision == reference.revision
                        && goal.phase == super::types::GoalPhase::Paused
                })
            {
                return Err(HarnessError::new(
                    "the model cannot resume a paused goal; the user must resume it",
                    GOAL_TOOL_RESUME_PAUSED,
                ));
            }
            let goal = if args.action == UpdateAction::Pause {
                self.host.pause_goal(&execution.agent, &reference)?
            } else {
                self.host.resume_goal(&execution.agent, &reference)?
            };
            return Ok(self.success(goal_value(Some(&goal)), exec));
        }

        let authority = completion_authority(self.host.as_ref(), &execution)?;
        if args.action == UpdateAction::Blocked
            && args
                .blocked_reason
                .as_deref()
                .is_none_or(|reason| reason.trim().is_empty())
        {
            return Err(HarnessError::new(
                "blocked_reason is required with action blocked",
                GOAL_TOOL_INVALID_UPDATE,
            ));
        }
        if args.action == UpdateAction::Blocked
            && let GoalToolAuthority::GoalRound { goal } = &authority
            && goal.rounds_started < self.resolved_config.blocked_after_consecutive_rounds
        {
            return Err(HarnessError::new(
                format!(
                    "blocked requires at least {} consecutive goal rounds; current round is {}",
                    self.resolved_config.blocked_after_consecutive_rounds, goal.rounds_started
                ),
                GOAL_TOOL_BLOCK_THRESHOLD,
            ));
        }

        let goal = if args.action == UpdateAction::Complete {
            self.host.complete_goal(&execution.agent, &reference)?
        } else {
            self.host.block_goal(
                &execution.agent,
                &reference,
                GoalBlockReason {
                    code: "model-reported".into(),
                    message: args.blocked_reason.clone().unwrap_or_default(),
                },
            )?
        };

        if let GoalToolAuthority::GoalRound { .. } = authority {
            let content = if args.action == UpdateAction::Complete {
                render_wrapup_context(&goal.objective, None)
            } else {
                render_wrapup_context(
                    &goal.objective,
                    Some(args.blocked_reason.as_deref().unwrap_or_default()),
                )
            };
            let summary =
                bound_context_summary(&format!("{}: {}", args.action.as_str(), goal.objective));
            exec.defer_context(create_user_message(
                content,
                MessageSource::new("tool-goal")
                    .with_field("form", Value::String("notice".into()))
                    .with_field("summary", Value::String(summary)),
            ));
        }

        Ok(self.success(goal_value(Some(&goal)), exec))
    }

    /// Execute one named tool from JSON arguments. In the integrated runtime,
    /// `defineTool` performs schema validation before this point; this helper
    /// applies the same package-local acceptance shape for direct migration tests.
    pub async fn execute_named(
        &self,
        name: &str,
        args: &Value,
        exec: &mut ToolRunContext,
    ) -> Result<GoalToolSuccess, HarnessError> {
        match name {
            GET_GOAL_TOOL_NAME => {
                let violations = validate_get_goal_args(args);
                if !violations.is_empty() {
                    return Err(invalid_args(&violations));
                }
                self.execute_get(exec).await
            }
            CREATE_GOAL_TOOL_NAME => {
                let violations = validate_create_goal_args(args);
                if !violations.is_empty() {
                    return Err(invalid_args(&violations));
                }
                let parsed =
                    parse_create_goal_args(args).expect("validated create_goal args parse");
                self.execute_create(&parsed, exec).await
            }
            UPDATE_GOAL_TOOL_NAME => {
                let violations = validate_update_goal_args(args);
                if !violations.is_empty() {
                    return Err(invalid_args(&violations));
                }
                let parsed =
                    parse_update_goal_args(args).expect("validated update_goal args parse");
                self.execute_update(&parsed, exec).await
            }
            _ => Err(HarnessError::new(
                format!("Unknown tool: {name}"),
                "UNKNOWN_TOOL",
            )),
        }
    }
}

/// Construct the `tool-goal` message source used for deferred wrap-up context.
pub fn tool_goal_notice_source(summary: &str) -> MessageSource {
    let mut fields = Map::new();
    fields.insert("form".into(), Value::String("notice".into()));
    fields.insert("summary".into(), Value::String(summary.into()));
    MessageSource {
        kind: "tool-goal".into(),
        fields,
    }
}
