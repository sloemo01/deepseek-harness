//! Reasoning-translation preferences, route resolution, and native GPUI state model.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const LANGUAGE_PREFERENCE_PATTERN: &str = r"^(auto|[a-z]{2,3}(-[A-Za-z0-9]{2,8})*)$";
pub const PROVIDER_PREFERENCES: &[&str] =
    &["google", "bing", "deepseek-account", "deepseek-official"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CotProvider {
    Google,
    Bing,
    DeepseekAccount,
    DeepseekOfficial,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CotTranslationPreferences {
    pub provider: CotProvider,
    pub target_language: String,
}
impl Default for CotTranslationPreferences {
    fn default() -> Self {
        Self {
            provider: CotProvider::Bing,
            target_language: "auto".into(),
        }
    }
}

pub fn valid_language_preference(value: &str) -> bool {
    if value == "auto" {
        return true;
    }
    let parts = value.split('-');
    let mut count = 0;
    for part in parts {
        count += 1;
        if count == 1 && !(2..=3).contains(&part.len()) {
            return false;
        }
        if part.is_empty() || part.len() > 8 || !part.chars().all(|c| c.is_ascii_alphanumeric()) {
            return false;
        }
    }
    count <= 8
}
pub fn valid_provider(value: &str) -> bool {
    PROVIDER_PREFERENCES.contains(&value)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CotTranslationSnapshot {
    pub max_text_chars: usize,
    pub preferences: CotTranslationPreferences,
    pub available_providers: Vec<CotProvider>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CotTranslationRequest {
    pub session_id: Option<String>,
    pub text: String,
    pub provider: CotProvider,
    pub target_language: String,
}

/// Resolve displayed UI preferences into the exact provider request: `auto` follows
/// the browser locale; explicit values must already be accepted preferences.
pub fn resolve_selected(
    text: String,
    session_id: Option<String>,
    preferences: &CotTranslationPreferences,
    ui_locale: &str,
) -> Result<CotTranslationRequest, String> {
    if text.encode_utf16().count() == 0 {
        return Err("translation text must not be empty".into());
    }
    if !valid_language_preference(&preferences.target_language) {
        return Err("targetLanguage preference is invalid".into());
    }
    let target = if preferences.target_language == "auto" {
        ui_locale.to_owned()
    } else {
        preferences.target_language.clone()
    };
    Ok(CotTranslationRequest {
        session_id,
        text,
        provider: preferences.provider,
        target_language: target,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CotTranslationStatus {
    Original,
    Loading,
    Translated,
    Failed,
    Cancelled,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CotTranslationViewState {
    pub status: CotTranslationStatus,
    pub original: String,
    pub translated: Option<String>,
    pub error: Option<String>,
    pub expanded: bool,
}
impl CotTranslationViewState {
    pub fn new(original: String) -> Self {
        Self {
            status: CotTranslationStatus::Original,
            original,
            translated: None,
            error: None,
            expanded: false,
        }
    }
    pub fn begin(&mut self) {
        self.status = CotTranslationStatus::Loading;
        self.error = None
    }
    pub fn succeed(&mut self, text: String) {
        self.status = CotTranslationStatus::Translated;
        self.translated = Some(text)
    }
    pub fn fail(&mut self, error: String) {
        self.status = CotTranslationStatus::Failed;
        self.error = Some(error)
    }
    pub fn visible_text(&self) -> &str {
        if self.status == CotTranslationStatus::Translated {
            self.translated.as_deref().unwrap_or(&self.original)
        } else {
            &self.original
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_pattern() {
        assert!(valid_language_preference("auto"));
        assert!(valid_language_preference("zh-CN"));
        assert!(!valid_language_preference("bad_"));
    }
}
