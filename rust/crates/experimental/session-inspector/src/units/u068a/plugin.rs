//! Native Session Inspector contribution contract.

use super::locales::{self, NS};

pub const SESSION_INSPECTOR_PLUGIN_ID: &str = "@deepseek-ai/dsh-experimental-session-inspector";
pub const SESSION_INSPECTOR_TAB_KIND: &str = "session-inspector-log";
pub const SESSION_INSPECTOR_GUIDE_ID: &str = "open";
pub const SESSION_INSPECTOR_GUIDE_ORDER: i32 = 60;

/// The localized sidebar contribution exactly matching the browser plugin registration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionInspectorContribution {
    pub id: &'static str,
    pub kind: &'static str,
    pub locale_namespace: &'static str,
    pub title_key: &'static str,
    pub guide_id: &'static str,
    pub guide_order: i32,
    pub guide_title_key: &'static str,
    pub guide_description_key: &'static str,
}

/// Construct the contribution registered for the plugin lifetime.
pub fn session_inspector_contribution() -> SessionInspectorContribution {
    SessionInspectorContribution {
        id: SESSION_INSPECTOR_PLUGIN_ID,
        kind: SESSION_INSPECTOR_TAB_KIND,
        locale_namespace: NS,
        title_key: "tab.title",
        guide_id: SESSION_INSPECTOR_GUIDE_ID,
        guide_order: SESSION_INSPECTOR_GUIDE_ORDER,
        guide_title_key: "tab.title",
        guide_description_key: "tab.description",
    }
}

impl SessionInspectorContribution {
    pub fn title<'a>(&self, language: &'a str) -> &'a str {
        locales::localize(language, self.title_key)
    }

    pub fn guide_title<'a>(&self, language: &'a str) -> &'a str {
        locales::localize(language, self.guide_title_key)
    }

    pub fn guide_description<'a>(&self, language: &'a str) -> &'a str {
        locales::localize(language, self.guide_description_key)
    }
}

/// Services required by the legacy cordis plugin, retained as an explicit native dependency
/// contract so composition failures remain loud instead of becoming absent UI.
pub const INJECTED_SERVICES: [&str; 6] = [
    "slots",
    "locale",
    "sessions",
    "uiSession",
    "uiConversation",
    "sidebarRightTabs",
];
