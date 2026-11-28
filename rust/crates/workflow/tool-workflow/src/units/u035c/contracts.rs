//! Model-facing workflow-tool contract: exact text, schemas, presentation,
//! rendering, and outcome mapping.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Map, Number, Value, json};

use crate::units::u035c::types::{
    Config, JobOutcome, JobOutcomeStatus, JsonValue, ResolvedConfig, WorkflowCallArgs,
    WorkflowError, WorkflowResult, WorkflowStopReason, WorkflowToolError,
};

/// Cordis plugin export name.
pub const NAME: &str = "tool-workflow";
/// Cordis injected services, in declaration order.
pub const INJECT: [&str; 3] = ["tools", "workflowEngine", "systemPrompt"];
/// Job kind contributed to the job-kind map by this plugin.
pub const JOB_KIND_WORKFLOW: &str = "workflow";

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
    let call_args = serde_json::from_value::<WorkflowCallArgs>(args.clone()).ok()?;
    Some(present_workflow_call(&call_args))
}

/// The completed-state card: keep the pending generic card and ignore both
/// the original args and result, exactly as the TypeScript presenter does.
pub fn present_workflow_result<R>(_args: &WorkflowCallArgs, _result: &R) -> ToolResultView {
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
    let rendered = js_json_stringify_pretty(value);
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

/// Serialize as `JSON.stringify(value, null, 2)`. Besides whitespace this
/// preserves JavaScript number rendering (`1.0` as `1`, `-0` as `0`, and the
/// ECMAScript exponent thresholds) and object-key ordering (array-index keys
/// numerically first, then remaining string keys in iteration order). The
/// final application enables `serde_json/preserve_order`, making that
/// iteration order the original insertion order.
pub fn js_json_stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    write_js_json_pretty(value, 0, &mut out);
    out
}

fn write_js_json_pretty(value: &Value, level: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&js_number(number)),
        Value::String(text) => write_js_string(text, out),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for item in items {
                out.push('\n');
                indent(level + 1, out);
                write_js_json_pretty(item, level + 1, out);
                out.push(',');
            }
            out.pop();
            out.push('\n');
            indent(level, out);
            out.push(']');
        }
        Value::Object(fields) => {
            if fields.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (key, item) in js_object_entries(fields) {
                out.push('\n');
                indent(level + 1, out);
                write_js_string(key, out);
                out.push_str(": ");
                write_js_json_pretty(item, level + 1, out);
                out.push(',');
            }
            out.pop();
            out.push('\n');
            indent(level, out);
            out.push('}');
        }
    }
}

fn indent(level: usize, out: &mut String) {
    out.extend(std::iter::repeat_n(' ', level * 2));
}

fn js_object_entries(fields: &Map<String, Value>) -> Vec<(&str, &Value)> {
    let mut indexed: Vec<(u32, &str, &Value)> = Vec::new();
    let mut ordinary: Vec<(&str, &Value)> = Vec::new();
    for (key, value) in fields {
        if let Some(index) = js_array_index_key(key) {
            indexed.push((index, key, value));
        } else {
            ordinary.push((key, value));
        }
    }
    indexed.sort_by_key(|(index, _, _)| *index);
    indexed
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .chain(ordinary)
        .collect()
}

fn js_array_index_key(key: &str) -> Option<u32> {
    if key.is_empty() || key == "4294967295" || (key.len() > 1 && key.starts_with('0')) {
        return None;
    }
    let index = key.parse::<u32>().ok()?;
    if index.to_string() == key {
        Some(index)
    } else {
        None
    }
}

fn write_js_string(text: &str, out: &mut String) {
    out.push_str(&serde_json::to_string(text).expect("string serialization is infallible"));
}

/// Number text as JavaScript renders the IEEE-754 double for this JSON number.
fn js_number(number: &Number) -> String {
    const SAFE: u64 = 1 << 53;
    if let Some(value) = number.as_u64().filter(|value| *value <= SAFE) {
        return value.to_string();
    }
    if let Some(value) = number.as_i64().filter(|value| value.unsigned_abs() <= SAFE) {
        return value.to_string();
    }
    js_double(number.as_f64().unwrap_or(f64::NAN))
}

fn js_double(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let formatted = format!("{:e}", value.abs());
    let (mantissa, exponent) = formatted
        .split_once('e')
        .expect("exponent formatting always contains 'e'");
    let exponent: i32 = exponent.parse().expect("exponent is an integer");
    let digits: String = mantissa
        .chars()
        .filter(|character| *character != '.')
        .collect();
    let digit_count = digits.len() as i32;
    let decimal_position = exponent + 1;
    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }
    if digit_count <= decimal_position && decimal_position <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n(
            '0',
            (decimal_position - digit_count) as usize,
        ));
    } else if 0 < decimal_position && decimal_position <= 21 {
        out.push_str(&digits[..decimal_position as usize]);
        out.push('.');
        out.push_str(&digits[decimal_position as usize..]);
    } else if -6 < decimal_position && decimal_position <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-decimal_position) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if digit_count > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if decimal_position > 0 { '+' } else { '-' });
        out.push_str(&(decimal_position - 1).abs().to_string());
    }
    out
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
            exit_code: None,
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
            exit_code: None,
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
            exit_code: None,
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

/// One text content block produced by the output renderer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ContentBlock {
    /// Plain model-visible text.
    Text {
        /// Exact rendered text.
        text: String,
    },
}

