//! Client-composition behavior from `client/index.ts`.
//!
//! Cordis slot registration is owned by the application shell. This module implements the
//! deterministic parts of the composition in native Rust: plugin identity/injections,
//! settings conversion, locale synchronization, and first-tree sidebar auto-open.

use serde_json::Value;

pub const TIMELINE_PLUGIN_ID: &str = "@deepseek-ai/dsh-timeline";
pub const TIMELINE_CONFIG_ID: &str = "@deepseek-ai/dsh-timeline";
pub const TIMELINE_NAMESPACE: &str = "timeline";
pub const TOOL_CARD_KEY: &str = "timeline_tasks";
pub const SIDEBAR_SLOT: &str = "sidebar.right.pane.tab";
pub const TOOL_SLOT: &str = "tool.call.toolview";
pub const SETTINGS_SLOT: &str = "plugins.bundle.config";
pub const DOCK_SLOT: &str = "conversation.input.dock";
pub const DOCK_ID: &str = "timeline";
pub const DOCK_ORDER: u32 = 20;
pub const SIDEBAR_AUTO_OPEN_QUERY_WIDTH: f64 = 768.0;

pub const INJECTED_SERVICES: [&str; 7] = [
    "slots",
    "locale",
    "sidebarRightTabs",
    "sidebarRight",
    "configForms",
    "connection",
    "sessions",
];

/// Static slot contribution descriptions exactly matching the oracle registration keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotContribution {
    pub slot: &'static str,
    pub key: &'static str,
    pub locale: &'static str,
    pub order: Option<u32>,
}

pub fn slot_contributions() -> [SlotContribution; 4] {
    [
        SlotContribution {
            slot: TOOL_SLOT,
            key: TOOL_CARD_KEY,
            locale: TIMELINE_NAMESPACE,
            order: None,
        },
        SlotContribution {
            slot: SETTINGS_SLOT,
            key: TIMELINE_PLUGIN_ID,
            locale: TIMELINE_NAMESPACE,
            order: None,
        },
        SlotContribution {
            slot: SIDEBAR_SLOT,
            key: TIMELINE_PLUGIN_ID,
            locale: TIMELINE_NAMESPACE,
            order: None,
        },
        SlotContribution {
            slot: DOCK_SLOT,
            key: DOCK_ID,
            locale: TIMELINE_NAMESPACE,
            order: Some(DOCK_ORDER),
        },
    ]
}

/// Convert the flat editable period list into the host config representation.
/// Returns `None` when the first interval is absent, matching the ignored save in the oracle.
pub fn settings_save_patch(value: &Value) -> Option<Vec<(String, Value)>> {
    let periods = value.get("periods")?.as_array()?;
    let interval = periods.first()?.as_f64()?;
    let mut previous = interval;
    let mut rollup = Vec::new();
    for period in periods.iter().skip(1) {
        let period = period.as_f64()?;
        rollup.push(serde_json::json!(period / previous));
        previous = period;
    }
    let mut fields = vec![
        ("intervalMs".to_owned(), serde_json::json!(interval)),
        ("rollupFactors".to_owned(), Value::Array(rollup)),
    ];
    for key in [
        "reportsEnabled",
        "language",
        "progressDecimals",
        "segmentedProgress",
        "allowTodo",
        "autoOpenSidebar",
        "reminderIterations",
        "taskPrompt",
        "summaryPrompt",
        "levelPrompts",
    ] {
        if let Some(item) = value.get(key) {
            fields.push((key.to_owned(), item.clone()));
        }
    }
    Some(fields)
}

/// Connection/language synchronization state. A disconnected transition deliberately clears
/// `sent` so reconnecting with the same language re-sends it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocaleSync {
    sent: Option<String>,
}

impl LocaleSync {
    /// Returns the language that must be sent now, if any.
    pub fn sync(&mut self, connected: bool, language: &str) -> Option<String> {
        if !connected {
            self.sent = None;
            return None;
        }
        if self.sent.as_deref() == Some(language) {
            return None;
        }
        self.sent = Some(language.to_owned());
        Some(language.to_owned())
    }

