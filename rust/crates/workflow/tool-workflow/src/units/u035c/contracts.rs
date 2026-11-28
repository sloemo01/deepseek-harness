//! Model-facing workflow-tool contract: exact text, schemas, presentation,
//! rendering, and outcome mapping.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Map, Value, json};

use crate::units::u035c::types::{
    JobOutcome, JobOutcomeStatus, JsonValue, ResolvedConfig, WorkflowCallArgs, WorkflowError,
    WorkflowResult, WorkflowStopReason,
};

/// Cordis plugin export name.
pub const NAME: &str = "tool-workflow";
/// Cordis injected services, in declaration order.
pub const INJECT: [&str; 3] = ["tools", "workflowEngine", "systemPrompt"];

/// The script-authoring contract embedded in the model-facing tool
/// description. This text is model-visible and intentionally verbatim.
pub const DESCRIPTION: &str = r#"Run a JavaScript workflow script that orchestrates subagents at scale. Use this for work that fans out across many independent pieces — an audit over many files, a migration, multi-angle research, adversarial verification of findings — where you write the orchestration as a script instead of delegating turn by turn.

Script-body hooks:
- `agent(prompt, opts?): Promise<any>` — run one subagent to completion. Without `opts.schema` it resolves to the child's final text; with `opts.schema` (an object-rooted JSON Schema using ONLY type/properties/required/additionalProperties/items/enum/const/oneOf) it resolves to the validated object. Resolves `null` when the child fails (filter with `.filter(Boolean)`). Other opts: `label` (display), `phase` (progress group), and independent `provider`/`model` LLM target overrides.
- `pipeline(items, ...stages): Promise<any[]>` — run each item through the stages independently with NO barrier between stages (prefer this for multi-stage work). Each stage receives `(prev, item, index)`. A stage throw drops that ITEM to `null` and skips its remaining stages.
- `parallel(thunks): Promise<any[]>` — run zero-argument functions concurrently and await ALL of them (a barrier; use only when a stage genuinely needs every prior result together). A throwing thunk resolves to `null`.
- `phase(title)` — start a progress phase; `log(message)` — narrate progress; `args` — the tool call's `args` input, verbatim.

Misused hooks (bad arguments, unknown options, unsupported schemas, tripped caps) end the whole script instead of producing `null`. The script has no filesystem, network, timer, or Node.js APIs; the agents do the work."#;

/// Exact `script` parameter description.
pub const SCRIPT_DESCRIPTION: &str = "The plain JavaScript body, not TypeScript and without an `export const meta` statement; top-level await is allowed. End with `return <value>`; the JSON-serializable value is this tool's result.";
/// Exact `meta` parameter description.
pub const META_DESCRIPTION: &str = "The workflow identity as plain JSON, not code.";
/// Exact `meta.name` parameter description.
pub const META_NAME_DESCRIPTION: &str = "Short kebab-case workflow name.";
/// Exact `meta.description` parameter description.
pub const META_DESCRIPTION_DESCRIPTION: &str = "One-line description of what the workflow does.";
/// Exact `meta.whenToUse` parameter description.
pub const META_WHEN_TO_USE_DESCRIPTION: &str = "Optional guidance on when this workflow applies.";
/// Exact `meta.phases` parameter description.
pub const META_PHASES_DESCRIPTION: &str = "Optional phase declarations matched by phase() calls.";
/// Exact phase `title` parameter description.
pub const PHASE_TITLE_DESCRIPTION: &str = "The phase title phase() calls match by exact string.";
/// Exact phase `detail` parameter description.
pub const PHASE_DETAIL_DESCRIPTION: &str = "Optional one-line description of the phase.";
/// Exact phase `provider` parameter description.
pub const PHASE_PROVIDER_DESCRIPTION: &str =
    "Optional provider override this phase is expected to use.";
/// Exact phase `model` parameter description.
pub const PHASE_MODEL_DESCRIPTION: &str = "Optional model override this phase is expected to use.";
/// Exact `args` parameter description.
pub const ARGS_DESCRIPTION: &str = "Optional JSON input exposed to the script as the `args` global (wrap a bare list as a field, e.g. {\"files\": [...]}).";
/// Exact `run_in_background` parameter description.
pub const RUN_IN_BACKGROUND_DESCRIPTION: &str = "Run as a background job: return a job id immediately instead of waiting; the return value arrives with the completion notice.";

/// Usage policy registered as the tool-owned system-prompt section.
pub fn system_prompt_text(tool_name: &str) -> String {
    format!(
        "Use the {tool_name} tool ONLY when the user explicitly asks for a workflow or for large multi-agent orchestration: you write a JavaScript script (the tool description documents the exact format) that fans work out across many subagents with phases and structured results. For one or two delegations, prefer plain subagent calls."
    )
}

/// Retirement text of the tool-owned system-prompt section.
pub fn system_prompt_retirement(tool_name: &str) -> String {
    format!("The {tool_name} tool is no longer available. Its instructions no longer apply.")
}

