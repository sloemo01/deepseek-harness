//! Tool surface of `index.ts`: names, descriptions, parameter and output
//! schemas, output rendering, call presentation, and argument validation —
//! all verbatim.

use dsh_prelude::serde_json::{Value, json};

use super::render::{PublicJobSnapshot, status_line_of};

/// `job_output` name.
pub const JOB_OUTPUT: &str = "job_output";
/// `job_list` name.
pub const JOB_LIST: &str = "job_list";
/// `job_kill` name.
pub const JOB_KILL: &str = "job_kill";

/// `job_output` description, verbatim.
pub const JOB_OUTPUT_DESCRIPTION: &str = "Read a background job: output since the previous read for stream jobs, or the result of a finished final-output job.";
/// `job_list` description, verbatim.
pub const JOB_LIST_DESCRIPTION: &str =
    "List your background jobs (running and finished) with their ids, kinds, and statuses.";
/// `job_kill` description, verbatim.
pub const JOB_KILL_DESCRIPTION: &str = "Request cancellation of a running background job.";

/// The system prompt section name.
pub const SYSTEM_PROMPT_SECTION: &str = "tool:jobs";
/// The system prompt section ordering key.
pub const SYSTEM_PROMPT_ORDER_KEY: &str = "TOOL_JOBS";
/// Cross-call guidance text, verbatim.
pub const SYSTEM_PROMPT_TEXT: &str = "Track every background job id you start. You are notified in-session when a job finishes — do not busy-poll or sleep on one; keep working on independent steps and do not duplicate a running job's work. Before giving a final answer, collect every still-relevant job with job_output (set wait: true only when you are genuinely blocked on it), and job_kill jobs that stopped mattering.";
/// Retirement text of the section, verbatim.
pub const SYSTEM_PROMPT_RETIREMENT: &str =
    "The background-job tools are no longer available. Their guidance no longer applies.";

/// Shared schema for job-control outputs (`PUBLIC_JOB_SCHEMA`).
pub fn public_job_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "id": { "type": "string", "required": true },
            "kind": { "type": "string", "required": true },
            "label": { "type": "string", "required": true },
            "status": {
                "type": "string",
                "required": true,
                "enum": ["running", "stopping", "completed", "killed", "failed"],
            },
            "detail": { "type": "string" },
            "startedAt": { "type": "integer", "required": true },
            "finishedAt": { "type": "integer" },
        },
    })
}

/// `job_output` parameter spec, verbatim.
pub fn job_output_parameters() -> Value {
    json!({
        "job_id": { "type": "string", "required": true, "description": "Job id returned by the tool that started the background work." },
        "wait": { "type": "boolean", "description": "Block until the job finishes or the timeout expires; a timed-out wait leaves the job running. Defaults to false." },
        "timeout_ms": { "type": "number", "description": "Max wait in milliseconds with wait: true. Defaults to and is capped by configuration." },
    })
}

/// `job_list` parameter spec (empty), verbatim.
pub fn job_list_parameters() -> Value {
    json!({})
}

/// `job_kill` parameter spec, verbatim.
pub fn job_kill_parameters() -> Value {
    json!({
        "job_id": { "type": "string", "required": true, "description": "Job id returned by the tool that started the background work." },
        "reason": { "type": "string", "description": "Optional short reason, recorded in the log and forwarded to the job." },
    })
}

/// `job_output` output schema, verbatim.
pub fn job_output_output_schema() -> Value {
    let mut job = public_job_schema();
    job["required"] = json!(true);
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "text": { "type": "string", "required": true },
            "job": job,
        },
    })
}

/// `job_list` output schema, verbatim.
pub fn job_list_output_schema() -> Value {
    json!({
        "type": "array",
        "items": public_job_schema(),
    })
}

/// `job_kill` output schema, verbatim.
pub fn job_kill_output_schema() -> Value {
    let mut job = public_job_schema();
    job["required"] = json!(true);
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "outcome": {
                "type": "string",
                "required": true,
                "enum": ["cancellation-requested", "already-finished"],
            },
            "job": job,
        },
    })
}

/// Render one `job_output` value exactly as its output renderer does.
pub fn render_job_output_output(text: &str, job: &PublicJobSnapshot) -> Vec<Value> {
    let body = if text.is_empty() {
        "(no new output)"
    } else {
        text
    };
    let separator = if body.ends_with('\n') { "" } else { "\n" };
    vec![json!({
        "type": "text",
        "text": format!("{body}{separator}{}", status_line_of(job)),
    })]
}

/// Render one `job_list` value exactly as its output renderer does.
pub fn render_job_list_output(jobs: &[PublicJobSnapshot]) -> Vec<Value> {
    let text = if jobs.is_empty() {
        "(no background jobs)".to_string()
    } else {
        jobs.iter()
            .map(|job| {
                format!(
                    "{} [{}] {} — {}",
                    job.id,
                    job.kind,
                    job.status.as_str(),
                    job.label
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    vec![json!({ "type": "text", "text": text })]
}

/// `job_kill` outcome values, verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillOutcome {
    CancellationRequested,
    AlreadyFinished,
}

impl KillOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CancellationRequested => "cancellation-requested",
            Self::AlreadyFinished => "already-finished",
        }
    }
}

/// Render one `job_kill` value exactly as its output renderer does.
pub fn render_job_kill_output(outcome: KillOutcome, job: &PublicJobSnapshot) -> Vec<Value> {
    let text = match outcome {
        KillOutcome::AlreadyFinished => {
            format!(
                "job {} had already finished {}",
                job.id,
                status_line_of(job)
            )
        }
        KillOutcome::CancellationRequested => {
            format!("requested cancellation of job {}", job.id)
        }
    };
    vec![json!({ "type": "text", "text": text })]
}

