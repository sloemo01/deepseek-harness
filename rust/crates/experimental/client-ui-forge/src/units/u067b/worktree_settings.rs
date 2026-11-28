//! Presentation state of the worktree settings row page.

use crate::units::u067c::worktree_settings_form::WorktreeFormState;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorktreeSettingsPresentation {
    /// The Plugins summary row names the switch, nothing else.
    Summary(String),
    Form {
        title: String,
        description: String,
        checked: bool,
        disabled: bool,
    },
    /// Host entry is not ready/available; the shared form renders its own unavailable state.
    Unavailable,
}

pub fn worktree_settings_presentation(
    summary: bool,
    state: &WorktreeFormState,
    mut t: impl FnMut(&str) -> String,
) -> WorktreeSettingsPresentation {
    let title = t("settings.retainOnArchive.title");
    if summary {
        return WorktreeSettingsPresentation::Summary(title);
    }
    if !state.available {
        return WorktreeSettingsPresentation::Unavailable;
    }
    WorktreeSettingsPresentation::Form {
        title,
        description: t("settings.retainOnArchive.description"),
        checked: state.retain_on_archive.text == "true",
        disabled: !state.writable || state.saving,
    }
}
