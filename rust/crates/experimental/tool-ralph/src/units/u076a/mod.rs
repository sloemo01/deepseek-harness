//! Model-facing foreground Ralph loop contracts and result validation.
//!
//! The workflow engine bridge is intentionally narrow; this unit owns the fixed
//! report schema semantics, round/result validation, bounds, rendering, provider
//! admission rules, and stable error codes that determine externally visible behavior.

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    serde_json, thiserror,
};

pub const PLUGIN_NAME: &str = "tool-ralph";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RalphErrorCode {
    RalphProviderUnavailable,
    RalphProviderUnsupported,
    RalphWorkflowFailed,
    RalphRoundFailed,
    RalphInvalidResult,
}
impl RalphErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RalphProviderUnavailable => "RALPH_PROVIDER_UNAVAILABLE",
            Self::RalphProviderUnsupported => "RALPH_PROVIDER_UNSUPPORTED",
            Self::RalphWorkflowFailed => "RALPH_WORKFLOW_FAILED",
            Self::RalphRoundFailed => "RALPH_ROUND_FAILED",
            Self::RalphInvalidResult => "RALPH_INVALID_RESULT",
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct RalphError {
    pub message: String,
    pub code: RalphErrorCode,
}
impl RalphError {
    pub fn new(message: impl Into<String>, code: RalphErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RalphConfig {
    pub subagent_provider: String,
    pub max_rounds: u64,
    pub max_handoff_chars: usize,
    pub max_result_chars: usize,
}
impl Default for RalphConfig {
    fn default() -> Self {
        Self {
            subagent_provider: "spawn".into(),
            max_rounds: 256,
            max_handoff_chars: 16_384,
            max_result_chars: 16_384,
        }
    }
}
impl RalphConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_rounds == 0 {
            return Err("maxRounds must be a positive safe integer".into());
        }
        if self.max_handoff_chars == 0 {
            return Err("maxHandoffChars must be a positive safe integer".into());
        }
        if self.max_result_chars == 0 {
            return Err("maxResultChars must be a positive safe integer".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RalphRoundStatus {
    Continue,
    Complete,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RalphRoundReport {
    pub status: RalphRoundStatus,
    pub summary: String,
    pub evidence: Vec<String>,
    pub next_steps: Vec<String>,
    pub blocker: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RalphRunStatus {
    Complete,
    Blocked,
    BudgetLimited,
    RoundFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RalphTerminalResult {
    pub status: RalphRunStatus,
    pub rounds_started: u64,
    pub report: Option<RalphRoundReport>,
    pub last_report: Option<RalphRoundReport>,
}

fn normalized_text(value: &str) -> bool {
    !value.is_empty() && value == value.trim()
}
fn normalized_list(values: &[String]) -> bool {
    values.iter().all(|value| normalized_text(value))
}
fn invalid() -> RalphError {
    RalphError::new(
        "Ralph workflow returned a malformed round report",
        RalphErrorCode::RalphInvalidResult,
    )
}

/// Defensively decode one fixed-script report across a provider boundary.
pub fn validate_report(
    report: &RalphRoundReport,
    expected_status: RalphRoundStatus,
    max_chars: usize,
) -> Result<RalphRoundReport, RalphError> {
    if report.status != expected_status
        || !normalized_text(&report.summary)
        || !normalized_list(&report.evidence)
        || !normalized_list(&report.next_steps)
        || report.blocker != report.blocker.trim()
    {
        return Err(invalid());
    }
    match report.status {
        RalphRoundStatus::Continue
            if report.next_steps.is_empty() || !report.blocker.is_empty() =>
        {
            return Err(invalid());
        }
        RalphRoundStatus::Complete
            if report.evidence.is_empty()
                || !report.next_steps.is_empty()
                || !report.blocker.is_empty() =>
        {
            return Err(invalid());
        }
        RalphRoundStatus::Blocked if !normalized_text(&report.blocker) => return Err(invalid()),
        _ => {}
    }
    let serialized = serde_json::to_string(report).expect("report serializes");
    if serialized.len() > max_chars {
        return Err(RalphError::new(
            format!(
                "Ralph round report exceeds maxHandoffChars ({} > {max_chars})",
                serialized.len()
            ),
            RalphErrorCode::RalphInvalidResult,
        ));
    }
    Ok(report.clone())
}

/// Parse a workflow terminal value with exact key/status consistency. serde field
/// names are snake_case in Rust; host workflow JSON uses camelCase and is converted
/// by the narrow bridge before calling this validator.
pub fn validate_terminal_result(
    result: &RalphTerminalResult,
    max_rounds: u64,
    max_handoff_chars: usize,
) -> Result<RalphTerminalResult, RalphError> {
    if result.rounds_started == 0 || result.rounds_started > max_rounds {
        return Err(RalphError::new(
            "Ralph workflow returned a malformed terminal result",
            RalphErrorCode::RalphInvalidResult,
        ));
    }
    match result.status {
        RalphRunStatus::Complete => {
            let report = result.report.as_ref().ok_or_else(|| {
                RalphError::new(
                    "Ralph workflow returned a malformed terminal result",
                    RalphErrorCode::RalphInvalidResult,
                )
            })?;
            validate_report(report, RalphRoundStatus::Complete, max_handoff_chars)?;
        }
        RalphRunStatus::Blocked => {
            let report = result.report.as_ref().ok_or_else(|| {
                RalphError::new(
                    "Ralph workflow returned a malformed terminal result",
                    RalphErrorCode::RalphInvalidResult,
                )
            })?;
            validate_report(report, RalphRoundStatus::Blocked, max_handoff_chars)?;
        }
        RalphRunStatus::BudgetLimited => {
            if result.rounds_started != max_rounds {
                return Err(RalphError::new(
                    "Ralph workflow returned budget-limited before the round limit",
                    RalphErrorCode::RalphInvalidResult,
                ));
            }
            let report = result.report.as_ref().ok_or_else(|| {
                RalphError::new(
                    "Ralph workflow returned a malformed terminal result",
                    RalphErrorCode::RalphInvalidResult,
                )
            })?;
            validate_report(report, RalphRoundStatus::Continue, max_handoff_chars)?;
        }
        RalphRunStatus::RoundFailed => {
            if result.rounds_started == 1 {
                if result.last_report.is_some() {
                    return Err(RalphError::new(
                        "Ralph workflow returned an invalid first-round failure",
                        RalphErrorCode::RalphInvalidResult,
                    ));
                }
            } else {
                let report = result.last_report.as_ref().ok_or_else(|| {
                    RalphError::new(
                        "Ralph workflow returned a round failure without its last handoff",
                        RalphErrorCode::RalphInvalidResult,
                    )
                })?;
                validate_report(report, RalphRoundStatus::Continue, max_handoff_chars)?;
            }
        }
    }
    Ok(result.clone())
}

pub fn resolve_max_rounds(requested: Option<u64>, ceiling: u64) -> Result<u64, String> {
    let value = requested.unwrap_or(ceiling);
    if value == 0 {
        return Err("Ralph maxRounds must be a positive safe integer".into());
    }
    if value > ceiling {
        return Err(format!(
            "Ralph maxRounds {value} exceeds the deployment ceiling {ceiling}"
        ));
    }
    Ok(value)
}

/// Require the configured route to mean a genuinely fresh structured child.
pub fn validate_provider(
    provider_registered: bool,
    output_schema: bool,
    inherits_parent_context: bool,
    name: &str,
) -> Result<(), RalphError> {
    if !provider_registered {
        return Err(RalphError::new(
            format!("Ralph subagent provider \"{name}\" is not registered"),
            RalphErrorCode::RalphProviderUnavailable,
        ));
    }
    if !output_schema {
        return Err(RalphError::new(
            format!("Ralph subagent provider \"{name}\" does not support structured output"),
            RalphErrorCode::RalphProviderUnsupported,
        ));
    }
    if inherits_parent_context {
        return Err(RalphError::new(
            format!(
                "Ralph subagent provider \"{name}\" inherits parent context; Ralph requires a fresh provider"
            ),
            RalphErrorCode::RalphProviderUnsupported,
        ));
    }
    Ok(())
}

pub const TRUNCATION_NOTICE: &str = "\n… [truncated]";

/// Bound complete parent-facing text, including its envelope and truncation marker.
pub fn bound_result(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= TRUNCATION_NOTICE.chars().count() {
        return TRUNCATION_NOTICE.chars().take(max_chars).collect();
    }
    let keep = max_chars - TRUNCATION_NOTICE.chars().count();
    format!(
        "{}{}",
        text.chars().take(keep).collect::<String>(),
        TRUNCATION_NOTICE
    )
}

/// Render the fixed terminal envelope without presenting self-report as certification.
pub fn render_result(result: &RalphTerminalResult, max_chars: usize) -> String {
    let rounds = format!(
        "{} round{}",
        result.rounds_started,
        if result.rounds_started == 1 { "" } else { "s" }
    );
    let report = result.report.as_ref().or(result.last_report.as_ref());
    let report_json = report
        .map(|r| serde_json::to_string_pretty(r).expect("report serializes"))
        .unwrap_or_default();
    let text = match result.status {
        RalphRunStatus::Complete => format!(
            "Ralph worker reported completion after {rounds}.\nFinal report:\n{report_json}"
        ),
        RalphRunStatus::Blocked => {
            format!("Ralph worker reported a blocker after {rounds}.\nFinal report:\n{report_json}")
        }
        RalphRunStatus::BudgetLimited => format!(
            "Ralph reached its {rounds} limit; the worker reported work remaining.\nFinal report:\n{report_json}"
        ),
        RalphRunStatus::RoundFailed => return render_round_failure(result, max_chars),
    };
    bound_result(&text, max_chars)
}

/// Render an ordinary child failure with the most recent durable handoff.
pub fn render_round_failure(result: &RalphTerminalResult, max_chars: usize) -> String {
    let header = format!(
        "Ralph round {} child failed before producing a structured report.",
        result.rounds_started
    );
    let text = match &result.last_report {
        None => format!("{header}\nNo previous handoff was available."),
        Some(report) => format!(
            "{header}\nLast successful handoff:\n{}",
            serde_json::to_string_pretty(report).expect("report serializes")
        ),
    };
    bound_result(&text, max_chars)
}

/// The opening of the fixed orchestration prompt. The complete executable workflow
/// script remains in the workflow bridge; these constants are the model-visible
/// pieces that constrain every round and are asserted by integration tests.
pub const RALPH_WORKER_INTRO: &str = "You are one fresh worker in a foreground Ralph loop. You receive no parent conversation and no prior child session. Do not call the ralph tool: this round already is its worker.";
pub const RALPH_FIRST_HANDOFF: &str = "(none — this is the first round)";
pub const RALPH_META_NAME: &str = "ralph-loop";
pub const RALPH_META_DESCRIPTION: &str =
    "Iterate toward one objective with a fresh child and bounded structured handoff per round.";
pub const RALPH_PHASE_TITLE: &str = "Fresh-agent rounds";

/// JSON schema of the structured report exposed to the fresh child.
pub fn report_schema() -> serde_json::Value {
    serde_json::json!({
        "type":"object",
        "properties":{
            "status":{"type":"string","enum":["continue","complete","blocked"]},
            "summary":{"type":"string"},
            "evidence":{"type":"array","items":{"type":"string"}},
            "nextSteps":{"type":"array","items":{"type":"string"}},
            "blocker":{"type":"string"}
        },
        "required":["status","summary","evidence","nextSteps","blocker"],
        "additionalProperties":false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn truncation_bounds_complete_text() {
        assert_eq!(bound_result("abcdefghij", 5), "abcde".len(), 5);
        assert!(bound_result("abcdefghij", 8).chars().count() <= 8);
    }
}
