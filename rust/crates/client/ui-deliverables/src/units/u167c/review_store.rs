//! Per-tab review viewing state, ported from `client/review-store.ts`.
//!
//! The oracle declares one snapshot store per session through the client
//! store engine; each `changes-review` tab owns one bucket keyed by its tab
//! id, and the bucket ends when the tab record's signal fires. The native
//! port keeps the same state machine as a plain owned value: the composition
//! layer mints one `ReviewState` per session and forwards tab lifetimes.

use std::collections::HashMap;

/// One review tab's choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewTabState {
    /// Original index of the shown file in the summary's files array.
    pub index: usize,
    /// Whether deletions and additions are drawn in two columns; new tabs start enabled.
    pub split: bool,
    /// Whether long lines wrap instead of scrolling.
    pub wrap: bool,
    /// The navigation revision whose file index was last applied.
    pub navigated: u64,
}

impl ReviewTabState {
    /// A first navigation seeds a side-by-side, unwrapped tab.
    pub const fn initial(index: usize, revision: u64) -> Self {
        Self {
            index,
            split: true,
            wrap: false,
            navigated: revision,
        }
    }
}

/// Every review tab's choices, keyed by tab id.
///
/// Tab ids are opaque strings in the native port; the oracle brands them
/// through the dockkit crate, which is a cross-lane dependency.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewState {
    pub by_tab: HashMap<String, ReviewTabState>,
}

impl ReviewState {
    /// The oracle's actions throw when a write names a tab no navigation
    /// seeded; the native port surfaces the same contract as a panic because
    /// the composition layer only forwards writes for live tabs.
    fn bucket_mut(&mut self, tab_id: &str) -> &mut ReviewTabState {
        self.by_tab
            .get_mut(tab_id)
            .unwrap_or_else(|| panic!("ui-deliverables: no review state for tab \"{tab_id}\""))
    }

    /// Apply a navigation: seed a side-by-side, unwrapped tab on its first
    /// one, then show the navigated file.
    pub fn navigated(&mut self, tab_id: impl Into<String>, revision: u64, index: usize) {
        let tab_id = tab_id.into();
        match self.by_tab.get_mut(&tab_id) {
            None => {
                self.by_tab
                    .insert(tab_id, ReviewTabState::initial(index, revision));
            }
            Some(tab) => {
                tab.index = index;
                tab.navigated = revision;
            }
        }
    }

    /// Show another listed file.
    pub fn selected(&mut self, tab_id: &str, index: usize) {
        self.bucket_mut(tab_id).index = index;
    }

    /// Switch between the unified and the side-by-side view.
    pub fn toggled_split(&mut self, tab_id: &str) {
        let tab = self.bucket_mut(tab_id);
        tab.split = !tab.split;
    }

    /// Switch line wrapping.
    pub fn toggled_wrap(&mut self, tab_id: &str) {
        let tab = self.bucket_mut(tab_id);
        tab.wrap = !tab.wrap;
    }

    /// Drop a tab's bucket once its record is gone. Rebuilding the map
    /// matches the oracle's immutable `Object.fromEntries` filter.
    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab = std::mem::take(&mut self.by_tab)
            .into_iter()
            .filter(|(id, _)| id != tab_id)
            .collect();
    }
}

/// The navigation parameter a row opens the tab with: the file's original
/// index in the summary's files array, when the open carried one.
pub fn navigated_index(params: Option<&dsh_prelude::serde_json::Value>) -> Option<usize> {
    let index = params?.get("index")?.as_u64()?;
    usize::try_from(index).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_navigation_seeds_split_unwrapped() {
        let mut state = ReviewState::default();
        state.navigated("tab-1", 3, 2);
        assert_eq!(
            state.by_tab["tab-1"],
            ReviewTabState {
                index: 2,
                split: true,
                wrap: false,
                navigated: 3,
            }
        );
    }

    #[test]
    fn later_navigation_keeps_viewing_choices() {
        let mut state = ReviewState::default();
        state.navigated("tab-1", 1, 0);
        state.toggled_split("tab-1");
        state.toggled_wrap("tab-1");
        state.navigated("tab-1", 2, 4);
        let tab = state.by_tab["tab-1"];
        assert_eq!(tab.index, 4);
        assert_eq!(tab.navigated, 2);
        assert!(!tab.split);
        assert!(tab.wrap);
    }

    #[test]
    fn two_tabs_keep_independent_choices() {
        let mut state = ReviewState::default();
        state.navigated("a", 1, 0);
        state.navigated("b", 1, 1);
        state.toggled_wrap("a");
        assert!(state.by_tab["a"].wrap);
        assert!(!state.by_tab["b"].wrap);
        state.selected("b", 5);
        assert_eq!(state.by_tab["b"].index, 5);
        assert_eq!(state.by_tab["a"].index, 0);
    }

    #[test]
    fn forget_drops_only_the_ended_tab() {
        let mut state = ReviewState::default();
        state.navigated("a", 1, 0);
        state.navigated("b", 1, 1);
        state.forget("a");
        assert!(!state.by_tab.contains_key("a"));
        assert!(state.by_tab.contains_key("b"));
    }

    #[test]
    #[should_panic(expected = "no review state for tab")]
    fn writes_to_an_unknown_tab_fail_loud() {
        let mut state = ReviewState::default();
        state.selected("missing", 0);
    }

    #[test]
    fn navigated_index_reads_only_a_numeric_index() {
        assert_eq!(
            navigated_index(Some(&dsh_prelude::serde_json::json!({ "index": 4 }))),
            Some(4)
        );
        assert_eq!(
            navigated_index(Some(&dsh_prelude::serde_json::json!({ "index": "4" }))),
            None
        );
        assert_eq!(
            navigated_index(Some(&dsh_prelude::serde_json::json!({}))),
            None
        );
        assert_eq!(navigated_index(None), None);
    }
}