/// The model-facing parameter schema in the source tool's schema DSL. When
/// background execution is disabled the field is absent rather than merely
/// deprecated.
pub fn parameters_schema(enable_run_in_background: bool) -> Value {
    let mut parameters = Map::new();
    parameters.insert(
        "script".to_string(),
        json!({
            "type": "string",
            "required": true,
            "description": SCRIPT_DESCRIPTION,
        }),
    );
    parameters.insert(
        "meta".to_string(),
        json!({
            "type": "object",
            "additionalProperties": true,
            "required": true,
            "description": META_DESCRIPTION,
            "properties": {
                "name": {
                    "type": "string",
                    "required": true,
                    "description": META_NAME_DESCRIPTION,
                },
                "description": {
                    "type": "string",
                    "required": true,
                    "description": META_DESCRIPTION_DESCRIPTION,
                },
                "whenToUse": {
                    "type": "string",
                    "description": META_WHEN_TO_USE_DESCRIPTION,
                },
                "phases": {
                    "type": "array",
                    "description": META_PHASES_DESCRIPTION,
                    "items": {
                        "type": "object",
                        "additionalProperties": true,
                        "properties": {
                            "title": {
                                "type": "string",
                                "required": true,
                                "description": PHASE_TITLE_DESCRIPTION,
                            },
                            "detail": {
                                "type": "string",
                                "description": PHASE_DETAIL_DESCRIPTION,
                            },
                            "provider": {
                                "type": "string",
                                "description": PHASE_PROVIDER_DESCRIPTION,
                            },
                            "model": {
                                "type": "string",
                                "description": PHASE_MODEL_DESCRIPTION,
                            },
                        },
                    },
                },
            },
        }),
    );
    parameters.insert(
        "args".to_string(),
        json!({
            "type": "object",
            "additionalProperties": true,
            "description": ARGS_DESCRIPTION,
        }),
    );
    if enable_run_in_background {
        parameters.insert(
            "run_in_background".to_string(),
            json!({
                "type": "boolean",
                "description": RUN_IN_BACKGROUND_DESCRIPTION,
            }),
        );
    }
    Value::Object(parameters)
}

/// The output schema of the workflow tool.
pub fn output_schema() -> Value {
    json!({
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "kind": { "type": "string", "required": true, "const": "background" },
                    "jobId": { "type": "string", "required": true },
                    "runId": { "type": "string", "required": true },
                },
            },
            {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "kind": { "type": "string", "required": true, "const": "foreground" },
                    "runId": { "type": "string", "required": true },
                    "agentsStarted": { "type": "integer", "required": true },
                    "result": { "type": "json", "required": true },
                },
            },
        ],
    })
}

/// Generic card presentation of a pending call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolCallView {
    /// Card discriminator.
    pub card: String,
    /// Card title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Raw input displayed by generic tooling.
    #[serde(rename = "rawInput", skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<String>,
}

/// Generic card presentation of a completed call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ToolResultView {
    /// Card discriminator.
    pub card: String,
}

/// The pending-state card: a generic card titled by the workflow meta name,
/// with the script as raw input.
pub fn present_workflow_call(args: &WorkflowCallArgs) -> ToolCallView {
    ToolCallView {
        card: "generic".to_string(),
        title: Some(format!("workflow: {}", args.meta.name)),
        raw_input: Some(args.script.clone()),
    }
}

/// Replay-safe presentation entry mirroring `defineTool`'s malformed-args
/// behavior: an invalid logged shape produces no view instead of throwing.
pub fn present_workflow_call_json(args: &Value) -> Option<ToolCallView> {
    let script = args.get("script")?.as_str()?;
    let meta = args.get("meta")?;
    let name = meta.get("name")?.as_str()?;
    let description = meta.get("description")?.as_str()?;
    let mut call_args = WorkflowCallArgs {
        script: script.to_string(),
        meta: crate::units::u035c::types::WorkflowMeta {
            name: name.to_string(),
            description: description.to_string(),
            when_to_use: None,
            phases: None,
        },
        args: None,
        run_in_background: None,
    };
    if let Some(when_to_use) = meta.get("whenToUse").and_then(Value::as_str) {
        call_args.meta.when_to_use = Some(when_to_use.to_string());
    }
    Some(present_workflow_call(&call_args))
}

/// The completed-state card: the result keeps the generic card.
pub fn present_workflow_result() -> ToolResultView {
    ToolResultView {
        card: "generic".to_string(),
    }
}

/// A non-`completed` stop reason means the script did not finish cleanly.
pub fn stop_reason_error(result: &WorkflowResult) -> Option<WorkflowError> {
    match result.stop_reason {
        WorkflowStopReason::Completed => None,
        WorkflowStopReason::Cancelled => Some(WorkflowError::new(
            match &result.error {
                Some(error) => format!("workflow run was cancelled ({error})"),
                None => "workflow run was cancelled".to_string(),
            },
            "CANCELLED",
        )),
        WorkflowStopReason::Error => Some(WorkflowError::new(
            format!(
                "workflow run failed: {}",
                result.error.as_deref().unwrap_or("unknown error")
            ),
            result.error_code.as_deref().unwrap_or("RUN_FAILED"),
        )),
    }
}

