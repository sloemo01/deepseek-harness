//! Platform-neutral theme identity, preference and typography-scale types.

pub mod assets;
pub mod palette;
mod palette_fields;
pub mod runtime;
pub mod settings;
pub mod tokens;
pub mod web;

pub use web::{ColorScheme, FontSettings, ThemeMode, ThemeTokens, ThemeVariable};

use serde::{Deserialize, Serialize};

/// Resolved light/dark appearance (`body` vs `body[data-ds-dark-theme]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    Dark,
}

impl Appearance {
    pub fn is_dark(self) -> bool {
        self == Self::Dark
    }
}

/// The user's theme setting: follow the OS or pin one appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn resolve(self, system: Appearance) -> Appearance {
        match self {
            Self::System => system,
            Self::Light => Appearance::Light,
            Self::Dark => Appearance::Dark,
        }
    }

    /// Settings cycle order: follow system → light → dark.
    pub fn next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// Host platform, mirroring `html[data-platform]` plus the Windows titlebar mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// macOS draws the sidebar over window vibrancy instead of an opaque fill.
    pub fn has_vibrancy(self) -> bool {
        self == Self::MacOs
    }

    /// Windows hides the system titlebar and draws a 40px custom one.
    pub fn has_custom_titlebar(self) -> bool {
        self == Self::Windows
    }
}

/// Surface elevation tier selecting the scrollbar thumb pair (`scrollbar.css`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Elevation {
    L1,
    L2,
}

/// One platform-neutral font-size/line-height/weight triple in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextScaleToken {
    pub size: f32,
    pub line_height: f32,
    pub weight: f32,
}

impl TextScaleToken {
    pub const fn new(size: f32, line_height: f32, weight: f32) -> Self {
        Self {
            size,
            line_height,
            weight,
        }
    }
}

/// Content typography scale (`gradient-shadow-text.css`). Rendering adapters
/// map these scalar values to GPUI font weights or CSS custom properties.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypographyScale {
    pub content_font_size: f32,
    pub code_font_size: f32,
}

impl Default for TypographyScale {
    fn default() -> Self {
        Self {
            content_font_size: 14.0,
            code_font_size: 11.0,
        }
    }
}

impl TypographyScale {
    pub fn set_content_font_size(&mut self, size: f32) {
        self.content_font_size = size.round().clamp(10.0, 22.0);
    }

    /// `--dsh-content-font-delta`.
    pub fn delta(&self) -> f32 {
        self.content_font_size - 14.0
    }

    /// `--dsh-content-font-size-secondary`: size − 1 through 14px, then size − 2.
    pub fn secondary_size(&self) -> f32 {
        (self.content_font_size - 1.0).min((self.content_font_size - 2.0).max(13.0))
    }

    fn secondary_delta(&self) -> f32 {
        self.secondary_size() - 13.0
    }

    pub fn markdown_h1(&self) -> TextScaleToken {
        TextScaleToken::new(21.0 + self.delta(), 30.0 + self.delta(), 700.0)
    }
    pub fn markdown_h2(&self) -> TextScaleToken {
        TextScaleToken::new(19.0 + self.delta(), 28.0 + self.delta(), 700.0)
    }
    pub fn markdown_h3(&self) -> TextScaleToken {
        TextScaleToken::new(18.0 + self.delta(), 26.0 + self.delta(), 700.0)
    }
    pub fn markdown_h4(&self) -> TextScaleToken {
        TextScaleToken::new(self.content_font_size, 24.0 + self.delta(), 600.0)
    }
    pub fn markdown_base(&self) -> TextScaleToken {
        TextScaleToken::new(self.content_font_size, 24.0 + self.delta(), 400.0)
    }
    pub fn markdown_strong(&self) -> TextScaleToken {
        TextScaleToken::new(self.content_font_size, 24.0 + self.delta(), 600.0)
    }
    pub fn markdown_table(&self) -> TextScaleToken {
        TextScaleToken::new(self.secondary_size(), 22.0 + self.secondary_delta(), 400.0)
    }
    pub fn markdown_table_head(&self) -> TextScaleToken {
        TextScaleToken::new(self.secondary_size(), 22.0 + self.secondary_delta(), 500.0)
    }
    pub fn markdown_small(&self) -> TextScaleToken {
        TextScaleToken::new(12.0, 20.0, 400.0)
    }
    /// Composer draft (`InputBar.module.css` `.card`).
    pub fn composer(&self) -> TextScaleToken {
        TextScaleToken::new(self.content_font_size, 24.0 + self.delta(), 400.0)
    }
}

/// RGBA color channels in the normalized 0–1 space shared by CSS and GPUI.
/// Token tables remain adapter-neutral; renderers convert once at their edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorRgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_size_follows_css_ladder() {
        let mut scale = TypographyScale::default();
        for (size, secondary) in [(10.0, 9.0), (14.0, 13.0), (15.0, 13.0), (22.0, 20.0)] {
            scale.set_content_font_size(size);
            assert_eq!(scale.secondary_size(), secondary);
        }
    }
}
