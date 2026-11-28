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
            rollup_factors: DEFAULT_REPORT_CADENCE.rollup_factors.clone(),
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
            task_prompt: default_task_prompt(),
            summary_prompt: default_summary_prompt(),
            level_prompts: vec![],
            report_max_tokens: 4096,
            report_reasoning_effort: None,
        }
    }
}

impl Config {
    pub fn validate(&self) -> TimelineResult<()> {
        if self.interval_ms < MINUTE_MS
            || self.interval_ms > 86_400_000.0
            || self.interval_ms.fract() != 0.0
            || !self.interval_ms.is_finite()
        {
            return Err(invalid("intervalMs", "must be one minute to one day"));
        }
        if self.rollup_factors.len() > 4
            || self
                .rollup_factors
                .iter()
                .any(|factor| !factor.is_finite() || *factor <= 1.0 || *factor > 10080.0)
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
        if self.reminder_iterations == 0 || self.reminder_iterations > 9_007_199_254_740_991 {
            return Err(invalid(
                "reminderIterations",
                "must be a positive safe integer",
            ));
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
        if self.task_prompt.encode_utf16().count() > PROMPT_LIMIT
            || self.summary_prompt.encode_utf16().count() > PROMPT_LIMIT
            || self.summary_prompt.is_empty()
            || self.level_prompts.len() > 5
            || self
                .level_prompts
                .iter()
                .any(|prompt| prompt.encode_utf16().count() > PROMPT_LIMIT)
        {
            return Err(invalid("prompts", "prompt bounds violated"));
        }
        if self
            .report_reasoning_effort
            .as_ref()
            .is_some_and(|effort| effort.encode_utf16().count() > 64)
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

pub fn default_task_prompt() -> String {
    "Use short, outcome-based titles. Break deliverables into checkable child actions. State the result or blocker in note. Use details for evidence, limits, and the effect on the goal. Explain unfamiliar names and what meaningful measurements show. Include counts only when they answer the user's question.".into()
}

pub fn default_summary_prompt() -> String {
    "Focus on what changed and why it matters to the user's goal. Lead with a concrete result or finding. Add useful evidence, consequences, and remaining gaps when the record supports them.".into()
}

pub fn live_ui_language(locale: &str) -> OutputLanguage {
    app_language(locale)
}

/// Live reference to one volatile Loader setting.
///
/// Cordis' TypeScript `Volatile<T>` is a reference object rather than a reparsed value.
/// Rust represents it as a shared reader closure so `LiveConfig` observes updates exactly
/// when a getter is consumed instead of capturing a stale snapshot.
pub type Volatile<T> = std::sync::Arc<dyn Fn() -> T + Send + Sync>;

/// Convenience constructor used by tests and host adapters for fixed volatile values.
pub fn volatile<T>(value: T) -> Volatile<T>
where
    T: Clone + Send + Sync + 'static,
{
    std::sync::Arc::new(move || value.clone())
}

/// Loader input with live references for settings that can change without restart.
///
/// Non-volatile fields are values, matching `PluginConfig` in the TypeScript contract.
#[derive(Clone)]
pub struct PluginConfig {
    pub reports_enabled: Volatile<bool>,
    pub interval_ms: Volatile<f64>,
    pub rollup_factors: Volatile<Vec<f64>>,
    pub language: Volatile<Language>,
    pub progress_decimals: Volatile<u8>,
    pub segmented_progress: Volatile<bool>,
    pub allow_todo: Volatile<bool>,
    pub auto_open_sidebar: Volatile<bool>,
    pub reminder_iterations: Volatile<u64>,
    pub task_prompt: Volatile<String>,
    pub summary_prompt: Volatile<String>,
    pub level_prompts: Volatile<Vec<String>>,
    pub max_tasks: usize,
    pub max_trees: usize,
    pub max_concurrent: usize,
    pub timeout_ms: u64,
    pub max_response_bytes: usize,
    pub report_max_tokens: u32,
    pub report_reasoning_effort: Option<String>,
}

impl Default for PluginConfig {
    fn default() -> Self {
        let value = Config::default();
        Self {
            reports_enabled: volatile(value.reports_enabled),
            interval_ms: volatile(value.interval_ms),
            rollup_factors: volatile(value.rollup_factors),
            language: volatile(value.language),
            progress_decimals: volatile(value.progress_decimals),
            segmented_progress: volatile(value.segmented_progress),
            allow_todo: volatile(value.allow_todo),
            auto_open_sidebar: volatile(value.auto_open_sidebar),
            reminder_iterations: volatile(value.reminder_iterations),
            task_prompt: volatile(value.task_prompt),
            summary_prompt: volatile(value.summary_prompt),
            level_prompts: volatile(value.level_prompts),
            max_tasks: value.max_tasks,
            max_trees: value.max_trees,
            max_concurrent: value.max_concurrent,
            timeout_ms: value.timeout_ms,
            max_response_bytes: value.max_response_bytes,
            report_max_tokens: value.report_max_tokens,
            report_reasoning_effort: value.report_reasoning_effort,
        }
    }
}

/// Getter-equivalent view returned by `liveConfig`. Every method reads the current
/// volatile reference, and vector-valued reads copy the underlying array.
#[derive(Clone)]
pub struct LiveConfig {
    input: PluginConfig,
    read_language: Volatile<String>,
}

impl LiveConfig {
    pub fn reports_enabled(&self) -> bool {
        (self.input.reports_enabled)()
    }
    pub fn interval_ms(&self) -> f64 {
        (self.input.interval_ms)()
    }
    pub fn rollup_factors(&self) -> Vec<f64> {
        (self.input.rollup_factors)()
    }
    pub fn language(&self) -> Language {
        (self.input.language)()
    }
    pub fn ui_language(&self) -> OutputLanguage {
        app_language(&(self.read_language)())
    }
    pub fn progress_decimals(&self) -> u8 {
        (self.input.progress_decimals)()
    }
    pub fn segmented_progress(&self) -> bool {
        (self.input.segmented_progress)()
    }
    pub fn allow_todo(&self) -> bool {
        (self.input.allow_todo)()
    }
    pub fn auto_open_sidebar(&self) -> bool {
        (self.input.auto_open_sidebar)()
    }
    pub fn reminder_iterations(&self) -> u64 {
        (self.input.reminder_iterations)()
    }
    pub fn max_tasks(&self) -> usize {
        self.input.max_tasks
    }
    pub fn max_trees(&self) -> usize {
        self.input.max_trees
    }
    pub fn max_concurrent(&self) -> usize {
        self.input.max_concurrent
    }
    pub fn timeout_ms(&self) -> u64 {
        self.input.timeout_ms
    }
    pub fn max_response_bytes(&self) -> usize {
        self.input.max_response_bytes
    }
    pub fn summary_prompt(&self) -> String {
        (self.input.summary_prompt)()
    }
    pub fn task_prompt(&self) -> String {
        (self.input.task_prompt)()
    }
    pub fn report_max_tokens(&self) -> u32 {
        self.input.report_max_tokens
    }
    pub fn report_reasoning_effort(&self) -> Option<String> {
        self.input.report_reasoning_effort.clone()
    }
    pub fn level_prompts(&self) -> Vec<String> {
        (self.input.level_prompts)()
    }

    /// Materialize the live getters for validation or a non-reactive consumer.
    pub fn snapshot(&self) -> Config {
        Config {
            reports_enabled: self.reports_enabled(),
            interval_ms: self.interval_ms(),
            rollup_factors: self.rollup_factors(),
            language: self.language(),
            ui_language: self.ui_language(),
            progress_decimals: self.progress_decimals(),
            segmented_progress: self.segmented_progress(),
            allow_todo: self.allow_todo(),
            auto_open_sidebar: self.auto_open_sidebar(),
            reminder_iterations: self.reminder_iterations(),
            max_tasks: self.max_tasks(),
            max_trees: self.max_trees(),
            max_concurrent: self.max_concurrent(),
            timeout_ms: self.timeout_ms(),
            max_response_bytes: self.max_response_bytes(),
            task_prompt: self.task_prompt(),
            summary_prompt: self.summary_prompt(),
            level_prompts: self.level_prompts(),
            report_max_tokens: self.report_max_tokens(),
            report_reasoning_effort: self.report_reasoning_effort(),
        }
    }

    /// Cross-field schema validation added to the object schema in the oracle.
    pub fn validate_cadence(&self) -> TimelineResult<()> {
        let periods = super::periods::report_periods(&super::policy::ReportCadence {
            interval_ms: self.interval_ms(),
            rollup_factors: self.rollup_factors(),
        });
        if valid_report_periods(&periods) {
            Ok(())
        } else {
            Err(invalid(
                "rollupFactors",
                "Timeline report periods must increase and stay within seven days.",
            ))
        }
    }
}

/// Keep loader-owned references; reparsing would detach live settings updates.
pub fn live_config(input: PluginConfig, read_language: Volatile<String>) -> LiveConfig {
    LiveConfig {
        input,
        read_language,
    }
}

/// Exact user-facing schema descriptions and volatility metadata for host config editors.
/// Runtime validation is implemented by `Config::validate` and `LiveConfig::validate_cadence`;
/// this table preserves the declarative contract needed by a native settings UI.
pub fn config_field_schema() -> Vec<(&'static str, &'static str, bool)> {
    vec![
        (
            "reportsEnabled",
            "Generate new interval reports. Saved reports remain available when disabled.",
            true,
        ),
        (
            "intervalMs",
            "Minimum elapsed time between reports, at least one minute. Overdue work is reported on resume.",
            true,
        ),
        (
            "rollupFactors",
            "Ratios between strictly increasing hierarchy periods. Fractional ratios are supported.",
            true,
        ),
        (
            "language",
            "Language for Timeline task-tree text and background summaries only; other work is unchanged.",
            true,
        ),
        (
            "progressDecimals",
            "Decimal places shown for task progress, from zero to three.",
            true,
        ),
        (
            "segmentedProgress",
            "Show completed, active, pending or paused, and blocked work as weighted progress segments.",
            true,
        ),
        (
            "allowTodo",
            "Allow agents to use Todo when it is already provided by their preset.",
            true,
        ),
        (
            "autoOpenSidebar",
            "Open the sidebar when the first task tree appears in a conversation.",
            true,
        ),
        (
            "reminderIterations",
            "Agent iterations without a successful task update before a task-tree reminder.",
            true,
        ),
        ("maxTasks", "", false),
        ("maxTrees", "", false),
        ("maxConcurrent", "", false),
        ("timeoutMs", "", false),
        ("maxResponseBytes", "", false),
        (
            "reportMaxTokens",
            "Maximum model tokens in a report response.",
            false,
        ),
        (
            "reportReasoningEffort",
            "Optional reasoning effort id supported by the report model.",
            false,
        ),
        (
            "taskPrompt",
            "Task-writing guidance in the timeline_tasks tool description; not added to the system prompt.",
            true,
        ),
        (
            "summaryPrompt",
            "Instructions for both interval summaries and hierarchical rollups. Output must keep progress, uncertainties, and userActions arrays.",
            true,
        ),
        (
            "levelPrompts",
            "Optional extra instructions for each level, added to the global summaryPrompt.",
            true,
        ),
    ]
}

/// Partial profile input accepted by the declarative schema. Omitted fields receive the
/// exact schema defaults before validation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigInput {
    #[serde(rename = "reportsEnabled", default)]
    pub reports_enabled: Option<bool>,
    #[serde(rename = "intervalMs", default)]
    pub interval_ms: Option<f64>,
    #[serde(rename = "rollupFactors", default)]
    pub rollup_factors: Option<Vec<f64>>,
    #[serde(default)]
    pub language: Option<Language>,
    #[serde(rename = "progressDecimals", default)]
    pub progress_decimals: Option<u8>,
    #[serde(rename = "segmentedProgress", default)]
    pub segmented_progress: Option<bool>,
    #[serde(rename = "allowTodo", default)]
    pub allow_todo: Option<bool>,
    #[serde(rename = "autoOpenSidebar", default)]
    pub auto_open_sidebar: Option<bool>,
    #[serde(rename = "reminderIterations", default)]
    pub reminder_iterations: Option<u64>,
    #[serde(rename = "maxTasks", default)]
    pub max_tasks: Option<usize>,
    #[serde(rename = "maxTrees", default)]
    pub max_trees: Option<usize>,
    #[serde(rename = "maxConcurrent", default)]
    pub max_concurrent: Option<usize>,
    #[serde(rename = "timeoutMs", default)]
    pub timeout_ms: Option<u64>,
    #[serde(rename = "maxResponseBytes", default)]
    pub max_response_bytes: Option<usize>,
    #[serde(rename = "taskPrompt", default)]
    pub task_prompt: Option<String>,
    #[serde(rename = "summaryPrompt", default)]
    pub summary_prompt: Option<String>,
    #[serde(rename = "levelPrompts", default)]
    pub level_prompts: Option<Vec<String>>,
    #[serde(rename = "reportMaxTokens", default)]
    pub report_max_tokens: Option<u32>,
    #[serde(rename = "reportReasoningEffort", default)]
    pub report_reasoning_effort: Option<String>,
}

impl Config {
    /// Parse schema input with defaults, then apply both field bounds and the custom
    /// cross-field report-period validation.
    pub fn from_input(input: ConfigInput) -> TimelineResult<Self> {
        let mut value = Self::default();
        if let Some(field) = input.reports_enabled {
            value.reports_enabled = field;
        }
        if let Some(field) = input.interval_ms {
            value.interval_ms = field;
        }
        if let Some(field) = input.rollup_factors {
            value.rollup_factors = field;
        }
        if let Some(field) = input.language {
            value.language = field;
        }
        if let Some(field) = input.progress_decimals {
            value.progress_decimals = field;
        }
        if let Some(field) = input.segmented_progress {
            value.segmented_progress = field;
        }
        if let Some(field) = input.allow_todo {
            value.allow_todo = field;
        }
        if let Some(field) = input.auto_open_sidebar {
            value.auto_open_sidebar = field;
        }
        if let Some(field) = input.reminder_iterations {
            value.reminder_iterations = field;
        }
        if let Some(field) = input.max_tasks {
            value.max_tasks = field;
        }
        if let Some(field) = input.max_trees {
            value.max_trees = field;
        }
        if let Some(field) = input.max_concurrent {
            value.max_concurrent = field;
        }
        if let Some(field) = input.timeout_ms {
            value.timeout_ms = field;
        }
        if let Some(field) = input.max_response_bytes {
            value.max_response_bytes = field;
        }
        if let Some(field) = input.task_prompt {
            value.task_prompt = field;
        }
        if let Some(field) = input.summary_prompt {
            value.summary_prompt = field;
        }
        if let Some(field) = input.level_prompts {
            value.level_prompts = field;
        }
        if let Some(field) = input.report_max_tokens {
            value.report_max_tokens = field;
        }
        if input.report_reasoning_effort.is_some() {
            value.report_reasoning_effort = input.report_reasoning_effort;
        }
        value.validate()?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_defaults_match_the_oracle() {
        let value = Config::from_input(ConfigInput::default()).expect("defaults");
        assert!(value.reports_enabled);
        assert_eq!(value.interval_ms, 900000.0);
        assert_eq!(value.rollup_factors, vec![4.0, 4.0]);
        assert_eq!(value.language, Language::Ui);
        assert_eq!(value.progress_decimals, 2);
        assert!(value.segmented_progress);
        assert!(!value.allow_todo);
        assert!(value.auto_open_sidebar);
        assert_eq!(value.reminder_iterations, 24);
        assert_eq!(value.max_tasks, 500);
        assert_eq!(value.report_max_tokens, 4096);
        assert!(!value.task_prompt.is_empty());
        assert!(!value.summary_prompt.is_empty());
    }

    #[test]
    fn fractional_rollup_factors_are_supported_but_unreachable_periods_are_not() {
        assert!(
            Config::from_input(ConfigInput {
                rollup_factors: Some(vec![2.5]),
                ..Default::default()
            })
            .is_ok()
        );
        for (interval_ms, factors) in [
            (86_400_000.0, vec![10.0]),
            (60_000.0, vec![1.0 + f64::EPSILON]),
        ] {
            assert!(
                Config::from_input(ConfigInput {
                    interval_ms: Some(interval_ms),
                    rollup_factors: Some(factors),
                    ..Default::default()
                })
                .is_err()
            );
        }
        assert!(
            Config::from_input(ConfigInput {
                interval_ms: Some(86_400_000.0),
                rollup_factors: Some(vec![7.0]),
                ..Default::default()
            })
            .is_ok()
        );
    }

    #[test]
    fn volatile_readers_are_re_read_and_vectors_copied() {
        let input = PluginConfig::default();
        let live = live_config(input, volatile("zh-CN".to_owned()));
        assert_eq!(live.ui_language(), OutputLanguage::ZhCn);
        assert_eq!(live.rollup_factors(), vec![4.0, 4.0]);
        let first = live.rollup_factors();
        let second = live.rollup_factors();
        assert_eq!(first, second);
        assert!(live.validate_cadence().is_ok());
    }
}