/// Pending presentation shared by the three generic job controls.
pub fn present_job_call(title: &str, kind: &str, raw_input: Option<&str>) -> Value {
    let mut view = json!({ "card": "generic", "title": title, "kind": kind });
    if let Some(raw_input) = raw_input {
        view["rawInput"] = json!(raw_input);
    }
    view
}

/// `job_output` call presentation.
pub fn present_job_output_call(job_id: &str) -> Value {
    present_job_call(
        &format!("Read output from background job {job_id}"),
        "read",
        Some(job_id),
    )
}

/// `job_list` call presentation.
pub fn present_job_list_call() -> Value {
    present_job_call("List background jobs", "read", None)
}

/// `job_kill` call presentation.
pub fn present_job_kill_call(job_id: &str) -> Value {
    present_job_call(
        &format!("Kill background job {job_id}"),
        "execute",
        Some(job_id),
    )
}

/// An argument-validation failure raised the way `ToolArgsError` raises it:
/// a list of model-facing messages.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolArgsError(pub Vec<String>);

impl std::fmt::Display for ToolArgsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.join("; "))
    }
}

impl std::error::Error for ToolArgsError {}

/// Validate the non-empty constraint that ParameterSchemaSpec cannot express.
pub fn validate_job_id(value: &str) -> Result<String, ToolArgsError> {
    if value.is_empty() {
        return Err(ToolArgsError(vec![format!(
            "invalid job_id: expected a non-empty string, got {}",
            json!(value)
        )]));
    }
    Ok(value.to_string())
}

/// Validate `timeout_ms` exactly as `job_output` does.
pub fn validate_timeout_ms(value: Option<f64>) -> Result<(), ToolArgsError> {
    if let Some(timeout) = value {
        if !timeout.is_finite() || timeout <= 0.0 {
            return Err(ToolArgsError(vec![format!(
                "invalid timeout_ms: expected a positive number of milliseconds, got {}",
                js_json_number(timeout)
            )]));
        }
    }
    Ok(())
}

/// `JSON.stringify` of one number: integers without a decimal point,
/// non-finite values as `null`.
fn js_json_number(value: f64) -> String {
    if !value.is_finite() {
        return "null".to_string();
    }
    super::js_number(value)
}

/// The detail suffix a user-steered wait reports beside a still-running job.
pub const RELEASED_BY_USER_STEERED: &str = "user steered";

/// Merge the interruption explanation into the job detail, exactly as the
/// `job_output` result path does: the model sees why a running job came back
/// early beside its unchanged progress line.
pub fn merge_released_detail(job: &mut PublicJobSnapshot, released_by: &str) {
    use super::JobStatus;
    if job.status == JobStatus::Running || job.status == JobStatus::Stopping {
        job.detail = Some(match &job.detail {
            None => released_by.to_string(),
            Some(detail) => format!("{detail}; {released_by}"),
        });
    }
}

/// The producer's cap for the job a `job_output` or `job_kill` call names,
/// when it is visible to the caller (`visibleOutputLimit`).
pub fn visible_output_limit<'a>(
    tool_name: &str,
    job_id: Option<&str>,
    list: impl FnOnce() -> Vec<super::JobView> + 'a,
) -> Option<u64> {
    if tool_name != JOB_OUTPUT && tool_name != JOB_KILL {
        return None;
    }
    let job_id = job_id?;
    if job_id.is_empty() {
        return None;
    }
    list()
        .into_iter()
        .find(|job| job.id == job_id)?
        .output_limit_bytes
}

/// The name this plugin attaches as the jobs controller (`ctx.jobs.attachController`).
pub const CONTROLLER_NAME: &str = "tool-jobs";

/// The two-step outputLimit capture of `finalizeContent`: the `tools/pre-execute`
/// hook records the producer cap for the execution, and finalize consumes it,
/// falling back to a fresh lookup when the hook never ran (the `outputLimits`
/// WeakMap of the TypeScript original, keyed by execution rather than global).
#[derive(Debug, Default)]
pub struct OutputLimitCapture {
    captured: Option<u64>,
}

impl OutputLimitCapture {
    /// `tools/pre-execute`: record the cap visible at dispatch time.
    pub fn pre_execute(&mut self, max_bytes: Option<u64>) {
        if let Some(max_bytes) = max_bytes {
            self.captured = Some(max_bytes);
        }
    }

    /// The cap for finalize: the captured value, or a fresh lookup. Consumes
    /// the capture exactly once, like the WeakMap delete.
    pub fn finalize_cap(&mut self, fresh_lookup: Option<u64>) -> Option<u64> {
        let captured = self.captured.take();
        captured.or(fresh_lookup)
    }
}

/// The complete `finalizeContent` for `job_output` and `job_kill`: bound the
/// result to the producer cap, preserving the output/status split of a
/// `job_output` success whose default rendering is intact. `value_text` and
/// `value_job` are the schema-validated result value of a `job_output`
/// success; pass `None` for an error result or a `job_kill` call.
pub fn finalize_job_content(
    tool_name: &str,
    is_error: bool,
    value: Option<(&str, &super::render::PublicJobSnapshot)>,
    result_content: &[Value],
    max_bytes: Option<u64>,
) -> Option<Vec<Value>> {
    let max_bytes = max_bytes? as usize;
    if tool_name == JOB_OUTPUT && !is_error {
        if let Some((text, job)) = value {
            return super::notice::finalize_job_output_content(
                text,
                job,
                result_content,
                max_bytes,
            );
        }
    }
    super::notice::bound_single_text(result_content, max_bytes)
}
