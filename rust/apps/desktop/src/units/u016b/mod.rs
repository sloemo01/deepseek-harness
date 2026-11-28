//! Desktop shell locale dictionaries, resolution, and message formatting.
//!
//! Oracle: `apps/desktop/src/locale.ts`.

mod messages;

pub use messages::{DE, DesktopMessages, EN, ES, FR, JA, PT, RU, ZH};

use std::collections::HashMap;

/// Shipped locale identifiers exposed by the Desktop shell.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum DesktopLocaleId {
    En,
    ZhCn,
    Ja,
    Es,
    Fr,
    De,
    Ru,
    Pt,
}

impl DesktopLocaleId {
    /// Stable identifier used in shell IPC and the Desktop locale cache.
    pub const fn as_str(self) -> &'static str {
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
}

/// A resolved locale payload: a stable shell identifier plus the complete dictionary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopLocale {
    pub id: DesktopLocaleId,
    pub messages: DesktopMessages,
}

impl DesktopLocale {
    pub const EN: Self = Self {
        id: DesktopLocaleId::En,
        messages: EN,
    };
    pub const ZH_CN: Self = Self {
        id: DesktopLocaleId::ZhCn,
        messages: ZH,
    };
    pub const JA: Self = Self {
        id: DesktopLocaleId::Ja,
        messages: JA,
    };
    pub const ES: Self = Self {
        id: DesktopLocaleId::Es,
        messages: ES,
    };
    pub const FR: Self = Self {
        id: DesktopLocaleId::Fr,
        messages: FR,
    };
    pub const DE: Self = Self {
        id: DesktopLocaleId::De,
        messages: DE,
    };
    pub const RU: Self = Self {
        id: DesktopLocaleId::Ru,
        messages: RU,
    };
    pub const PT: Self = Self {
        id: DesktopLocaleId::Pt,
        messages: PT,
    };
}

fn primary_language(locale: &str) -> &str {
    locale.split('-').next().unwrap_or(locale)
}

fn dictionary(primary: &str) -> Option<DesktopLocale> {
    match primary {
        "en" => Some(DesktopLocale::EN),
        "zh" => Some(DesktopLocale::ZH_CN),
        "ja" => Some(DesktopLocale::JA),
        "es" => Some(DesktopLocale::ES),
        "fr" => Some(DesktopLocale::FR),
        "de" => Some(DesktopLocale::DE),
        "ru" => Some(DesktopLocale::RU),
        "pt" => Some(DesktopLocale::PT),
        _ => None,
    }
}

/// Resolve an operating-system locale tag to one shipped Desktop dictionary.
///
/// Matching uses only the lowercase primary subtag. Chinese therefore exposes
/// the shell id `zh-CN`, matching the Electron-owned renderer payload.
pub fn resolve_desktop_locale(locale: &str) -> DesktopLocale {
    let lower = locale.to_lowercase();
    dictionary(primary_language(&lower)).unwrap_or(DesktopLocale::EN)
}

/// Choose a dictionary from the explicit shared preference, then ordered OS languages.
///
/// The preference is exact after lowercasing, as in the Electron shell; OS entries
/// are reduced to their primary subtag. Unsupported and missing input falls back to English.
pub fn resolve_desktop_startup_locale(
    preference: Option<&str>,
    languages: &[impl AsRef<str>],
) -> DesktopLocale {
    if let Some(selected) = preference.map(str::to_lowercase)
        && let Some(resolved) = dictionary(&selected)
    {
        return resolved;
    }
    for language in languages {
        let lower = language.as_ref().to_lowercase();
        if let Some(resolved) = dictionary(primary_language(&lower)) {
            return resolved;
        }
    }
    DesktopLocale::EN
}

/// Replace `{name}` placeholders with supplied values without consuming unknown placeholders.
pub fn format_desktop_message(message: &str, values: &HashMap<&str, &str>) -> String {
    let mut output = String::with_capacity(message.len());
    let mut cursor = 0;
    while cursor < message.len() {
        let rest = &message[cursor..];
        if !rest.starts_with('{') {
            let next = rest.find('{').unwrap_or(rest.len());
            output.push_str(&rest[..next]);
            cursor += next;
            continue;
        }
        let bytes = rest.as_bytes();
        let mut end = 1;
        let mut close = None;
        while end < bytes.len() {
            match bytes[end] {
                b'{' => break,
                b'}' => {
                    if end > 1 {
                        close = Some(end);
                    }
                    break;
                }
                _ => end += 1,
            }
        }
        if let Some(close) = close {
            let placeholder = &rest[..=close];
            let key = &rest[1..close];
            output.push_str(values.get(key).copied().unwrap_or(placeholder));
            cursor += close + 1;
        } else {
            output.push('{');
            cursor += 1;
        }
    }
    output
}

