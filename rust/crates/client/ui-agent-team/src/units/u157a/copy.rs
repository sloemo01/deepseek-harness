//! `agent-team` locale namespace (`locales.ts`) and its bound translator.
//!
//! Dictionary lookup follows `dsh-client-locale`: active language, then the
//! built-in English fallback, then the bare key. Placeholders use the same
//! `/\{(\w+)\}/g` one-pass substitution; substituted text is never reparsed.

use dsh_ui_prelude::gpui::{App, SharedString};
use dsh_ui_prelude::locale::{Catalog, Locale};

use super::locales_data::{KEYS, MESSAGES};

/// Namespace registered by the browser plugin (`NS`).
pub const LOCALE_NAMESPACE: &str = "agent-team";

/// Typed copy key of the agent-team namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TeamKey {
    ProgressCompleted,
    ProgressActive,
    ProgressPending,
    ListMore,
    ListLess,
    ListFoldName,
    CommandTitle,
    CommandRunning,
    CommandDone,
    CommandFailed,
    CommandFailedReason,
    ModeLabel,
    ModeOn,
    ModeOff,
    ModeDescription,
    ModeFailed,
    DisableTitle,
    DisableDescription,
    DisableWarning,
    DisableCancel,
    DisableConfirm,
    DisableClose,
    Loading,
    Unavailable,
    Failure,
    Empty,
    Tasks,
    Owner,
    Unowned,
    HoverOwner,
    Blocked,
    StatusPending,
    StatusInProgress,
    StatusCompleted,
}

impl TeamKey {
    pub const ALL: [Self; 34] = [
        Self::ProgressCompleted,
        Self::ProgressActive,
        Self::ProgressPending,
        Self::ListMore,
        Self::ListLess,
        Self::ListFoldName,
        Self::CommandTitle,
        Self::CommandRunning,
        Self::CommandDone,
        Self::CommandFailed,
        Self::CommandFailedReason,
        Self::ModeLabel,
        Self::ModeOn,
        Self::ModeOff,
        Self::ModeDescription,
        Self::ModeFailed,
        Self::DisableTitle,
        Self::DisableDescription,
        Self::DisableWarning,
        Self::DisableCancel,
        Self::DisableConfirm,
        Self::DisableClose,
        Self::Loading,
        Self::Unavailable,
        Self::Failure,
        Self::Empty,
        Self::Tasks,
        Self::Owner,
        Self::Unowned,
        Self::HoverOwner,
        Self::Blocked,
        Self::StatusPending,
        Self::StatusInProgress,
        Self::StatusCompleted,
    ];

    /// TypeScript dictionary spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProgressCompleted => "progress.completed",
            Self::ProgressActive => "progress.active",
            Self::ProgressPending => "progress.pending",
            Self::ListMore => "list.more",
            Self::ListLess => "list.less",
            Self::ListFoldName => "list.foldName",
            Self::CommandTitle => "command.title",
            Self::CommandRunning => "command.running",
            Self::CommandDone => "command.done",
            Self::CommandFailed => "command.failed",
            Self::CommandFailedReason => "command.failedReason",
            Self::ModeLabel => "mode.label",
            Self::ModeOn => "mode.on",
            Self::ModeOff => "mode.off",
            Self::ModeDescription => "mode.description",
            Self::ModeFailed => "mode.failed",
            Self::DisableTitle => "disable.title",
            Self::DisableDescription => "disable.description",
            Self::DisableWarning => "disable.warning",
            Self::DisableCancel => "disable.cancel",
            Self::DisableConfirm => "disable.confirm",
            Self::DisableClose => "disable.close",
            Self::Loading => "loading",
            Self::Unavailable => "unavailable",
            Self::Failure => "failure",
            Self::Empty => "empty",
            Self::Tasks => "tasks",
            Self::Owner => "owner",
            Self::Unowned => "unowned",
            Self::HoverOwner => "hover.owner",
            Self::Blocked => "blocked",
            Self::StatusPending => "status.pending",
            Self::StatusInProgress => "status.in_progress",
            Self::StatusCompleted => "status.completed",
        }
    }

    /// Parse the TypeScript dictionary spelling.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == key)
    }
}

/// Every message row in the shape expected by a locale registry.
pub fn messages() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    MESSAGES.iter().copied()
}

/// Look up one key in `locale`, then English.
pub fn message(locale: Locale, key: &str) -> Option<&'static str> {
    [locale, Locale::En].iter().find_map(|language| {
        MESSAGES
            .iter()
            .find(|(row_locale, row_key, _)| *row_locale == language.code() && *row_key == key)
            .map(|(_, _, message)| *message)
    })
}

/// Replace `{name}` placeholders in one left-to-right pass, exactly like
/// `String.prototype.replace(/\{(\w+)\}/g, …)`: unknown placeholders stay
/// verbatim and replacement text is not scanned again.
pub fn interpolate(template: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name_len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        if name_len > 0 && after[name_len..].starts_with('}') {
            let name = &after[..name_len];
            match params.iter().find(|(candidate, _)| *candidate == name) {
                Some((_, value)) => out.push_str(value),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &after[name_len + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Bound translator for one active language (`ctx.locale.bind('agent-team')`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TeamCopy {
    locale: Locale,
}

impl TeamCopy {
    pub const fn new(locale: Locale) -> Self {
        Self { locale }
    }

    /// Bind the active language of the installed foundation catalog.
    pub fn from_app(cx: &App) -> Self {
        Self::new(cx.global::<Catalog>().locale())
    }

    pub const fn locale(self) -> Locale {
        self.locale
    }

    /// `t(key)` for a typed key. All shipped dictionaries are complete.
    pub fn t(self, key: TeamKey) -> SharedString {
        message(self.locale, key.as_str())
            .unwrap_or(key.as_str())
            .into()
    }

    /// `t(key, params)` for a typed key.
    pub fn t_with(self, key: TeamKey, params: &[(&str, &str)]) -> SharedString {
        interpolate(
            message(self.locale, key.as_str()).unwrap_or(key.as_str()),
            params,
        )
        .into()
    }

    /// Untyped form used by registry adapters; missing keys render as themselves.
    pub fn t_key(self, key: &str, params: Option<&[(&str, &str)]>) -> String {
        let template = message(self.locale, key).unwrap_or(key);
        params.map_or_else(|| template.to_owned(), |p| interpolate(template, p))
    }
}

/// Dictionary completeness invariant used by tests and registry integration.
pub fn dictionaries_cover_all_keys() -> bool {
    Locale::ALL
        .into_iter()
        .all(|locale| KEYS.iter().all(|key| message(locale, key).is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionaries_are_complete_and_oracle_copy_is_verbatim() {
        assert!(dictionaries_cover_all_keys());
        assert_eq!(
            TeamCopy::new(Locale::En).t(TeamKey::CommandTitle),
            "Agent teamwork"
        );
        assert_eq!(TeamCopy::new(Locale::Zh).t(TeamKey::Tasks), "共享任务");
        assert_eq!(
            TeamCopy::new(Locale::En).t_with(TeamKey::CommandFailedReason, &[("reason", "boom")]),
            "Failed: boom"
        );
    }

    #[test]
    fn interpolation_is_one_pass_and_unknowns_are_verbatim() {
        assert_eq!(
            interpolate("{a} {missing} {b}", &[("a", "{b}"), ("b", "done")]),
            "{b} {missing} done"
        );
        assert_eq!(interpolate("{}", &[("a", "x")]), "{}");
    }
}
