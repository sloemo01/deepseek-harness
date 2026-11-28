//! Narrow native facade combining checkout inspection, local diffs, bases, and commits.

use super::git::{self, GitResult, Inspection, NativeGit};
use super::layers::FileLayers;
use super::local_diff::{self, DiffResult, ForkPoint};
use super::types::{
    Config, ForgeBaseBranches, ForgeLocalChanges, ForgeLocalCommits, ForgeLocalDiff,
    ForgeLocalScope, ForgeSessionWorktree,
};

/// Synchronous native backend facade behind which async session/remote adapters can bind.
pub struct ForgePanelBackend {
    pub config: Config,
    pub layers: FileLayers,
}

impl ForgePanelBackend {
    pub fn new(config: Config, layers: FileLayers) -> Self {
        Self { config, layers }
    }

    pub fn inspect(&self, directory: &str) -> GitResult<Option<Inspection>> {
        git::inspect_checkout(&self.config, directory)
    }

    pub fn git_at<'a>(&self, directory: impl Into<String>) -> NativeGit {
        NativeGit::new(directory, &self.config)
    }

    pub fn automatic_fork(
        &self,
        inspection: &Inspection,
        created: Option<&ForgeSessionWorktree>,
    ) -> DiffResult<Option<ForkPoint>> {
        local_diff::fork_point(&self.git_at(&inspection.checkout.root), inspection, created)
    }

    pub fn chosen_fork(&self, root: &str, reference: &str) -> DiffResult<Option<ForkPoint>> {
        local_diff::chosen_fork_point(&self.git_at(root), reference)
    }

    pub fn base_branches(
        &self,
        inspection: &Inspection,
        created: Option<&ForgeSessionWorktree>,
        query: &str,
    ) -> DiffResult<ForgeBaseBranches> {
        local_diff::base_branches(
            &self.git_at(&inspection.checkout.root),
            inspection,
            created,
            query,
            self.config.max_branches,
        )
    }

    pub fn local_diff(
        &self,
        root: &str,
        fork: Option<&ForkPoint>,
        scope: &ForgeLocalScope,
    ) -> DiffResult<ForgeLocalDiff> {
        local_diff::local_diff(&self.config, root, fork, scope, &self.layers)
    }

    pub fn local_text(
        &self,
        root: &str,
        scope: &ForgeLocalScope,
        path: &str,
    ) -> DiffResult<String> {
        local_diff::local_text(&self.config, root, scope, path)
    }

    pub fn local_old_text(
        &self,
        root: &str,
        scope: &ForgeLocalScope,
        fork: Option<&ForkPoint>,
        path: &str,
    ) -> DiffResult<Option<String>> {
        local_diff::local_old_text(&self.config, root, scope, fork, path)
    }

    pub fn local_changes(
        &self,
        inspection: &Inspection,
        created: Option<&ForgeSessionWorktree>,
    ) -> DiffResult<Option<ForgeLocalChanges>> {
        local_diff::local_changes(&self.config, inspection, created)
    }

    pub fn local_commits(&self, root: &str, fork: &ForkPoint) -> DiffResult<ForgeLocalCommits> {
        local_diff::local_commits(&self.git_at(root), fork, self.config.max_commits)
    }
}
