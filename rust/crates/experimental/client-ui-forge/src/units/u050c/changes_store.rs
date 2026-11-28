//! Choices of each changes tab: the local scope, the base branch of the
//! `branch` scope, the commits shown, the review layer, whether test files
//! hide, the side-by-side view, line wrapping, and the navigation it last
//! applied. One bucket per tab, so two views in one session keep their own
//! choices; the bucket ends with the tab record's signal.

use std::collections::HashMap;

use crate::units::u044::types::{ForgeBaseBranch, ForgeCommitRange, ForgeFileLayer};

/// Files a changes tab shows: every file, or the files of one review layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangesLens {
    All,
    Layer(ForgeFileLayer),
}

/// Kind of local scope, mirroring `ForgeLocalScope`'s discriminants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocalScopeKind {
    Branch,
    Uncommitted,
    Unstaged,
    Staged,
}

/// One changes tab's choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangesTabState {
    /// Local changes shown; a change request view ignores it.
    pub scope: LocalScopeKind,
    /// Branch the `branch` scope compares with, or None for the automatic fork point.
    pub base: Option<ForgeBaseBranch>,
    /// Commits shown instead of the whole change request or `branch` scope, or None for all.
    pub commits: Option<ForgeCommitRange>,
    /// Review layer whose files show.
    pub lens: ChangesLens,
    /// Identity of the host filter lens that keeps some of the shown files, or None.
    pub filter_lens: Option<String>,
    /// Whether files of the `test` layer hide from the file tree and the diff.
    pub hide_tests: bool,
    /// Whether deletions and additions show in two columns.
    pub split: bool,
    /// Whether long lines wrap instead of being cut at the column edge.
    pub wrap: bool,
    /// The navigation revision last applied, whose file the view scrolled to.
    pub navigated: u64,
}

impl ChangesTabState {
    /// The seeded choices of a tab's first navigation: the `branch` scope with
    /// the automatic fork point, every commit and file, no filter lens, test
    /// files shown, two columns, and wrapped lines.
    fn seeded(revision: u64) -> Self {
        Self {
            scope: LocalScopeKind::Branch,
            base: None,
            commits: None,
            lens: ChangesLens::All,
            filter_lens: None,
            hide_tests: false,
            split: true,
            wrap: true,
            navigated: revision,
        }
    }
}

/// Every changes tab's choices, keyed by tab id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangesState {
    pub by_tab: HashMap<String, ChangesTabState>,
}

fn bucket<'a>(
    state: &'a mut ChangesState,
    tab_id: &str,
) -> Result<&'a mut ChangesTabState, String> {
    state
        .by_tab
        .get_mut(tab_id)
        .ok_or_else(|| format!("forge-panel: no changes state for tab {tab_id:?}"))
}

/// The changes store's write set; every action names the tab it writes.
impl ChangesState {
    /// Apply a navigation; the first one seeds the tab's default choices.
    pub fn navigated(&mut self, tab_id: &str, revision: u64) {
        match self.by_tab.get_mut(tab_id) {
            None => {
                self.by_tab
                    .insert(tab_id.to_string(), ChangesTabState::seeded(revision));
            }
            Some(tab) => tab.navigated = revision,
        }
    }

    /// Show another scope of local changes, with all of its commits.
    pub fn scoped(&mut self, tab_id: &str, scope: LocalScopeKind) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.scope = scope;
        tab.commits = None;
        Ok(())
    }

    /// Compare the `branch` scope with another branch, showing all of its commits.
    pub fn based(&mut self, tab_id: &str, base: Option<ForgeBaseBranch>) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.base = base;
        tab.commits = None;
        Ok(())
    }

    /// Show consecutive commits instead of the whole change request or `branch` scope.
    pub fn committed(
        &mut self,
        tab_id: &str,
        commits: Option<ForgeCommitRange>,
    ) -> Result<(), String> {
        bucket(self, tab_id)?.commits = commits;
        Ok(())
    }

    /// Show the files of another review layer.
    pub fn lensed(&mut self, tab_id: &str, lens: ChangesLens) -> Result<(), String> {
        bucket(self, tab_id)?.lens = lens;
        Ok(())
    }

    /// Choose the host filter lens that keeps some of the shown files, or none.
    pub fn filtered(&mut self, tab_id: &str, lens: Option<String>) -> Result<(), String> {
        bucket(self, tab_id)?.filter_lens = lens;
        Ok(())
    }

    /// Hide or show the files of the `test` layer; hiding them leaves the `test` lens for every file.
    pub fn toggled_tests(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.hide_tests = !tab.hide_tests;
        if tab.hide_tests && tab.lens == ChangesLens::Layer(ForgeFileLayer::Test) {
            tab.lens = ChangesLens::All;
        }
        Ok(())
    }

    /// Switch between one column and two.
    pub fn toggled_split(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.split = !tab.split;
        Ok(())
    }

    /// Switch line wrapping.
    pub fn toggled_wrap(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.wrap = !tab.wrap;
        Ok(())
    }

    /// Forget the tab's choices with its record.
    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.retain(|id, _| id != tab_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_navigation_seeds_branch_scope_defaults() {
        let mut state = ChangesState::default();
        state.navigated("tab", 3);
        let tab = &state.by_tab["tab"];
        assert_eq!(tab.scope, LocalScopeKind::Branch);
        assert!(tab.base.is_none() && tab.commits.is_none() && tab.filter_lens.is_none());
        assert_eq!(tab.lens, ChangesLens::All);
        assert!(!tab.hide_tests && tab.split && tab.wrap);
        assert_eq!(tab.navigated, 3);
        state.navigated("tab", 4);
        assert_eq!(state.by_tab["tab"].navigated, 4);
    }

    #[test]
    fn writes_before_navigation_fail_loud() {
        let mut state = ChangesState::default();
        let error = state.scoped("missing", LocalScopeKind::Staged).unwrap_err();
        assert_eq!(error, "forge-panel: no changes state for tab \"missing\"");
    }

    #[test]
    fn scope_and_base_clear_commits() {
        let mut state = ChangesState::default();
        state.navigated("tab", 1);
        state
            .committed(
                "tab",
                Some(ForgeCommitRange {
                    from: "a".into(),
                    to: "b".into(),
                }),
            )
            .unwrap();
        state.scoped("tab", LocalScopeKind::Uncommitted).unwrap();
        assert!(state.by_tab["tab"].commits.is_none());
    }

    #[test]
    fn hiding_tests_leaves_test_lens() {
        let mut state = ChangesState::default();
        state.navigated("tab", 1);
        state
            .lensed("tab", ChangesLens::Layer(ForgeFileLayer::Test))
            .unwrap();
        state.toggled_tests("tab").unwrap();
        let tab = &state.by_tab["tab"];
        assert!(tab.hide_tests);
        assert_eq!(tab.lens, ChangesLens::All);
        state.toggled_tests("tab").unwrap();
        assert!(!state.by_tab["tab"].hide_tests);
    }

    #[test]
    fn forget_drops_only_the_named_tab() {
        let mut state = ChangesState::default();
        state.navigated("a", 1);
        state.navigated("b", 1);
        state.forget("a");
        assert!(!state.by_tab.contains_key("a"));
        assert!(state.by_tab.contains_key("b"));
    }
}