/// Render the run's outcome text: meta name, agent count, and JSON value
/// capped at `max_chars` UTF-16 code units like JavaScript `string.length`.
pub fn render_result(
    name: &str,
    agents_started: u64,
    value: &JsonValue,
    max_chars: usize,
) -> String {
    let rendered = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_string());
    let rendered_len = rendered.encode_utf16().count();
    let clipped = if rendered_len > max_chars {
        format!(
            "{}\n… [truncated: {} more characters]",
            utf16_prefix(&rendered, max_chars),
            rendered_len - max_chars
        )
    } else {
        rendered
    };
    format!(
        "workflow \"{}\" completed ({} agent{}).\nReturn value:\n{}",
        name,
        agents_started,
        if agents_started == 1 { "" } else { "s" },
        clipped
    )
}

fn utf16_prefix(text: &str, max_units: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for character in text.chars() {
        let width = character.len_utf16();
        if units + width > max_units {
            break;
        }
        units += width;
        out.push(character);
    }
    out
}

/// Map a settled background run onto the job outcome vocabulary.
pub fn job_outcome_of(result: &WorkflowResult, name: &str, max_chars: usize) -> JobOutcome {
    match result.stop_reason {
        WorkflowStopReason::Completed => JobOutcome {
            status: JobOutcomeStatus::Completed,
            detail: Some(format!(
                "{} agent{}",
                result.agents_started,
                if result.agents_started == 1 { "" } else { "s" }
            )),
            result: Some(render_result(
                name,
                result.agents_started,
                &result.value,
                max_chars,
            )),
        },
        WorkflowStopReason::Cancelled => JobOutcome {
            status: JobOutcomeStatus::Killed,
            detail: None,
            result: None,
        },
        WorkflowStopReason::Error => JobOutcome {
            status: JobOutcomeStatus::Failed,
            detail: Some(
                result
                    .error
                    .clone()
                    .unwrap_or_else(|| "unknown error".to_string()),
            ),
            result: None,
        },
    }
}

/// Tool output envelope accepted by the declared output schema.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum WorkflowToolOutput {
    /// A background job accepted the workflow run.
    Background {
        /// Registry-issued job id.
        #[serde(rename = "jobId")]
        job_id: crate::units::u035c::types::JobId,
        /// Engine-issued run id.
        #[serde(rename = "runId")]
        run_id: crate::units::u035c::types::WorkflowRunId,
    },
    /// A foreground run completed cleanly.
    Foreground {
        /// Engine-issued run id.
        #[serde(rename = "runId")]
        run_id: crate::units::u035c::types::WorkflowRunId,
        /// Number of accepted `agent()` calls.
        #[serde(rename = "agentsStarted")]
        agents_started: u64,
        /// Script return value.
        result: JsonValue,
    },
}

/// Render a successful output value exactly as the tool's output renderer
/// does for the model.
pub fn render_tool_output(
    args: &WorkflowCallArgs,
    value: &WorkflowToolOutput,
    max_result_chars: usize,
) -> String {
    match value {
        WorkflowToolOutput::Background { job_id, .. } => format!(
            "workflow \"{}\" started in the background as job {}. Its return value arrives with the completion notice; check on it with job_output, stop it with job_kill.",
            args.meta.name, job_id
        ),
        WorkflowToolOutput::Foreground {
            agents_started,
            result,
            ..
        } => render_result(&args.meta.name, *agents_started, result, max_result_chars),
    }
}

/// Registration data produced by the plugin before cross-crate Cordis
/// integration wires it into the tool and system-prompt registries.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkflowToolDefinition {
    /// Model-facing tool name.
    pub name: String,
    /// Exact tool description.
    pub description: &'static str,
    /// Parameter schema DSL.
    pub parameters: Value,
    /// Output schema DSL.
    pub output: Value,
    /// Prompt-section name (`tool:<toolName>`).
    pub prompt_section_name: String,
    /// Exact usage guidance.
    pub prompt_text: String,
    /// Exact retirement text.
    pub prompt_retirement: String,
}

/// Build the complete static registration contract for a resolved config.
pub fn workflow_tool_definition(config: &ResolvedConfig) -> WorkflowToolDefinition {
    WorkflowToolDefinition {
        name: config.tool_name.clone(),
        description: DESCRIPTION,
        parameters: parameters_schema(config.enable_run_in_background),
        output: output_schema(),
        prompt_section_name: format!("tool:{}", config.tool_name),
        prompt_text: system_prompt_text(&config.tool_name),
        prompt_retirement: system_prompt_retirement(&config.tool_name),
    }
}