/// Render output in the exact content-block envelope returned by the
/// TypeScript `output.render` callback.
pub fn render_tool_output_blocks(
    args: &WorkflowCallArgs,
    value: &WorkflowToolOutput,
    max_result_chars: usize,
) -> Vec<ContentBlock> {
    vec![ContentBlock::Text {
        text: render_tool_output(args, value, max_result_chars),
    }]
}

/// Validate model-generated arguments against the workflow tool's parameter
/// schema at the JSON parser boundary. Violations use the same path-qualified
/// wording as the shared tool schema validator; undeclared root properties
/// are allowed because the parameter root is implicitly open.
pub fn validate_workflow_call_args(args: &Value, enable_run_in_background: bool) -> Vec<String> {
    let Some(object) = args.as_object() else {
        return vec!["\"arguments\" must be an object".to_string()];
    };
    let mut violations = Vec::new();
    for key in ["script", "meta"] {
        if !object.contains_key(key) {
            violations.push(format!("missing required property \"{key}\""));
        }
    }
    if let Some(script) = object.get("script") {
        if !script.is_string() {
            violations.push("\"script\" must be a string".to_string());
        }
    }
    if let Some(meta) = object.get("meta") {
        validate_meta(meta, &mut violations);
    }
    if let Some(workflow_args) = object.get("args") {
        if !workflow_args.is_object() {
            violations.push("\"args\" must be an object".to_string());
        }
    }
    if enable_run_in_background
        && let Some(run_in_background) = object.get("run_in_background")
        && !run_in_background.is_boolean()
    {
        violations.push("\"run_in_background\" must be a boolean".to_string());
    }
    violations
}

fn validate_meta(meta: &Value, violations: &mut Vec<String>) {
    let Some(object) = meta.as_object() else {
        violations.push("\"meta\" must be an object".to_string());
        return;
    };
    for key in ["name", "description"] {
        if !object.contains_key(key) {
            violations.push(format!("missing required property \"meta.{key}\""));
        }
    }
    for key in ["name", "description", "whenToUse"] {
        if let Some(value) = object.get(key)
            && !value.is_string()
        {
            violations.push(format!("\"meta.{key}\" must be a string"));
        }
    }
    if let Some(phases) = object.get("phases") {
        validate_phases(phases, violations);
    }
}

fn validate_phases(phases: &Value, violations: &mut Vec<String>) {
    let Some(items) = phases.as_array() else {
        violations.push("\"meta.phases\" must be an array".to_string());
        return;
    };
    for (index, item) in items.iter().enumerate() {
        let path = format!("meta.phases[{index}]");
        let Some(object) = item.as_object() else {
            violations.push(format!("\"{path}\" must be an object"));
            continue;
        };
        if !object.contains_key("title") {
            violations.push(format!("missing required property \"{path}.title\""));
        }
        for key in ["title", "detail", "provider", "model"] {
            if let Some(value) = object.get(key)
                && !value.is_string()
            {
                violations.push(format!("\"{path}.{key}\" must be a string"));
            }
        }
    }
}

/// Parse validated model-generated arguments into the typed call shape.
pub fn parse_workflow_call_args(
    args: Value,
    enable_run_in_background: bool,
) -> Result<WorkflowCallArgs, WorkflowToolError> {
    let violations = validate_workflow_call_args(&args, enable_run_in_background);
    if !violations.is_empty() {
        return Err(WorkflowToolError::InvalidArgs { violations });
    }
    serde_json::from_value(args).map_err(|error| WorkflowToolError::InvalidArgs {
        violations: vec![error.to_string()],
    })
}

/// JSON-shaped description of the deployment config schema, including the
/// source schema defaults. This is documentation/validation metadata; typed
/// Rust consumers use `ResolvedConfig::resolve`.
pub fn config_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "toolName": { "type": "string", "default": "workflow" },
            "maxResultChars": { "type": "integer", "minimum": 1, "default": 50000 },
            "enableRunInBackground": { "type": "boolean", "default": true },
        },
    })
}

/// Validate and resolve deployment config supplied as JSON. Unknown object
/// properties are ignored, matching the source schema object's projection;
/// present fields must have their declared types and `maxResultChars` must be
/// a positive integer.
pub fn parse_config(args: &Value) -> Result<ResolvedConfig, Vec<String>> {
    let Some(object) = args.as_object() else {
        return Err(vec!["config must be an object".to_string()]);
    };
    let mut violations = Vec::new();
    if let Some(tool_name) = object.get("toolName")
        && !tool_name.is_string()
    {
        violations.push("toolName must be a string".to_string());
    }
    if let Some(max_chars) = object.get("maxResultChars") {
        match max_chars.as_u64() {
            Some(value) if value >= 1 => {}
            _ => {
                violations.push("maxResultChars must be a natural number of at least 1".to_string())
            }
        }
    }
    if let Some(enabled) = object.get("enableRunInBackground")
        && !enabled.is_boolean()
    {
        violations.push("enableRunInBackground must be a boolean".to_string());
    }
    if !violations.is_empty() {
        return Err(violations);
    }
    let config: Config = serde_json::from_value(args.clone())
        .map_err(|error| vec![format!("config could not be decoded: {error}")])?;
    ResolvedConfig::resolve(&config).map_err(|message| vec![message])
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
