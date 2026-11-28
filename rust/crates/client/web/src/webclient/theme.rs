//! Token-based browser theme classes.
//!
//! Render adapters consume these class tokens rather than embedding inline
//! color or appearance logic. GPUI uses the same resolved `Theme` values
//! directly; browser/Leptos adapters can map the tokens to the external theme
//! stylesheet unchanged.

use dsh_ui_prelude::{Appearance, Platform, Theme, ThemePreference};

/// Stable class-token contract for the compiled external stylesheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ThemeClass {
    ThemeLight,
    ThemeDark,
    PlatformMacos,
    PlatformWindows,
    PlatformLinux,
    ReducedMotion,
    CustomTitlebar,
}

impl ThemeClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ThemeLight => "dsh-theme-light",
            Self::ThemeDark => "dsh-theme-dark",
            Self::PlatformMacos => "dsh-platform-macos",
            Self::PlatformWindows => "dsh-platform-windows",
            Self::PlatformLinux => "dsh-platform-linux",
            Self::ReducedMotion => "dsh-reduced-motion",
            Self::CustomTitlebar => "dsh-custom-titlebar",
        }
    }
}

/// Resolved, ordered class tokens for one browser shell frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserThemeClasses(pub Vec<&'static str>);

impl BrowserThemeClasses {
    pub fn resolve(
        preference: ThemePreference,
        system: Appearance,
        platform: Platform,
        reduced_motion: bool,
    ) -> Self {
        let appearance = preference.resolve(system);
        let mut classes = vec![
            match appearance {
                Appearance::Light => ThemeClass::ThemeLight.as_str(),
                Appearance::Dark => ThemeClass::ThemeDark.as_str(),
            },
            match platform {
                Platform::MacOs => ThemeClass::PlatformMacos.as_str(),
                Platform::Windows => ThemeClass::PlatformWindows.as_str(),
                Platform::Linux => ThemeClass::PlatformLinux.as_str(),
            },
        ];
        if reduced_motion {
            classes.push(ThemeClass::ReducedMotion.as_str());
        }
        if platform.has_custom_titlebar() {
            classes.push(ThemeClass::CustomTitlebar.as_str());
        }
        Self(classes)
    }

    pub fn from_theme(theme: &Theme, reduced_motion: bool) -> Self {
        Self::resolve(
            theme.preference,
            theme.system,
            theme.platform,
            reduced_motion,
        )
    }

    /// Browser `class` attribute form. Ordering is deterministic and semantic;
    /// no inline style string is ever produced by this contract.
    pub fn class_attribute(&self) -> String {
        self.0.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_are_semantic_tokens_without_inline_values() {
        let classes = BrowserThemeClasses::resolve(
            ThemePreference::System,
            Appearance::Dark,
            Platform::Windows,
            true,
        );
        assert_eq!(
            classes.0,
            [
                "dsh-theme-dark",
                "dsh-platform-windows",
                "dsh-reduced-motion",
                "dsh-custom-titlebar"
            ]
        );
        assert!(!classes.class_attribute().contains("style="));
        assert!(!classes.class_attribute().contains('#'));
    }

    #[test]
    fn explicit_preferences_override_the_system_appearance() {
        let classes = BrowserThemeClasses::resolve(
            ThemePreference::Light,
            Appearance::Dark,
            Platform::MacOs,
            false,
        );
        assert_eq!(
            classes.class_attribute(),
            "dsh-theme-light dsh-platform-macos"
        );
    }
}
