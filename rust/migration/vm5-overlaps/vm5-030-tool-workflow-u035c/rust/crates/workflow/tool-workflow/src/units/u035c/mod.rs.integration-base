//! The model-facing `workflow` tool: run a JavaScript orchestration script
//! that fans out subagents, and return the script's final value.
//!
//! Rust port of `packages/workflow/tool-workflow/src/index.ts` and
//! `record.ts`. The tool owns the model-facing schema and run lifecycle;
//! script parsing, execution, caps, and cancellation live behind the
//! workflow engine seam. Foreground execution awaits `run.result` and always
//! disposes the run; non-completed reasons become tool errors.
//! `run_in_background: true` registers the run as an owned job instead.
//!
//! Cross-lane facades: [`ToolWorkflowEngine`] narrows the engine;
//! [`ToolWorkflowJobs`] narrows the job registry; the integration layer
//! wires the durable record events (`tool-workflow/run-start` family).

use dsh_prelude::serde_json::{self, Value};

/// Cordis plugin identity.
pub const NAME: &str = "tool-workflow";

/// The script-authoring contract, embedded in the tool description.
pub const DESCRIPTION: &str = "Run a JavaScript workflow script that orchestrates subagents at scale. Use this for work that fans out across many independent pieces — an audit over many files, a migration, multi-angle research, adversarial verification of findings — where you write the orchestration as a script instead of delegating turn by turn.\n\nScript-body hooks:\n- `agent(prompt, opts?): Promise<any>` — run one subagent to completion. Without `opts.schema` it resolves to the child's final text; with `opts.schema` (an object-rooted JSON Schema using ONLY type/properties/required/additionalProperties/items/enum/const/oneOf) it resolves to the validated object. Resolves `null` when the child fails (filter with `.filter(Boolean)`). Other opts: `label` (display), `phase` (progress group), and independent `provider`/`model` LLM target overrides.\n- `pipeline(items, ...stages): Promise<any[]>` — run each item through the stages independently with NO barrier between stages (prefer this for multi-stage work). Each stage receives `(prev, item, index)`. A stage throw drops that ITEM to `null` and skips its remaining stages.\n- `parallel(thunks): Promise<any[]>` — run zero-argument functions concurrently and await ALL of them (a barrier; use only when a stage genuinely needs every prior result together). A throwing thunk resolves to `null`.\n- `phase(title)` — start a progress phase; `log(message)` — narrate progress; `args` — the tool call's `args` input, verbatim.\n\nMisused hooks (bad arguments, unknown options, unsupported schemas, tripped caps) end the whole script instead of producing `null`. The script has no filesystem, network, timer, or Node.js APIs; the agents do the work.";

/// Config: the model-facing tool name plus result rendering caps.
#[derive(Debug, Clone)]
pub struct ToolWorkflowConfig {
    pub tool_name: String,
    pub max_result_chars: u64,
    pub enable_run_in_background: bool,
}

impl Default for ToolWorkflowConfig {
    fn default() -> Self {
        Self {
            tool_name: "workflow".to_string(),
            max_result_chars: 50_000,
            enable_run_in_background: true,
        }
    }
}

impl ToolWorkflowConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_result_chars < 1 {
            return Err("maxResultChars must be a positive integer".to_string());
        }
        Ok(())
    }
}

/// Why a run settled, mirrored from the engine seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolWorkflowStopReason {
    Completed,
    Cancelled,
    Error,
}

/// A settled run's outcome, mirrored from the seam.
#[derive(Debug, Clone)]
pub struct ToolWorkflowResult {
    pub value: Value,
    pub stop_reason: ToolWorkflowStopReason,
    pub error: Option<String>,
    pub error_code: Option<String>,
    pub agents_started: u64,
}

/// A non-`completed` stop reason means the script did not finish cleanly.
pub fn stop_reason_error(result: &ToolWorkflowResult) -> Option<(String, String)> {
    match result.stop_reason {
        ToolWorkflowStopReason::Completed => None,
        ToolWorkflowStopReason::Cancelled => Some((
            format!(
                "workflow run was cancelled{}",
                result
                    .error
                    .as_ref()
                    .map_or(String::new(), |error| format!(" ({error})"))
            ),
            "CANCELLED".to_string(),
        )),
        ToolWorkflowStopReason::Error => Some((
            format!(
                "workflow run failed: {}",
                result.error.as_deref().unwrap_or("unknown error")
            ),
            result
                .error_code
                .clone()
                .unwrap_or_else(|| "RUN_FAILED".to_string()),
        )),
    }
}

