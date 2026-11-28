//! Profile-owned Timeline configuration and validation.

use serde::{Deserialize, Serialize};

use super::error::{TimelineResult, invalid};
use super::periods::valid_report_periods;
use super::policy::{
    DEFAULT_REPORT_CADENCE, Language, MINUTE_MS, OutputLanguage, PROMPT_LIMIT, app_language,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(rename = "reportsEnabled")]
    pub reports_enabled: bool,
    #[serde(rename = "intervalMs")]
    pub interval_ms: f64,
    #[serde(rename = "rollupFactors")]
    pub rollup_factors: Vec<f64>,
    pub language: Language,
    #[serde(rename = "uiLanguage")]
    pub ui_language: OutputLanguage,
    #[serde(rename = "progressDecimals")]
    pub progress_decimals: u8,
    #[serde(rename = "segmentedProgress")]
    pub segmented_progress: bool,
    #[serde(rename = "allowTodo")]
    pub allow_todo: bool,
    #[serde(rename = "autoOpenSidebar")]
    pub auto_open_sidebar: bool,
    #[serde(rename = "reminderIterations")]
    pub reminder_iterations: u64,
    #[serde(rename = "maxTasks")]
    pub max_tasks: usize,
    #[serde(rename = "maxTrees")]
    pub max_trees: usize,
    #[serde(rename = "maxConcurrent")]
    pub max_concurrent: usize,
    #[serde(rename = "timeoutMs")]
    pub timeout_ms: u64,
    #[serde(rename = "maxResponseBytes")]
    pub max_response_bytes: usize,
    #[serde(rename = "taskPrompt")]
    pub task_prompt: String,
    #[serde(rename = "summaryPrompt")]
    pub summary_prompt: String,
    #[serde(rename = "levelPrompts")]
    pub level_prompts: Vec<String>,
    #[serde(rename = "reportMaxTokens")]
    pub report_max_tokens: u32,
    #[serde(
        rename = "reportReasoningEffort",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub report_reasoning_effort: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            reports_enabled: true,
            interval_ms: DEFAULT_REPORT_CADENCE.interval_ms,
            rollup_factors: DEFAULT_REPORT_CADENCE
                .rollup_factors
                .iter()
                .map(|factor| f64::from(*factor))
                .collect(),
            language: Language::Ui,
            ui_language: OutputLanguage::En,
            progress_decimals: 2,
            segmented_progress: true,
            allow_todo: false,
            auto_open_sidebar: true,
            reminder_iterations: 24,
            max_tasks: 500,
            max_trees: 30,
            max_concurrent: 2,
            timeout_ms: 120_000,
            max_response_bytes: 65_536,
            task_prompt: String::new(),
            summary_prompt: default_summary_prompt(),
            level_prompts: vec![],
            report_max_tokens: 4096,
            report_reasoning_effort: None,
        }
    }
}

impl Config {
    pub fn validate(&self) -> TimelineResult<()> {
        if self.interval_ms < MINUTE_MS || self.interval_ms > 86_400_000.0 {
            return Err(invalid("intervalMs", "must be one minute to one day"));
        }
        if self.rollup_factors.len() > 4
            || self
                .rollup_factors
                .iter()
                .any(|factor| *factor <= 1.0 || *factor > 10080.0)
        {
            return Err(invalid(
                "rollupFactors",
                "must contain at most four increasing factors above 1",
            ));
        }
        // Validate with the actual vector rather than a fixed-size compatibility facade.
        let mut periods = vec![self.interval_ms];
        let mut period = self.interval_ms;
        for factor in &self.rollup_factors {
            period = (period * factor).round();
            periods.push(period);
        }
        if !valid_report_periods(&periods) {
            return Err(invalid(
                "rollupFactors",
                "Timeline report periods must increase and stay within seven days.",
            ));
        }
        if self.progress_decimals > 3 {
            return Err(invalid("progressDecimals", "must be 0–3"));
        }
        if self.max_tasks == 0 || self.max_tasks > 1000 {
            return Err(invalid("maxTasks", "must be 1–1000"));
        }
        if self.max_trees == 0 || self.max_trees > 100 {
            return Err(invalid("maxTrees", "must be 1–100"));
        }
        if self.max_concurrent == 0 || self.max_concurrent > 8 {
            return Err(invalid("maxConcurrent", "must be 1–8"));
        }
        if self.timeout_ms == 0 || self.timeout_ms > 600_000 {
            return Err(invalid("timeoutMs", "must be 1–600000"));
        }
        if self.max_response_bytes == 0 || self.max_response_bytes > 1_048_576 {
            return Err(invalid("maxResponseBytes", "must be 1–1048576"));
        }
        if self.report_max_tokens == 0 || self.report_max_tokens > 32_768 {
            return Err(invalid("reportMaxTokens", "must be 1–32768"));
        }
        if self.task_prompt.len() > PROMPT_LIMIT
            || self.summary_prompt.len() > PROMPT_LIMIT
            || self.summary_prompt.trim().is_empty()
            || self.level_prompts.len() > 5
            || self
                .level_prompts
                .iter()
                .any(|prompt| prompt.len() > PROMPT_LIMIT)
        {
            return Err(invalid("prompts", "prompt bounds violated"));
        }
        if self
            .report_reasoning_effort
            .as_ref()
            .is_some_and(|effort| effort.len() > 64)
        {
            return Err(invalid("reportReasoningEffort", "at most 64 characters"));
        }
        Ok(())
    }

    pub fn cadence(&self) -> Vec<f64> {
        let mut periods = vec![self.interval_ms];
        let mut period = self.interval_ms;
        for factor in &self.rollup_factors {
            period = (period * factor).round();
            periods.push(period);
        }
        periods
    }
}

pub fn default_summary_prompt() -> String {
    "Summarize session work as JSON with progress, uncertainties, and userActions arrays.".into()
}

pub fn live_ui_language(locale: &str) -> OutputLanguage {
    app_language(locale)
}
