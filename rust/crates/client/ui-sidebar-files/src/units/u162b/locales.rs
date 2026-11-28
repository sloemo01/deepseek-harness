//! `sidebarFiles` namespace dictionaries and lookup helpers.
//!
//! The first GPUI migration unit already transcribed these dictionaries
//! verbatim. This owner module exposes them at the boundary assigned to
//! `locales.ts` rather than duplicating 500 lines of copy that must remain identical.

use dsh_ui_prelude::Locale;

pub use crate::units::u162a::locales::{
    DE, EN, ES, FR, JA, PT, RU, ZH, copy, interpolate, translate,
};

/// Locale namespace registered by the client plugin.
pub const SIDEBAR_FILES_NS: &str = "sidebarFiles";

/// All dictionaries in registration order and exact source language order.
pub const DICTIONARIES: [(Locale, &[(&str, &str)]); 8] = [
    (Locale::Zh, ZH),
    (Locale::En, EN),
    (Locale::Ja, JA),
    (Locale::Es, ES),
    (Locale::Fr, FR),
    (Locale::De, DE),
    (Locale::Ru, RU),
    (Locale::Pt, PT),
];

/// A type-level key union is not expressible as string literals in stable Rust;
/// these constants name the complete `SidebarFilesKey` set for typed callers.
pub mod keys {
    pub const SHORTCUT_NO_SESSION: &str = "shortcut.noSession";
    pub const TYPE_LABEL: &str = "type.label";
    pub const GUIDE_TITLE: &str = "guide.title";
    pub const GUIDE_DESCRIPTION: &str = "guide.description";
    pub const LOADING: &str = "loading";
    pub const EMPTY: &str = "empty";
    pub const EMPTY_HIDDEN: &str = "emptyHidden";
    pub const TRUNCATED: &str = "truncated";
    pub const NO_WORKSPACE: &str = "noWorkspace";
    pub const RELOAD: &str = "reload";
    pub const AUTO_REFRESH: &str = "autoRefresh";
    pub const AUTO_REFRESH_ENABLE: &str = "autoRefresh.enable";
    pub const AUTO_REFRESH_DISABLE: &str = "autoRefresh.disable";
    pub const ENTRY_OTHER: &str = "entry.other";
    pub const ENTRY_NO_VIEWER: &str = "entry.noViewer";
    pub const NAVIGATOR_SHOW: &str = "navigator.show";
    pub const NAVIGATOR_HIDE: &str = "navigator.hide";
    pub const NAVIGATOR_RESIZE: &str = "navigator.resize";
    pub const ERROR_NOT_FOUND: &str = "error.notFound";
    pub const ERROR_OUTSIDE_WORKSPACE: &str = "error.outsideWorkspace";
    pub const ERROR_NOT_DIRECTORY: &str = "error.notDirectory";
    pub const ERROR_UNAVAILABLE: &str = "error.unavailable";
    pub const SEARCH_PLACEHOLDER: &str = "search.placeholder";
    pub const SEARCH_SETTINGS: &str = "search.settings";
    pub const SEARCH_CLEAR: &str = "search.clear";
    pub const SEARCH_SHOW_HIDDEN: &str = "search.showHidden";
    pub const SEARCH_RESULTS: &str = "search.results";
    pub const SEARCH_EMPTY: &str = "search.empty";
    pub const SEARCH_EMPTY_HINT_HIDDEN: &str = "search.emptyHint.hidden";
    pub const SEARCH_EMPTY_HINT_EXCLUDED: &str = "search.emptyHint.excluded";
    pub const SEARCH_EMPTY_HINT_BOTH: &str = "search.emptyHint.both";
    pub const SEARCH_EMPTY_HINT_IGNORED: &str = "search.emptyHint.ignored";
    pub const SEARCH_EMPTY_HINT_HIDDEN_IGNORED: &str = "search.emptyHint.hiddenIgnored";
    pub const SEARCH_EMPTY_HINT_EXCLUDED_IGNORED: &str = "search.emptyHint.excludedIgnored";
    pub const SEARCH_EMPTY_HINT_ALL: &str = "search.emptyHint.all";
    pub const SEARCH_EMPTY_HINT_LABEL: &str = "search.emptyHint.label";
    pub const SEARCH_TRUNCATED: &str = "search.truncated";
    pub const SEARCH_INCOMPLETE: &str = "search.incomplete";
    pub const SEARCH_FAILED: &str = "search.failed";
    pub const SEARCH_RETRY: &str = "search.retry";
    pub const SETTINGS_TITLE: &str = "settings.title";
    pub const SETTINGS_DESCRIPTION: &str = "settings.description";
    pub const SETTINGS_RESPECT_GITIGNORE: &str = "settings.respectGitignore";
    pub const SETTINGS_ADD: &str = "settings.add";
    pub const SETTINGS_CLOSE: &str = "settings.close";
    pub const SETTINGS_RESTORE: &str = "settings.restore";
    pub const SETTINGS_REMOVE: &str = "settings.remove";
    pub const SETTINGS_TOGGLE: &str = "settings.toggle";
    pub const SETTINGS_INVALID_EMPTY: &str = "settings.invalid.empty";
    pub const SETTINGS_INVALID_NUL: &str = "settings.invalid.nul";
    pub const SETTINGS_INVALID_ABSOLUTE: &str = "settings.invalid.absolute";
    pub const SETTINGS_INVALID_PARENT: &str = "settings.invalid.parent";
    pub const SETTINGS_INVALID_GLOB: &str = "settings.invalid.glob";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dictionary_has_the_same_key_set() {
        let zh: std::collections::BTreeSet<_> = ZH.iter().map(|(key, _)| *key).collect();
        for (_, table) in DICTIONARIES {
            let keys: std::collections::BTreeSet<_> = table.iter().map(|(key, _)| *key).collect();
            assert_eq!(keys, zh);
        }
    }

    #[test]
    fn lookup_interpolates_without_template_recursion() {
        assert_eq!(
            copy(Locale::En, "error.unavailable", &[("message", "{message}")]),
            "Read failed: {message}"
        );
    }
}
