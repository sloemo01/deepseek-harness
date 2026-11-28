//! Bounded memory contracts for browser localization, theme, accessibility, and styling.
//!
//! These seams are shell metadata, not transcript/media storage. They retain no
//! user-content collections, no runtime stylesheet text, and no growable cache.
//! The generated locale table is finite and immutable; projections below use
//! fixed-count vectors bounded by the closed theme/accessibility vocabularies.

use dsh_ui_prelude::Locale;

use super::accessibility::AccessibilityNode;
use super::locale::BrowserCopyKey;
use super::styling::REQUIRED_STYLESHEETS;
use super::theme::BrowserThemeClasses;

/// Maximum tokens in one resolved browser shell class list: appearance,
/// platform, reduced motion, and custom titlebar.
pub const MAX_THEME_CLASS_TOKENS: usize = 4;
/// Boot accessibility is one live progress node or one failure alert.
pub const MAX_BOOT_ACCESSIBILITY_NODES: usize = 1;
/// The product shell declares a closed compile-time stylesheet input set:
/// oracle shell/theme sheets plus the two native Leptos component sheets.
pub const MAX_EXTERNAL_STYLESHEETS: usize = 12;
/// The product shell declares exactly six compile-time stylesheet inputs:
/// base, brand font, foundation, theme, shell, and bounded geometry tokens.
pub const MAX_EXTERNAL_STYLESHEETS: usize = 6;
/// Shipped locales are a closed generated set.
pub const MAX_SHIPPED_LOCALES: usize = 8;
/// Browser shell copy keys are closed and typed.
pub const MAX_BROWSER_COPY_KEYS: usize = 16;

/// Measured retained state for one browser-shell projection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrowserShellMemoryProfile {
    pub theme_class_tokens: usize,
    pub boot_accessibility_nodes: usize,
    pub external_stylesheets: usize,
    pub shipped_locales: usize,
    pub browser_copy_keys: usize,
    /// Runtime caches retained by these seams. This must remain zero: catalog
    /// lookup uses the finite generated table and there is no media/transcript
    /// state in the localization/styling lane.
    pub retained_runtime_caches: usize,
}

impl BrowserShellMemoryProfile {
    pub fn measure(theme_classes: &BrowserThemeClasses, boot_nodes: &[AccessibilityNode]) -> Self {
        Self {
            theme_class_tokens: theme_classes.0.len(),
            boot_accessibility_nodes: boot_nodes.len(),
            external_stylesheets: REQUIRED_STYLESHEETS.len(),
            shipped_locales: Locale::ALL.len(),
            browser_copy_keys: BrowserCopyKey::ALL.len(),
            retained_runtime_caches: 0,
        }
    }
}

/// A violated fixed browser-shell memory budget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryBudgetViolation {
    pub field: &'static str,
    pub actual: usize,
    pub maximum: usize,
}

/// Validate fixed-count memory state. Violations are exact and loud rather
/// than silently dropping accessibility or theme metadata.
pub fn validate_memory_budget(
    profile: &BrowserShellMemoryProfile,
) -> Result<(), MemoryBudgetViolation> {
    let check = |field: &'static str, actual: usize, maximum: usize| {
        (actual <= maximum)
            .then_some(())
            .ok_or(MemoryBudgetViolation {
                field,
                actual,
                maximum,
            })
    };
    check(
        "theme_class_tokens",
        profile.theme_class_tokens,
        MAX_THEME_CLASS_TOKENS,
    )?;
    check(
        "boot_accessibility_nodes",
        profile.boot_accessibility_nodes,
        MAX_BOOT_ACCESSIBILITY_NODES,
    )?;
    check(
        "external_stylesheets",
        profile.external_stylesheets,
        MAX_EXTERNAL_STYLESHEETS,
    )?;
    check(
        "shipped_locales",
        profile.shipped_locales,
        MAX_SHIPPED_LOCALES,
    )?;
    check(
        "browser_copy_keys",
        profile.browser_copy_keys,
        MAX_BROWSER_COPY_KEYS,
    )?;
    check(
        "retained_runtime_caches",
        profile.retained_runtime_caches,
        0,
    )
}

#[cfg(test)]
mod tests {
    use dsh_ui_prelude::{Appearance, Platform, ThemePreference};

    use super::*;
    use crate::units::u143c::{Copy, Progress};
    use crate::webclient::app::boot_accessibility;

    #[test]
    fn worst_case_shell_projection_stays_inside_fixed_memory_budget() {
        let theme = BrowserThemeClasses::resolve(
            ThemePreference::System,
            Appearance::Dark,
            Platform::Windows,
            true,
        );
        let progress = Progress::default();
        let boot = boot_accessibility(&progress, &Copy::default());
        let profile = BrowserShellMemoryProfile::measure(&theme, &boot);
        assert_eq!(profile.theme_class_tokens, 4);
        assert_eq!(profile.boot_accessibility_nodes, 1);
        assert_eq!(profile.external_stylesheets, 12);
        assert_eq!(profile.external_stylesheets, 6);
        assert_eq!(profile.shipped_locales, 8);
        assert_eq!(profile.browser_copy_keys, 16);
        assert_eq!(profile.retained_runtime_caches, 0);
        validate_memory_budget(&profile).unwrap();
    }

    #[test]
    fn memory_budget_violations_are_exact() {
        let mut profile = BrowserShellMemoryProfile::default();
        profile.retained_runtime_caches = 1;
        assert_eq!(
            validate_memory_budget(&profile).unwrap_err(),
            MemoryBudgetViolation {
                field: "retained_runtime_caches",
                actual: 1,
                maximum: 0,
            }
        );
    }
}