/// Render the run's outcome text: the meta name, agent count, and the JSON
/// value (capped).
pub fn render_result(name: &str, agents_started: u64, value: &Value, max_chars: u64) -> String {
    let rendered = serde_json::to_string_pretty(value).expect("serialization is total");
    let clipped = if rendered.len() as u64 > max_chars {
        format!(
            "{}\n… [truncated: {} more characters]",
            &rendered[..max_chars as usize],
            rendered.len() as u64 - max_chars
        )
    } else {
        rendered
    };
    let plural = if agents_started == 1 { "" } else { "s" };
    format!(
        "workflow \"{name}\" completed ({agents_started} agent{plural}).\nReturn value:\n{clipped}"
    )
}

/// Job outcome vocabulary mirrored from the jobs seam.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolWorkflowJobOutcome {
    pub status: String,
    pub detail: Option<String>,
    pub result: Option<String>,
}

/// Map a settled background run onto the job outcome vocabulary. A
/// completed run carries the rendered return value as the job's result; a
/// cancelled run leaves the detail to the registry's kill-reason merge; an
/// errored run fails with the script's failure message.
pub fn job_outcome_of(
    result: &ToolWorkflowResult,
    name: &str,
    max_chars: u64,
) -> ToolWorkflowJobOutcome {
    match result.stop_reason {
        ToolWorkflowStopReason::Completed => ToolWorkflowJobOutcome {
            status: "completed".to_string(),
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
        ToolWorkflowStopReason::Cancelled => ToolWorkflowJobOutcome {
            status: "killed".to_string(),
            detail: None,
            result: None,
        },
        ToolWorkflowStopReason::Error => ToolWorkflowJobOutcome {
            status: "failed".to_string(),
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

/// Narrow engine facade.
pub trait ToolWorkflowEngine: Send + Sync {
    fn start(
        &self,
        script: &str,
        meta: &Value,
        args: Option<&Value>,
    ) -> Result<ToolWorkflowRunHandle, String>;
}

/// The live-run handle the engine returns.
pub struct ToolWorkflowRunHandle {
    pub id: String,
    pub name: String,
}

/// Narrow jobs facade for background registration.
pub trait ToolWorkflowJobs: Send + Sync {
    fn available(&self) -> bool;
}

/// Validate one tool call's meta block shape before the engine sees it.
pub fn validate_meta(meta: &Value) -> Result<(), String> {
    let Some(record) = meta.as_object() else {
        return Err("meta must be an object".to_string());
    };
    if record
        .get("name")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("meta.name must be a non-empty string".to_string());
    }
    if record
        .get("description")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err("meta.description must be a non-empty string".to_string());
    }
    Ok(())
}

/// The pending-state card title: a generic card titled by the workflow's
/// meta name.
pub fn present_workflow_call(meta_name: &str) -> String {
    format!("workflow: {meta_name}")
}

/// Whether `run_in_background` may be honored; disabled calls are rejected.
pub fn check_background_enabled(enabled: bool, requested: bool) -> Result<(), String> {
    if requested && !enabled {
        return Err("run_in_background is disabled in this composition".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn render_result_is_exact() {
        let text = render_result("audit", 3, &json!({ "ok": true }), 50_000);
        assert!(text.starts_with("workflow \"audit\" completed (3 agents).\nReturn value:\n"));
        assert!(text.contains("\"ok\": true"));
        let singular = render_result("audit", 1, &json!(null), 50_000);
        assert!(singular.contains("(1 agent)."));
        // Truncation.
        let long = render_result("audit", 1, &json!("x".repeat(200)), 50);
        assert!(long.contains("… [truncated: "));
    }

    #[test]
    fn stop_reasons_map_to_errors() {
        let completed = ToolWorkflowResult {
            value: json!(null),
            stop_reason: ToolWorkflowStopReason::Completed,
            error: None,
            error_code: None,
            agents_started: 0,
        };
        assert!(stop_reason_error(&completed).is_none());
        let cancelled = ToolWorkflowResult {
            stop_reason: ToolWorkflowStopReason::Cancelled,
            error: Some("user".to_string()),
            ..completed.clone()
        };
        let (message, code) = stop_reason_error(&cancelled).expect("error");
        assert_eq!(message, "workflow run was cancelled (user)");
        assert_eq!(code, "CANCELLED");
    }

    #[test]
    fn job_outcome_mapping() {
        let result = ToolWorkflowResult {
            value: json!({"a": 1}),
            stop_reason: ToolWorkflowStopReason::Completed,
            error: None,
            error_code: None,
            agents_started: 2,
        };
        let outcome = job_outcome_of(&result, "audit", 50_000);
        assert_eq!(outcome.status, "completed");
        assert_eq!(outcome.detail.as_deref(), Some("2 agents"));
        assert!(
            outcome
                .result
                .expect("result")
                .starts_with("workflow \"audit\" completed")
        );
        let killed = job_outcome_of(
            &ToolWorkflowResult {
                stop_reason: ToolWorkflowStopReason::Cancelled,
                ..result.clone()
            },
            "audit",
            50_000,
        );
        assert_eq!(killed.status, "killed");
        assert!(killed.detail.is_none());
    }
}
