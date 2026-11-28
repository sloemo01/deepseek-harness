//! Localized persistence and edit failure formatting shared by the dialog.

use dsh_ui_prelude::Locale;

use super::copy::{interpolate, message};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runtime {
    Desktop,
    Web,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigStatus {
    Loading,
    Ready,
    Unreadable,
}

impl ConfigStatus {
    pub fn ready(self) -> bool {
        self == Self::Ready
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    Read,
    Invalid,
    Future,
}

impl ReadError {
    fn key(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Invalid => "invalid",
            Self::Future => "future",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigState {
    pub status: ConfigStatus,
    pub error: Option<ReadError>,
    pub using_defaults: bool,
}

impl Default for ConfigState {
    fn default() -> Self {
        Self {
            status: ConfigStatus::Loading,
            error: None,
            using_defaults: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveResult {
    Saved,
    Stale,
    Unreadable(ConfigState),
    WriteFailed,
    NotReady,
    Conflict {
        issue: Option<&'static str>,
        conflicts: Vec<String>,
    },
}

/// Identify the unreadable preferences, their recovery path, and the bindings
/// still in use, exactly as `shortcutReadFailure` composes the dictionary.
pub fn shortcut_read_failure(config: ConfigState, runtime: Runtime, locale: Locale) -> String {
    let location = message(
        locale,
        if runtime == Runtime::Desktop {
            "desktop-document"
        } else {
            "web-document"
        },
    );
    let reload = message(
        locale,
        if runtime == Runtime::Desktop {
            "desktop-reload"
        } else {
            "web-reload"
        },
    );
    let reason = interpolate(
        message(locale, config.error.unwrap_or(ReadError::Read).key()),
        &[("location", location), ("reload", reload)],
    );
    let retained = message(
        locale,
        if config.using_defaults {
            "using-defaults"
        } else {
            "using-accepted"
        },
    );
    format!("{reason} {retained}")
}

/// Describe an unsuccessful preference write without losing command names.
/// `catalog` pairs command IDs with their current localized labels.
pub fn shortcut_failure(
    result: &SaveResult,
    catalog: &[(String, String)],
    locale: Locale,
    runtime: Runtime,
) -> String {
    match result {
        SaveResult::Unreadable(config) => shortcut_read_failure(*config, runtime, locale),
        SaveResult::Conflict { issue, conflicts } => {
            if let Some(issue) = issue {
                return message(locale, issue).to_owned();
            }
            let commands = conflicts
                .iter()
                .map(|id| {
                    catalog
                        .iter()
                        .find_map(|(row, label)| (row == id).then_some(label.as_str()))
                        .unwrap_or(id.as_str())
                })
                .collect::<Vec<_>>()
                .join(", ");
            interpolate(message(locale, "conflict"), &[("commands", &commands)])
        }
        SaveResult::Saved => message(locale, "saved").to_owned(),
        SaveResult::Stale => message(locale, "stale").to_owned(),
        SaveResult::WriteFailed => message(locale, "write-failed").to_owned(),
        SaveResult::NotReady => message(locale, "not-ready").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_failure_preserves_document_error_and_retained_binding_copy() {
        let text = shortcut_read_failure(
            ConfigState {
                status: ConfigStatus::Unreadable,
                error: Some(ReadError::Future),
                using_defaults: false,
            },
            Runtime::Desktop,
            Locale::En,
        );
        assert_eq!(
            text,
            "Shortcut configuration in userData/keybindings.json was created by a newer version. Upgrade Harness and try again. The last successfully read bindings remain active."
        );
        let web = shortcut_read_failure(
            ConfigState {
                status: ConfigStatus::Unreadable,
                error: None,
                using_defaults: true,
            },
            Runtime::Web,
            Locale::Zh,
        );
        assert!(web.contains("dsh.keybindings.v1"));
        assert!(web.ends_with("当前使用默认键位。"));
    }

    #[test]
    fn conflict_labels_resolve_and_unknown_ids_survive() {
        let result = SaveResult::Conflict {
            issue: None,
            conflicts: vec!["known.command".into(), "dormant.action".into()],
        };
        let text = shortcut_failure(
            &result,
            &[("known.command".into(), "Known action".into())],
            Locale::En,
            Runtime::Web,
        );
        assert_eq!(text, "Already used by “Known action, dormant.action”");
        let reserved = SaveResult::Conflict {
            issue: Some("reserved"),
            conflicts: vec!["known.command".into()],
        };
        assert_eq!(
            shortcut_failure(&reserved, &[], Locale::En, Runtime::Web),
            "This combination is reserved for system or text editing actions."
        );
    }
}
