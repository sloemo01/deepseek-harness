//! Session and settings view-state models shared by native Timeline panels.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::config::Config;
use super::periods::valid_report_periods;
use super::policy::PROMPT_LIMIT;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationDraft {
    pub open: bool,
    pub text: String,
    pub id: Option<String>,
    pub busy: bool,
    pub message_key: Option<String>,
}

impl Default for AnnotationDraft {
    fn default() -> Self {
        Self {
            open: false,
            text: String::new(),
            id: None,
            busy: false,
            message_key: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScheduleLevel {
    All,
    Level(u32),
    Unset,
}

impl Default for ScheduleLevel {
    fn default() -> Self {
        Self::Unset
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetailStackEntry {
    pub target: serde_json::Value,
    pub scroll_top: f32,
}

/// Session view state shared by the dock, sidebar, and tool cards.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ViewState {
    pub tree: Option<String>,
    pub collapsed: HashMap<String, Vec<String>>,
    pub zoom: Option<f64>,
    #[serde(default)]
    pub level: ScheduleLevel,
    /// A positive offset in live mode keeps the newest report in view.
    pub scroll_ms: f64,
    pub scroll_left: f32,
    /// An explicit history position, or null to follow live reports.
    pub anchor: Option<f64>,
    /// The last report present when the user entered history.
    pub history_report: Option<Option<String>>,
    pub tab: String,
    pub history_open: bool,
    pub details: HashMap<String, Vec<DetailStackEntry>>,
    pub drafts: HashMap<String, AnnotationDraft>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            tree: None,
            collapsed: HashMap::new(),
            zoom: None,
            level: ScheduleLevel::Unset,
            scroll_ms: 0.0,
            scroll_left: 0.0,
            anchor: None,
            history_report: None,
            tab: "tasks".into(),
            history_open: false,
            details: HashMap::from([("tasks".into(), vec![]), ("timeline".into(), vec![])]),
            drafts: HashMap::new(),
        }
    }
}

impl ViewState {
    pub fn open(&mut self, tree: &str, task: Option<&str>) {
        self.tree = Some(tree.into());
        self.tab = "tasks".into();
        self.details.insert(
            "tasks".into(),
            task.map(|task| {
                vec![DetailStackEntry {
                    target: serde_json::json!({"kind":"task","tree":tree,"task":task}),
                    scroll_top: 0.0,
                }]
            })
            .unwrap_or_default(),
        );
    }

    pub fn forget_tree(&mut self, tree: &str) {
        if self.tree.as_deref() == Some(tree) {
            self.tree = None;
        }
        for rows in self.details.values_mut() {
            rows.retain(|entry| {
                entry.target.get("tree").and_then(|value| value.as_str()) != Some(tree)
            });
        }
    }

    pub fn toggle_collapsed(&mut self, tree: &str, id: &str) {
        let rows = self.collapsed.entry(tree.into()).or_default();
        if let Some(index) = rows.iter().position(|row| row == id) {
            rows.remove(index);
        } else {
            rows.push(id.into());
        }
    }

    pub fn draft(&mut self, key: &str, patch: AnnotationDraft) {
        self.drafts.insert(key.into(), patch);
    }
}

/// Editable volatile configuration. `periods` materializes interval plus each rollup level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditableSettings {
    pub language: super::policy::Language,
    pub progress_decimals: u8,
    pub segmented_progress: bool,
    pub allow_todo: bool,
    pub auto_open_sidebar: bool,
    pub reminder_iterations: u64,
    pub reports_enabled: bool,
    pub task_prompt: String,
    pub summary_prompt: String,
    pub periods: Vec<f64>,
    pub level_prompts: Vec<String>,
}

/// Materialize previous per-rollup overrides before saving level-specific instructions.
pub fn editable_settings(value: &Config) -> EditableSettings {
    let periods = value.cadence();
    EditableSettings {
        language: value.language,
        progress_decimals: value.progress_decimals,
        segmented_progress: value.segmented_progress,
        allow_todo: value.allow_todo,
        auto_open_sidebar: value.auto_open_sidebar,
        reminder_iterations: value.reminder_iterations,
        reports_enabled: value.reports_enabled,
        task_prompt: value.task_prompt.clone(),
        summary_prompt: value.summary_prompt.clone(),
        level_prompts: periods
            .iter()
            .enumerate()
            .map(|(index, _)| value.level_prompts.get(index).cloned().unwrap_or_default())
            .collect(),
        periods,
    }
}

impl EditableSettings {
    pub fn invalid_reason(&self) -> Option<&'static str> {
        if self.reminder_iterations == 0 {
            return Some("invalidReminder");
        }
        if self.progress_decimals > 3 {
            return Some("invalidProgressDecimals");
        }
        if !valid_report_periods(&self.periods) {
            return Some("invalidPeriods");
        }
        if self.task_prompt.len() > PROMPT_LIMIT {
            return Some("invalidTaskPrompt");
        }
        if self.summary_prompt.trim().is_empty() || self.summary_prompt.len() > PROMPT_LIMIT {
            return Some("invalidSummaryPrompt");
        }
        if self
            .level_prompts
            .iter()
            .any(|prompt| prompt.len() > PROMPT_LIMIT)
        {
            return Some("invalidLevelPrompt");
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsState {
    pub draft: Option<EditableSettings>,
    pub revision: Option<u64>,
    pub level: i32,
    pub units: Vec<String>,
    pub saving: bool,
    pub message_key: Option<String>,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            draft: None,
            revision: None,
            level: -1,
            units: vec![],
            saving: false,
            message_key: None,
        }
    }
}
