//! Lens-menu row identities and trigger status.

use crate::units::u048a::lens_filter::LensRun;

#[derive(Clone, Debug, PartialEq)]
pub struct LensChoice {
    pub id: String,
    pub title: String,
    pub count: Option<u64>,
}

pub const NO_LENS: &str = "lens:none";
pub const LENS_HEADING: &str = "lens:heading";

pub fn lens_row_id(id: &str) -> String {
    format!("lens:{id}")
}

/// Read the lens a row chooses: `Some(None)` for no lens, `Some(Some(id))` for a lens, and `None`
/// for unrelated rows.
pub fn lens_of_row(row: &str) -> Option<Option<String>> {
    if row == NO_LENS {
        return Some(None);
    }
    row.strip_prefix("lens:").map(|id| Some(id.to_string()))
}

#[derive(Clone, Debug, PartialEq)]
pub enum LensMenuEntry {
    Heading {
        id: String,
        text: String,
    },
    Row {
        id: String,
        title: String,
        count: Option<u64>,
    },
}

/// Rows that choose a lens: heading, No lens, then each lens and count.
pub fn lens_entries(
    lenses: &[LensChoice],
    mut t: impl FnMut(&str) -> String,
) -> Vec<LensMenuEntry> {
    let mut entries = vec![
        LensMenuEntry::Heading {
            id: LENS_HEADING.into(),
            text: t("filterLens.heading"),
        },
        LensMenuEntry::Row {
            id: NO_LENS.into(),
            title: t("filterLens.none"),
            count: None,
        },
    ];
    entries.extend(lenses.iter().map(|lens| LensMenuEntry::Row {
        id: lens_row_id(&lens.id),
        title: lens.title.clone(),
        count: lens.count,
    }));
    entries
}

/// Open state and row-selection behavior of the portalled lens menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LensMenuState {
    pub open: bool,
}

impl LensMenuState {
    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    /// The menu opens only while its owning tab is visible.
    pub fn menu_open(&self, visible: bool) -> bool {
        visible && self.open
    }

    /// Every selection closes the menu first; unrelated rows choose nothing.
    pub fn select_row(&mut self, row: &str) -> Option<Option<String>> {
        self.close();
        lens_of_row(row)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LensTriggerStatus {
    Running { progress: Option<(u64, u64)> },
    Count(u64),
    None,
}

pub fn lens_trigger_status(chosen: Option<&LensChoice>, run: &LensRun) -> LensTriggerStatus {
    match run {
        LensRun::Running { done, total } => LensTriggerStatus::Running {
            progress: done.zip(*total),
        },
        _ => chosen
            .and_then(|choice| choice.count)
            .map_or(LensTriggerStatus::None, LensTriggerStatus::Count),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_always_closes_and_unrelated_rows_choose_nothing() {
        let mut state = LensMenuState { open: true };
        assert!(state.menu_open(true));
        assert!(!state.menu_open(false));
        assert_eq!(state.select_row("other"), None);
        assert!(!state.open);
        state.open = true;
        assert_eq!(state.select_row(NO_LENS), Some(None));
        state.open = true;
        assert_eq!(state.select_row("lens:tests"), Some(Some("tests".into())));
    }
}
