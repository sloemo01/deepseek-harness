//! Timeline policy constants and language resolution.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

pub const TIMELINE_CONFIG_ID: &str = "timeline-experimental";
pub const MINUTE_MS: f64 = 60_000.0;
pub const PROMPT_LIMIT: usize = 32_768;
pub const HISTORY_MS: f64 = 7.0 * 24.0 * 60.0 * MINUTE_MS;
pub const MAX_ANNOTATIONS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputLanguage {
    #[serde(rename = "en")]
    En,
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "fr")]
    Fr,
    #[serde(rename = "de")]
    De,
    #[serde(rename = "ru")]
    Ru,
    #[serde(rename = "pt")]
    Pt,
}

impl OutputLanguage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::ZhCn => "zh-CN",
            Self::Ja => "ja",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::De => "de",
            Self::Ru => "ru",
            Self::Pt => "pt",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::ZhCn => "简体中文",
            Self::Ja => "日本語",
            Self::Es => "Español",
            Self::Fr => "Français",
            Self::De => "Deutsch",
            Self::Ru => "Русский",
            Self::Pt => "Português (Brasil)",
        }
    }
    pub fn no_activity(self) -> &'static str {
        match self {
            Self::En => "No activity.",
            Self::ZhCn => "无活动。",
            Self::Ja => "活動はありません。",
            Self::Es => "Sin actividad.",
            Self::Fr => "Aucune activité.",
            Self::De => "Keine Aktivität.",
            Self::Ru => "Нет активности.",
            Self::Pt => "Sem atividade.",
        }
    }
    pub fn priority_text(self) -> &'static str {
        match self {
            Self::En => "Timeline priority changed",
            Self::ZhCn => "时间线优先级已更改",
            Self::Ja => "タスクの優先度が変更されました",
            Self::Es => "Cambió la prioridad de las tareas",
            Self::Fr => "La priorité des tâches a changé",
            Self::De => "Aufgabenpriorität geändert",
            Self::Ru => "Приоритет задач изменён",
            Self::Pt => "A prioridade das tarefas mudou",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "ui")]
    Ui,
    #[serde(rename = "chat")]
    Chat,
    #[serde(rename = "en")]
    En,
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "es")]
    Es,
    #[serde(rename = "fr")]
    Fr,
    #[serde(rename = "de")]
    De,
    #[serde(rename = "ru")]
    Ru,
    #[serde(rename = "pt")]
    Pt,
}

impl Language {
    pub fn fixed(self) -> Option<OutputLanguage> {
        match self {
            Self::Ui | Self::Chat => None,
            Self::En => Some(OutputLanguage::En),
            Self::ZhCn => Some(OutputLanguage::ZhCn),
            Self::Ja => Some(OutputLanguage::Ja),
            Self::Es => Some(OutputLanguage::Es),
            Self::Fr => Some(OutputLanguage::Fr),
            Self::De => Some(OutputLanguage::De),
            Self::Ru => Some(OutputLanguage::Ru),
            Self::Pt => Some(OutputLanguage::Pt),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportCadence {
    #[serde(rename = "intervalMs")]
    pub interval_ms: f64,
    /// Ratios between successive report periods. Fractional ratios are supported.
    #[serde(rename = "rollupFactors")]
    pub rollup_factors: Vec<f64>,
}

pub static DEFAULT_REPORT_CADENCE: LazyLock<ReportCadence> = LazyLock::new(|| ReportCadence {
    interval_ms: 15.0 * MINUTE_MS,
    rollup_factors: vec![4.0, 4.0],
});

pub fn app_language(locale: &str) -> OutputLanguage {
    let lower = locale.to_lowercase();
    let primary = lower.split('-').next().unwrap_or("en");
    match primary {
        "zh" => OutputLanguage::ZhCn,
        "ja" => OutputLanguage::Ja,
        "es" => OutputLanguage::Es,
        "fr" => OutputLanguage::Fr,
        "de" => OutputLanguage::De,
        "ru" => OutputLanguage::Ru,
        "pt" => OutputLanguage::Pt,
        _ => OutputLanguage::En,
    }
}

pub fn output_language(language: Language, ui_language: OutputLanguage) -> Option<OutputLanguage> {
    if language == Language::Chat {
        None
    } else if language == Language::Ui {
        Some(ui_language)
    } else {
        language.fixed()
    }
}

pub fn fixed_text(language: Language, ui_language: OutputLanguage) -> OutputLanguage {
    output_language(language, ui_language).unwrap_or(ui_language)
}

pub fn task_language_instruction(language: OutputLanguage) -> String {
    format!(
        "For Timeline task-tree content only, write titles, descriptions, progress notes, results, and discussion replies in {}. Follow the user's language instructions for all other work and conversation.",
        language.label()
    )
}

pub fn language_instruction(language: OutputLanguage) -> String {
    format!(
        "All titles, descriptions, user-facing texts must be written in {}.",
        language.label()
    )
}

pub fn minute_at(time: f64) -> f64 {
    (time / MINUTE_MS).floor() * MINUTE_MS
}
