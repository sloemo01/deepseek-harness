//! Volatile per-tab changes-view choices, mirroring the client store actions exactly.

use std::collections::HashMap;

use crate::units::u044::types::{ForgeBaseBranch, ForgeCommitRange, ForgeFileLayer};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocalScopeKind {
    Branch,
    Uncommitted,
    Unstaged,
    Staged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesLens {
    All,
    Layer(ForgeFileLayer),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangesTabState {
    pub scope: LocalScopeKind,
    pub base: Option<ForgeBaseBranch>,
    pub commits: Option<ForgeCommitRange>,
    pub lens: ChangesLens,
    pub filter_lens: Option<String>,
    pub hide_tests: bool,
    pub split: bool,
    pub wrap: bool,
    pub navigated: u64,
}

impl Default for ChangesTabState {
    fn default() -> Self {
        Self {
            scope: LocalScopeKind::Branch,
            base: None,
            commits: None,
            lens: ChangesLens::All,
            filter_lens: None,
            hide_tests: false,
            split: true,
            wrap: true,
            navigated: 0,
        }
    }
}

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

impl ChangesState {
    /// Apply navigation; first one seeds defaults shown by the TypeScript action.
    pub fn navigated(&mut self, tab_id: &str, revision: u64) {
        self.by_tab
            .entry(tab_id.to_string())
            .or_insert_with(|| ChangesTabState {
                navigated: revision,
                ..Default::default()
            })
            .navigated = revision;
    }
    pub fn scoped(&mut self, tab_id: &str, scope: LocalScopeKind) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.scope = scope;
        tab.commits = None;
        Ok(())
    }
    pub fn based(&mut self, tab_id: &str, base: Option<ForgeBaseBranch>) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.base = base;
        tab.commits = None;
        Ok(())
    }
    pub fn committed(
        &mut self,
        tab_id: &str,
        commits: Option<ForgeCommitRange>,
    ) -> Result<(), String> {
        bucket(self, tab_id)?.commits = commits;
        Ok(())
    }
    pub fn lensed(&mut self, tab_id: &str, lens: ChangesLens) -> Result<(), String> {
        bucket(self, tab_id)?.lens = lens;
        Ok(())
    }
    pub fn filtered(&mut self, tab_id: &str, lens: Option<String>) -> Result<(), String> {
        bucket(self, tab_id)?.filter_lens = lens;
        Ok(())
    }
    pub fn toggled_tests(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.hide_tests = !tab.hide_tests;
        if tab.hide_tests && tab.lens == ChangesLens::Layer(ForgeFileLayer::Test) {
            tab.lens = ChangesLens::All
        }
        Ok(())
    }
    pub fn toggled_split(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.split = !tab.split;
        Ok(())
    }
    pub fn toggled_wrap(&mut self, tab_id: &str) -> Result<(), String> {
        let tab = bucket(self, tab_id)?;
        tab.wrap = !tab.wrap;
        Ok(())
    }
    pub fn forget(&mut self, tab_id: &str) {
        self.by_tab.remove(tab_id);
    }
}

/// Change request card expansion choices of one Session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangeRequestsSectionState {
    pub expanded: HashMap<String, bool>,
    pub unfolded: bool,
}
impl ChangeRequestsSectionState {
    pub fn toggled(&mut self, url: &str, expanded: bool) {
        self.expanded.insert(url.to_string(), expanded);
    }
    pub fn unfolded_set(&mut self, unfolded: bool) {
        self.unfolded = unfolded
    }
}
