//! Native appearance and font settings.

use dsh_prelude::serde_json::Value;
use dsh_ui_prelude::gpui::{App, SharedString};

pub use dsh_ui_prelude::assets::{DshAssets, register_brand_fonts};
pub use dsh_ui_prelude::{metrics, theme::*};

mod dictionaries;
pub use dictionaries::DICTIONARIES;

pub const SETTINGS_NAMESPACE: &str = "theme";
pub const LOCALE_NAMESPACE: &str = "settings.theme";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontRole {
    Text,
    Code,
    Terminal,
}

impl FontRole {
    pub const ALL: [Self; 3] = [Self::Text, Self::Code, Self::Terminal];

    pub const fn spec(self) -> FontSpec {
        let (size_field, family_field, max, default) = match self {
            Self::Text => ("fontSize", "textFontFamily", 22, 14),
            Self::Code => ("codeFontSize", "codeFontFamily", 16, 11),
            Self::Terminal => ("terminalFontSize", "terminalFontFamily", 20, 13),
        };
        FontSpec {
            size_field,
            family_field,
            min: 10,
            max,
            default,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FontSpec {
    pub size_field: &'static str,
    pub family_field: &'static str,
    pub min: u8,
    pub max: u8,
    pub default: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FontSetting {
    size: u8,
    family: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeSettings {
    pub preference: ThemePreference,
    fonts: [FontSetting; 3],
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            preference: ThemePreference::System,
            fonts: FontRole::ALL.map(|role| FontSetting {
                size: role.spec().default,
                family: String::new(),
            }),
        }
    }
}

impl ThemeSettings {
    pub fn from_value(value: &Value) -> Result<Self, &'static str> {
        let fields = value.as_object().ok_or(SETTINGS_NAMESPACE)?;
        let mut settings = Self::default();
        if let Some(preference) = fields.get("preference") {
            settings.preference = match preference.as_str() {
                Some("system") => ThemePreference::System,
                Some("light") => ThemePreference::Light,
                Some("dark") => ThemePreference::Dark,
                _ => return Err("preference"),
            };
        }
        for role in FontRole::ALL {
            let spec = role.spec();
            if let Some(size) = fields.get(spec.size_field) {
                let size = size
                    .as_f64()
                    .filter(|size| {
                        size.fract() == 0.0
                            && (f64::from(spec.min)..=f64::from(spec.max)).contains(size)
                    })
                    .ok_or(spec.size_field)?;
                settings.set_size(role, size as u8)?;
            }
            if let Some(family) = fields.get(spec.family_field) {
                settings.set_family(role, family.as_str().ok_or(spec.family_field)?);
            }
        }
        Ok(settings)
    }

    pub fn size(&self, role: FontRole) -> u8 {
        self.fonts[role as usize].size
    }

    pub fn set_size(&mut self, role: FontRole, size: u8) -> Result<(), &'static str> {
        let spec = role.spec();
        if !(spec.min..=spec.max).contains(&size) {
            return Err(spec.size_field);
        }
        self.fonts[role as usize].size = size;
        Ok(())
    }

    pub fn family(&self, role: FontRole) -> &str {
        &self.fonts[role as usize].family
    }

    pub fn set_family(&mut self, role: FontRole, value: &str) {
        self.fonts[role as usize].family = normalize_font_family(value);
    }

    pub fn resolve(&self, cx: &App, system: Appearance, platform: Platform) -> ResolvedTheme {
        let mut theme = Theme::new(self.preference, system, platform);
        theme.typography.resolve_installed(cx);
        let installed = cx.text_system().all_font_names();
        let pick = |role: FontRole, default: SharedString| {
            let generic = if role == FontRole::Text {
                &theme.typography.text_family
            } else {
                &theme.typography.code_family
            };
            for candidate in font_names(self.family(role)) {
                if GENERIC_FAMILIES
                    .iter()
                    .any(|name| candidate.eq_ignore_ascii_case(name))
                {
                    return generic.clone();
                }
                if let Some(name) = installed
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(&candidate))
                {
                    return SharedString::from(name.to_string());
                }
            }
            default
        };
        let terminal_family = pick(FontRole::Terminal, theme.typography.code_family.clone());
        let text_family = pick(FontRole::Text, theme.typography.text_family.clone());
        let code_family = pick(FontRole::Code, theme.typography.code_family.clone());
        theme.typography.text_family = text_family;
        theme.typography.code_family = code_family;
        theme.typography.content_font_size = f32::from(self.size(FontRole::Text));
        theme.typography.code_font_size = f32::from(self.size(FontRole::Code));
        ResolvedTheme {
            theme,
            terminal_family,
            terminal_size: self.size(FontRole::Terminal),
        }
    }
}

pub struct ResolvedTheme {
    pub theme: Theme,
    pub terminal_family: SharedString,
    pub terminal_size: u8,
}

const GENERIC_FAMILIES: &[&str] = &[
    "serif",
    "sans-serif",
    "monospace",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "emoji",
    "math",
    "fangsong",
    "-apple-system",
    "blinkmacsystemfont",
];

fn font_names(value: &str) -> impl Iterator<Item = String> + '_ {
    value
        .split(',')
        .map(|name| {
            name.chars()
                .filter(|&c| {
                    !matches!(
                        c,
                        '"' | '\'' | '\\' | '<' | '>' | '\0'..='\u{1f}' | '\u{7f}'
                    )
                })
                .collect::<String>()
                .split(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|name| !name.is_empty())
}

pub fn normalize_font_family(value: &str) -> String {
    font_names(value)
        .map(|name| {
            if GENERIC_FAMILIES
                .iter()
                .any(|generic| name.eq_ignore_ascii_case(generic))
            {
                name
            } else {
                format!("\"{name}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn adopts_whole_section_and_rejects_invalid_role_ranges() {
        let settings =
            ThemeSettings::from_value(&json!({"preference":"dark","terminalFontSize":20})).unwrap();
        assert_eq!(
            settings.preference.resolve(Appearance::Light),
            Appearance::Dark
        );
        assert_eq!(FontRole::ALL.map(|role| settings.size(role)), [14, 11, 20]);
        assert_eq!(
            ThemeSettings::from_value(&json!({"codeFontSize":17})),
            Err("codeFontSize")
        );
        assert_eq!(
            ThemeSettings::from_value(&json!({"fontSize":14.5})),
            Err("fontSize")
        );
    }

    #[test]
    fn font_family_lists_preserve_order_and_normalize_idempotently() {
        let normalized = normalize_font_family("  'PingFang   SC', ,,monospace, <Con>solas\\ ");
        assert_eq!(normalized, "\"PingFang SC\", monospace, \"Consolas\"");
        assert_eq!(normalize_font_family(&normalized), normalized);
    }
}
