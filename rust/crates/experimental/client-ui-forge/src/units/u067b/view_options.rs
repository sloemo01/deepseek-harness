//! Entries and selection behavior of the changes toolbar's More menu.

use crate::units::u067b::lens_filter::{
    LensChoice, LensMenuEntry, NO_LENS, lens_entries, lens_of_row,
};

#[derive(Clone, Debug, PartialEq)]
pub struct ViewOptionsState {
    pub any_expanded: bool,
    pub has_files: bool,
    pub split: bool,
    pub wrap: bool,
    pub hide_tests: Option<bool>,
    pub lenses: Vec<LensChoice>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ViewMenuEntry {
    Action {
        id: String,
        label: String,
        disabled: bool,
    },
    Separator {
        id: String,
    },
    Lens(LensMenuEntry),
}

/// Entries listed when the menu opens at a captured fold level.
pub fn view_menu_entries(
    fold: u8,
    options: &ViewOptionsState,
    mut t: impl FnMut(&str) -> String,
) -> Vec<ViewMenuEntry> {
    let mut entries = vec![
        ViewMenuEntry::Action {
            id: "expansion".into(),
            label: t(if options.any_expanded {
                "diff.collapseAll"
            } else {
                "diff.expandAll"
            }),
            disabled: !options.has_files,
        },
        ViewMenuEntry::Action {
            id: "split".into(),
            label: t("diff.splitAria"),
            disabled: false,
        },
        ViewMenuEntry::Action {
            id: "wrap".into(),
            label: t("diff.wrapAria"),
            disabled: false,
        },
    ];
    if fold >= 2 && options.hide_tests.is_some() {
        entries.push(ViewMenuEntry::Separator {
            id: "tests-separator".into(),
        });
        entries.push(ViewMenuEntry::Action {
            id: "tests".into(),
            label: t("tests.hide"),
            disabled: false,
        });
    }
    if fold >= 2 && !options.lenses.is_empty() {
        entries.push(ViewMenuEntry::Separator {
            id: "lens-separator".into(),
        });
        entries.extend(
            lens_entries(&options.lenses, &mut t)
                .into_iter()
                .map(ViewMenuEntry::Lens),
        );
    }
    if fold >= 3 {
        entries.push(ViewMenuEntry::Separator {
            id: "refresh-separator".into(),
        });
        entries.push(ViewMenuEntry::Action {
            id: "refresh".into(),
            label: t("diff.refresh"),
            disabled: false,
        });
    }
    entries
}

pub fn selected_ids(options: &ViewOptionsState) -> Vec<String> {
    let mut selected = Vec::new();
    if options.split {
        selected.push("split".to_string());
    }
    if options.wrap {
        selected.push("wrap".to_string());
    }
    if options.hide_tests == Some(true) {
        selected.push("tests".to_string());
    }
    if !options.lenses.is_empty() {
        selected.push(NO_LENS.to_string());
    }
    selected
}

/// Captured fold level and close-first selection behavior of the More menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewOptionsMenuState {
    pub fold: Option<u8>,
}

impl ViewOptionsMenuState {
    /// Anchor click toggles the menu and captures the toolbar fold only while opening.
    pub fn click_anchor(&mut self, fold: u8) {
        self.fold = if self.fold.is_none() {
            Some(fold)
        } else {
            None
        };
    }

    pub fn close(&mut self) {
        self.fold = None;
    }

    pub fn menu_open(&self, visible: bool) -> bool {
        visible && self.fold.is_some()
    }

    /// Every selection closes the menu, then maps to its toolbar action.
    pub fn select(&mut self, id: &str) -> ViewMenuAction {
        self.close();
        view_menu_action(id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMenuAction {
    ToggleExpansion,
    ToggleSplit,
    ToggleWrap,
    ToggleTests,
    Refresh,
    ChooseLens,
    None,
}

/// Map a selected row to the toolbar action. Lens rows carry their exact `lens:` identity in
/// `ChooseLens`; callers use `lens_of_row` to recover `None`/id.
pub fn view_menu_action(id: &str) -> ViewMenuAction {
    if lens_of_row(id).is_some() {
        return ViewMenuAction::ChooseLens;
    }
    match id {
        "expansion" => ViewMenuAction::ToggleExpansion,
        "split" => ViewMenuAction::ToggleSplit,
        "wrap" => ViewMenuAction::ToggleWrap,
        "tests" => ViewMenuAction::ToggleTests,
        "refresh" => ViewMenuAction::Refresh,
        _ => ViewMenuAction::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_captures_fold_and_selection_closes_before_action() {
        let mut state = ViewOptionsMenuState::default();
        state.click_anchor(2);
        assert_eq!(state.fold, Some(2));
        assert!(state.menu_open(true));
        assert!(!state.menu_open(false));
        assert_eq!(state.select("split"), ViewMenuAction::ToggleSplit);
        assert_eq!(state.fold, None);
        state.click_anchor(3);
        assert_eq!(state.select("lens:x"), ViewMenuAction::ChooseLens);
    }
}
