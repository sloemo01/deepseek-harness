//! Theme preferences stored in the Host user-settings document.

use serde::{Deserialize, Serialize};

pub const THEME_SETTINGS_NAMESPACE: &str = "ui-theme";
pub const THEME_PREFERENCE_FIELD: &str = "preference";
pub const FONT_SIZE_FIELD: &str = "fontSize";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontRole {
    Text,
    Code,
    Terminal,
}

impl FontRole {
    pub const ALL: [Self; 3] = [Self::Text, Self::Code, Self::Terminal];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Code => "code",
            Self::Terminal => "terminal",
        }
    }
    pub fn spec(self) -> FontSizeSpec {
        match self {
            Self::Text => FontSizeSpec {
                field: "fontSize",
                variable: "--dsh-content-font-size",
                min: 10,
                max: 22,
                default: 14,
            },
            Self::Code => FontSizeSpec {
                field: "codeFontSize",
                variable: "--dsh-code-font-size",
                min: 10,
                max: 16,
                default: 11,
            },
            Self::Terminal => FontSizeSpec {
                field: "terminalFontSize",
                variable: "--dsh-terminal-font-size",
                min: 10,
                max: 20,
                default: 13,
            },
        }
    }
    pub fn family_field(self) -> &'static str {
        match self {
            Self::Text => "textFontFamily",
            Self::Code => "codeFontFamily",
            Self::Terminal => "terminalFontFamily",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontSizeSpec {
    pub field: &'static str,
    pub variable: &'static str,
    pub min: u32,
    pub max: u32,
    pub default: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontSizes {
    pub text: u32,
    pub code: u32,
    pub terminal: u32,
}

impl Default for FontSizes {
    fn default() -> Self {
        Self {
            text: 14,
            code: 11,
            terminal: 13,
        }
    }
}

impl FontSizes {
    pub fn get(&self, role: FontRole) -> u32 {
        match role {
            FontRole::Text => self.text,
            FontRole::Code => self.code,
            FontRole::Terminal => self.terminal,
        }
    }
    pub fn with(&self, role: FontRole, value: u32) -> Self {
        let mut next = *self;
        match role {
            FontRole::Text => next.text = value,
            FontRole::Code => next.code = value,
            FontRole::Terminal => next.terminal = value,
        }
        next
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FontFamilies {
    pub text: String,
    pub code: String,
    pub terminal: String,
}

impl FontFamilies {
    pub fn get(&self, role: FontRole) -> &str {
        match role {
            FontRole::Text => &self.text,
            FontRole::Code => &self.code,
            FontRole::Terminal => &self.terminal,
        }
    }
    pub fn with(&self, role: FontRole, value: String) -> Self {
        let mut next = self.clone();
        match role {
            FontRole::Text => next.text = value,
            FontRole::Code => next.code = value,
            FontRole::Terminal => next.terminal = value,
        }
        next
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeSettings {
    pub preference: ThemePreference,
    #[serde(rename = "fontSize")]
    pub font_size: u32,
    #[serde(rename = "codeFontSize")]
    pub code_font_size: u32,
    #[serde(rename = "terminalFontSize")]
    pub terminal_font_size: u32,
    #[serde(rename = "textFontFamily")]
    pub text_font_family: String,
    #[serde(rename = "codeFontFamily")]
    pub code_font_family: String,
    #[serde(rename = "terminalFontFamily")]
    pub terminal_font_family: String,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            preference: ThemePreference::System,
            font_size: 14,
            code_font_size: 11,
            terminal_font_size: 13,
            text_font_family: String::new(),
            code_font_family: String::new(),
            terminal_font_family: String::new(),
        }
    }
}

impl ThemeSettings {
    pub fn font_sizes(&self) -> FontSizes {
        FontSizes {
            text: self.font_size,
            code: self.code_font_size,
            terminal: self.terminal_font_size,
        }
    }
    pub fn font_families(&self) -> FontFamilies {
        FontFamilies {
            text: normalize_font_family(&self.text_font_family),
            code: normalize_font_family(&self.code_font_family),
            terminal: normalize_font_family(&self.terminal_font_family),
        }
    }
}

pub fn font_family_variable(role: FontRole) -> String {
    format!("--dsh-font-family-{}", role.as_str())
}

pub fn is_font_size(role: FontRole, px: u32) -> bool {
    let spec = role.spec();
    px >= spec.min && px <= spec.max
}

/// Normalize user input into a CSS font-family list. Quotes, backslashes,
/// angle brackets, and control characters are dropped; every non-generic name
/// is double quoted so the result is safe in inline CSS and boot scripts.
pub fn normalize_font_family(value: &str) -> String {
    const GENERIC: &[&str] = &[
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
    value
        .split(',')
        .map(|name| {
            name.chars()
                .filter(|c| !matches!(c, '"' | '\'' | '\\' | '<' | '>') && !c.is_control())
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|name| !name.is_empty())
        .map(|name| {
            if GENERIC.contains(&name.to_ascii_lowercase().as_str()) {
                name
            } else {
                format!("\"{name}\"")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}