    pub fn close(&mut self) {
        self.sent = None;
    }
}

/// First-tree auto-open state machine. The first transition no-tree → tree arms a pending
/// open; it remains pending while settings load and is consumed once accepted settings are
/// available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstTreeAutoOpen {
    has_tree: Option<bool>,
    first_tree_pending: bool,
}

impl Default for FirstTreeAutoOpen {
    fn default() -> Self {
        Self {
            has_tree: None,
            first_tree_pending: false,
        }
    }
}

impl FirstTreeAutoOpen {
    /// Observe projection/settings state. The returned boolean is the exact sidebar-open decision.
    pub fn observe(
        &mut self,
        tree_count: usize,
        settings_loading: bool,
        auto_open_enabled: bool,
        sidebar_open: bool,
        viewport_width: f64,
    ) -> bool {
        let has_tree = tree_count > 0;
        if self.has_tree != Some(true) {
            self.first_tree_pending = self.has_tree == Some(false) && has_tree;
            self.has_tree = Some(has_tree);
        }
        if !self.first_tree_pending || settings_loading {
            return false;
        }
        self.first_tree_pending = false;
        auto_open_enabled
            && has_tree
            && !sidebar_open
            && viewport_width > SIDEBAR_AUTO_OPEN_QUERY_WIDTH
    }
}

/// Sidebar tab metadata (`priority: extension`, guide order 50).
pub const SIDEBAR_KIND: &str = "timeline";
pub const SIDEBAR_PRIORITY: &str = "extension";
pub const SIDEBAR_GUIDE_ORDER: u32 = 50;

/// Deterministic composition created by `apply(ctx)`. Side-effectful Cordis registration is
/// intentionally represented as data because the native shell owns service lifecycles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineClientComposition {
    pub plugin_id: &'static str,
    pub namespace: &'static str,
    pub injected_services: [&'static str; 7],
    pub slots: [SlotContribution; 4],
    pub sidebar_kind: &'static str,
    pub sidebar_priority: &'static str,
    pub sidebar_guide_order: u32,
    pub dock_order: u32,
    pub auto_open_width_threshold: f64,
}

pub fn apply_timeline_client() -> TimelineClientComposition {
    TimelineClientComposition {
        plugin_id: TIMELINE_PLUGIN_ID,
        namespace: TIMELINE_NAMESPACE,
        injected_services: INJECTED_SERVICES,
        slots: slot_contributions(),
        sidebar_kind: SIDEBAR_KIND,
        sidebar_priority: SIDEBAR_PRIORITY,
        sidebar_guide_order: SIDEBAR_GUIDE_ORDER,
        dock_order: DOCK_ORDER,
        auto_open_width_threshold: SIDEBAR_AUTO_OPEN_QUERY_WIDTH,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_patch_composes_rollup_factors() {
        let patch = settings_save_patch(&json!({
            "periods": [60000, 300000, 900000],
            "reportsEnabled": true,
            "progressDecimals": 1
        }))
        .unwrap();
        assert!(patch.contains(&("intervalMs".into(), json!(60000.0))));
        assert!(patch.contains(&("rollupFactors".into(), json!([5.0, 3.0]))));
    }

    #[test]
    fn locale_resends_after_disconnect() {
        let mut sync = LocaleSync::default();
        assert_eq!(sync.sync(true, "en"), Some("en".into()));
        assert_eq!(sync.sync(true, "en"), None);
        assert_eq!(sync.sync(false, "en"), None);
        assert_eq!(sync.sync(true, "en"), Some("en".into()));
    }

    #[test]
    fn first_tree_open_waits_for_accepted_settings() {
        let mut state = FirstTreeAutoOpen::default();
        assert!(!state.observe(0, false, true, false, 1024.0));
        assert!(!state.observe(1, true, true, false, 1024.0));
        assert!(state.observe(1, false, true, false, 1024.0));
        assert!(!state.observe(1, false, true, false, 1024.0));
    }
}