/// Versioned title and platform-specific installation guidance for a downloaded update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopUpdateReadyConfirmation {
    pub message: String,
    pub detail: &'static str,
}

/// Select localized copy for an ordinary downloaded-update confirmation.
pub fn desktop_update_ready_confirmation(
    messages: DesktopMessages,
    version: &str,
    platform: &str,
) -> DesktopUpdateReadyConfirmation {
    let mut values = HashMap::with_capacity(1);
    values.insert("version", version);
    DesktopUpdateReadyConfirmation {
        message: format_desktop_message(messages.update_downloaded_title, &values),
        detail: if platform == "win32" {
            messages.update_downloaded_detail_windows
        } else {
            messages.update_downloaded_detail
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        let bytes = text.as_bytes();
        for start in 0..bytes.len() {
            if bytes[start] != b'{' {
                continue;
            }
            let mut end = start + 1;
            while end < bytes.len() && bytes[end] != b'{' && bytes[end] != b'}' {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'}' && end > start + 1 {
                found.push(text[start..=end].to_string());
            }
        }
        found.sort();
        found
    }

    #[test]
    fn dictionaries_have_the_same_keys_and_placeholders() {
        let dictionaries = [EN, ZH, JA, ES, FR, DE, RU, PT];
        for dictionary in dictionaries {
            assert_eq!(dictionary.values().len(), DesktopMessages::KEYS.len());
            for (index, key) in DesktopMessages::KEYS.iter().enumerate() {
                assert_eq!(dictionary.get(key), Some(dictionary.values()[index]));
                assert_eq!(
                    placeholders(dictionary.values()[index]),
                    placeholders(EN.values()[index]),
                    "{key}"
                );
            }
        }
        assert_eq!(ZH.update_configuration_read, "配置文件异常，更新已暂停");
        assert_eq!(ZH.update_configuration_format, ZH.update_configuration_read);
        assert_eq!(
            ZH.update_configuration_channel,
            ZH.update_configuration_read
        );
    }

    #[test]
    fn resolves_primary_subtags_and_falls_back_to_english() {
        assert_eq!(resolve_desktop_locale("JA-jp").id, DesktopLocaleId::Ja);
        assert_eq!(
            resolve_desktop_locale("zh-Hans-CN").id,
            DesktopLocaleId::ZhCn
        );
        assert_eq!(resolve_desktop_locale("en-US").id, DesktopLocaleId::En);
        assert_eq!(resolve_desktop_locale("it-IT").id, DesktopLocaleId::En);
        for (tag, id) in [
            ("es-MX", DesktopLocaleId::Es),
            ("fr-CA", DesktopLocaleId::Fr),
            ("de-DE", DesktopLocaleId::De),
            ("ru-RU", DesktopLocaleId::Ru),
            ("pt-BR", DesktopLocaleId::Pt),
        ] {
            assert_eq!(resolve_desktop_locale(&tag.to_uppercase()).id, id);
        }
    }

    #[test]
    fn startup_locale_prefers_explicit_choice_then_system_order() {
        assert_eq!(
            resolve_desktop_startup_locale(Some("zh"), &["en-US"]).id,
            DesktopLocaleId::ZhCn
        );
        assert_eq!(
            resolve_desktop_startup_locale(Some("EN"), &["zh-CN"]).id,
            DesktopLocaleId::En
        );
        assert_eq!(
            resolve_desktop_startup_locale(None, &["ja-JP", "zh-Hant", "en-US"]).id,
            DesktopLocaleId::Ja
        );
        assert_eq!(
            resolve_desktop_startup_locale(None, &["en-US", "zh-CN"]).id,
            DesktopLocaleId::En
        );
        assert_eq!(
            resolve_desktop_startup_locale(None, &[] as &[&str]).id,
            DesktopLocaleId::En
        );
    }

    #[test]
    fn formats_known_values_and_preserves_unknown_or_malformed_placeholders() {
        let values = HashMap::from([("name", "plugin"), ("version", "1.2.3")]);
        assert_eq!(
            format_desktop_message("{name}@{version} {missing}", &values),
            "plugin@1.2.3 {missing}"
        );
        assert_eq!(
            format_desktop_message("{{name}} {}", &values),
            "{plugin} {}"
        );
    }

    #[test]
    fn update_ready_confirmation_uses_windows_detail_only_on_win32() {
        let ready = desktop_update_ready_confirmation(EN, "1.2.3-beta", "win32");
        assert_eq!(ready.message, "Version 1.2.3-beta is ready to install");
        assert_eq!(ready.detail, EN.update_downloaded_detail_windows);
        assert_eq!(
            desktop_update_ready_confirmation(EN, "1.2.3", "darwin").detail,
            EN.update_downloaded_detail
        );
    }
}
