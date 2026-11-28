//! Platform-neutral semantic accessibility metadata.
//!
//! GPUI and browser adapters render different element types, but both consume
//! the same role/live-region/name projection. Labels are already localized by
//! `BrowserLocalizer`; this module never invents English fallback copy.

use dsh_ui_prelude::gpui::SharedString;

use super::locale::BrowserCopyKey;

/// Semantic roles needed by the browser shell adapters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SemanticRole {
    Status,
    Alert,
    ProgressBar,
    Navigation,
    Dialog,
    Button,
    Image,
}

impl SemanticRole {
    pub const fn aria_role(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Alert => "alert",
            Self::ProgressBar => "progressbar",
            Self::Navigation => "navigation",
            Self::Dialog => "dialog",
            Self::Button => "button",
            Self::Image => "img",
        }
    }
}

/// Politeness for dynamic browser/live-region announcements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LiveRegion {
    Polite,
    Assertive,
}

impl LiveRegion {
    pub const fn aria_live(self) -> &'static str {
        match self {
            Self::Polite => "polite",
            Self::Assertive => "assertive",
        }
    }
}

/// One semantic node in the accessibility tree projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessibilityNode {
    pub role: SemanticRole,
    pub label: SharedString,
    pub copy_key: Option<BrowserCopyKey>,
    pub live: Option<LiveRegion>,
    pub value_now: Option<u16>,
    pub value_max: Option<u16>,
}

impl AccessibilityNode {
    pub fn labelled(role: SemanticRole, copy_key: BrowserCopyKey, label: SharedString) -> Self {
        Self {
            role,
            label,
            copy_key: Some(copy_key),
            live: None,
            value_now: None,
            value_max: None,
        }
    }

    pub fn live(mut self, live: LiveRegion) -> Self {
        self.live = Some(live);
        self
    }

    pub fn progress_value(mut self, now: u16, max: u16) -> Self {
        self.value_now = Some(now);
        self.value_max = Some(max);
        self
    }
}

/// Render-adapter boundary for semantic metadata. A browser adapter maps these
/// fields to ARIA attributes; a GPUI adapter maps them to the platform
/// accessibility object when that backend exposes one.
pub trait AccessibilityAdapter {
    fn present(&mut self, node: &AccessibilityNode);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semantic_nodes_carry_exact_aria_contracts() {
        let node = AccessibilityNode::labelled(
            SemanticRole::ProgressBar,
            BrowserCopyKey::LoadingHistory,
            "Loading history…".into(),
        )
        .live(LiveRegion::Polite)
        .progress_value(180, 288);
        assert_eq!(node.role.aria_role(), "progressbar");
        assert_eq!(node.live.map(LiveRegion::aria_live), Some("polite"));
        assert_eq!(node.value_now, Some(180));
        assert_eq!(node.value_max, Some(288));
    }
}
