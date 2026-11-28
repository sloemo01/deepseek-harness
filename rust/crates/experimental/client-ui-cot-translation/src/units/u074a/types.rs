//! Browser-safe translation preferences and authoritative Host metadata.

pub use dsh_experimental_translator::units::u075b::TranslationProvider;
use dsh_prelude::serde::{Deserialize, Serialize};

/// Compatibility name retained from the first migration unit.
pub type CotProvider = TranslationProvider;

/// Explicit provider choices accepted by Host configuration and browser drafts.
/// Order is presentation order in the source preferences module.
pub const PROVIDER_PREFERENCES: [TranslationProvider; 4] = [
    TranslationProvider::Bing,
    TranslationProvider::Google,
    TranslationProvider::DeepseekAccount,
    TranslationProvider::DeepseekOfficial,
];

/// Provider spellings in the same order as [`PROVIDER_PREFERENCES`].
pub const PROVIDER_PREFERENCE_NAMES: [&str; 4] =
    ["bing", "google", "deepseek-account", "deepseek-official"];

/// JavaScript source text of the language validation expression.
pub const LANGUAGE_PREFERENCE_PATTERN: &str = r"^(?:auto|[a-zA-Z]{2,8}(?:-[a-zA-Z0-9]{1,8})*)$";

/// Translation choices; `auto` targets the active browser UI language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CotTranslationPreferences {
    /// Explicit provider selection; requests never fall back to another provider.
    pub provider: TranslationProvider,
    /// BCP 47-like language code, or `auto` to follow the UI language.
    #[serde(rename = "targetLanguage")]
    pub target_language: String,
}

impl Default for CotTranslationPreferences {
    fn default() -> Self {
        Self {
            provider: TranslationProvider::Bing,
            target_language: "auto".to_owned(),
        }
    }
}

/// Authoritative Host metadata read before any reasoning is submitted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CotTranslationSnapshot {
    /// Maximum UTF-16 text length accepted by one translation request.
    #[serde(rename = "maxTextChars")]
    pub max_text_chars: usize,
    /// Current accepted provider and target-language preferences.
    pub preferences: CotTranslationPreferences,
    /// Anonymous endpoints and native paid routes currently eligible for translation.
    #[serde(rename = "availableProviders")]
    pub available_providers: Vec<TranslationProvider>,
}

/// Exact Rust interpretation of `LANGUAGE_PREFERENCE_PATTERN`.
pub fn valid_language_preference(value: &str) -> bool {
    if value == "auto" {
        return true;
    }
    let mut parts = value.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if !(2..=8).contains(&first.len()) || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    parts.all(|part| {
        (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Whether the string names one explicit preference choice.
pub fn valid_provider(value: &str) -> bool {
    PROVIDER_PREFERENCE_NAMES.contains(&value)
}

/// Parse the exact provider spelling accepted by configuration and drafts.
pub fn parse_provider(value: &str) -> Option<TranslationProvider> {
    PROVIDER_PREFERENCES
        .into_iter()
        .find(|provider| provider.as_str() == value)
}

/// JavaScript `/\s/` coverage for the ASCII range plus the Unicode whitespace
/// Rust exposes. Fragmentation only uses this classification; it never trims.
pub(crate) fn is_js_whitespace_unit(unit: u16) -> bool {
    matches!(
        unit,
        0x0009..=0x000d | 0x0020 | 0x00a0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff
    )
}

/// UTF-16 code-unit length, the length JavaScript strings use in the oracle.
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_pattern_matches_the_oracle() {
        for accepted in [
            "auto",
            "zh",
            "en",
            "ja",
            "zh-Hant",
            "abcd",
            "ab-cdefgh0",
            "aB-1-2-3-4-5-6-7-8-9",
        ] {
            assert!(valid_language_preference(accepted), "{accepted}");
        }
        for rejected in [
            "",
            "a",
            "abcdefghi",
            "zh-",
            "-zh",
            "zh_",
            "invalid language",
        ] {
            assert!(!valid_language_preference(rejected), "{rejected}");
        }
    }

    #[test]
    fn javascript_whitespace_matches_ecmascript() {
        assert!(is_js_whitespace_unit(0x205f));
        assert!(!is_js_whitespace_unit(0x2050));
        assert!(!is_js_whitespace_unit(0x200b));
    }

    #[test]
    fn provider_order_is_preference_order() {
        assert_eq!(PROVIDER_PREFERENCE_NAMES[0], "bing");
        assert_eq!(PROVIDER_PREFERENCE_NAMES[1], "google");
        assert_eq!(
            parse_provider("deepseek-account"),
            Some(TranslationProvider::DeepseekAccount)
        );
        assert_eq!(parse_provider("AUTO"), None);
    }
}
