//! Browser-shell presentation composition seams.

use dsh_ui_prelude::gpui::SharedString;

use super::accessibility::{AccessibilityNode, LiveRegion, SemanticRole};
use super::locale::{BrowserCopyKey, BrowserLocalizer};
use crate::units::u143c::{Copy, Progress};

/// Localized semantic metadata for conversation navigation chrome.
pub fn navigation_accessibility(localizer: &BrowserLocalizer) -> AccessibilityNode {
    AccessibilityNode::labelled(
        SemanticRole::Navigation,
        BrowserCopyKey::TurnNavigationLabel,
        localizer.text(BrowserCopyKey::TurnNavigationLabel),
    )
}

/// Project boot progress into semantic nodes. Boot copy itself remains the
/// fixed pre-locale contract; accessibility structure is explicit even before
/// the localized feature composition mounts.
pub fn boot_accessibility(progress: &Progress, copy: &Copy) -> Vec<AccessibilityNode> {
    if progress.failure().is_some() || !progress.failed_entries().is_empty() {
        return vec![AccessibilityNode {
            role: SemanticRole::Alert,
            label: copy.failed.clone(),
            copy_key: None,
            live: Some(LiveRegion::Assertive),
            value_now: None,
            value_max: None,
        }];
    }
    vec![AccessibilityNode {
        role: SemanticRole::ProgressBar,
        label: SharedString::from(copy.loading.to_string()),
        copy_key: None,
        live: Some(LiveRegion::Polite),
        value_now: Some(progress.arc_degrees()),
        value_max: Some(288),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u143c::State;
    use dsh_ui_prelude::Locale;

    #[test]
    fn localized_navigation_label_is_semantic_metadata() {
        let localizer = BrowserLocalizer::new(Locale::Zh);
        let node = navigation_accessibility(&localizer);
        assert_eq!(node.role.aria_role(), "navigation");
        assert_eq!(node.label, "轮次导航");
        assert_eq!(node.copy_key, Some(BrowserCopyKey::TurnNavigationLabel));
    }

    #[test]
    fn boot_progress_and_failure_have_distinct_live_semantics() {
        let mut progress = Progress::default();
        progress.set_total(2);
        progress.update("a".into(), State::Active);
        let copy = Copy::default();
        let loading = boot_accessibility(&progress, &copy);
        assert_eq!(loading[0].role, SemanticRole::ProgressBar);
        assert_eq!(loading[0].live, Some(LiveRegion::Polite));
        assert_eq!(loading[0].value_now, Some(180));
        progress.fail("failed".into());
        let failure = boot_accessibility(&progress, &copy);
        assert_eq!(failure[0].role, SemanticRole::Alert);
        assert_eq!(failure[0].live, Some(LiveRegion::Assertive));
    }
}
