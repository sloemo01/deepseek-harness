//! `subagent` namespace locale facade for the sidebar-chat migration unit.
//!
//! The complete verbatim dictionaries were already implemented in this crate's
//! `u156a::copy` while the migration ownership was split. This unit exposes that
//! implementation as the authoritative behavior for its assigned `locales.ts`
//! surface instead of duplicating eight large tables and risking copy drift.

pub use crate::units::u156a::copy::{NS, SubagentCopy, interpolate, lookup};

/// Complete key domain of the namespace; zh is the source of truth and every
/// shipped dictionary is key-identical.
pub const KEYS: [&str; 46] = [
    "section.title",
    "indicator.running",
    "progress.completed",
    "progress.active",
    "progress.inactive",
    "progress.external",
    "list.more",
    "list.less",
    "list.foldName",
    "duration.seconds",
    "duration.minutes",
    "duration.hours",
    "duration.days",
    "duration.daysHours",
    "duration.months",
    "duration.monthsDays",
    "duration.years",
    "duration.yearsMonths",
    "duration.exactDays",
    "tokens.thousand",
    "tokens.million",
    "tokens.total",
    "hover.owner",
    "loading.label",
    "load.idle",
    "load.error",
    "retry",
    "mode.external",
    "mode.oneShot",
    "mode.continuable",
    "mode.unknown",
    "readonly.unknown.body",
    "activity.running",
    "activity.completed",
    "activity.inactive",
    "branch.collapse",
    "branch.expand",
    "switcher.aria",
    "tree.aria",
    "open.sidebar",
    "open.floatWindow",
    "open.sidebar.aria",
    "sidebar.chat",
    "readonly.oneShot.title",
    "readonly.title",
    "readonly.oneShot.body",
];

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::Locale;

    #[test]
    fn all_declared_keys_exist_in_every_locale() {
        for locale in [
            Locale::Zh,
            Locale::En,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in KEYS {
                assert!(lookup(locale, key).is_some(), "{locale:?} missing {key}");
            }
        }
    }

    #[test]
    fn sidebar_copy_is_verbatim() {
        assert_eq!(lookup(Locale::En, "open.sidebar"), Some("Open in sidebar"));
        assert_eq!(lookup(Locale::Zh, "open.sidebar"), Some("在侧边栏打开"));
        assert_eq!(lookup(Locale::En, "sidebar.chat"), Some("Chat"));
        assert_eq!(NS, "subagent");
    }
}
