//! Pure Session-panel derivation and native worktree-missing checks.

use super::git::{Inspection, has_branch};
use super::local_diff::local_changes;
use super::parse::{remote_order, upstream_branch};
use super::types::Config as GitConfig;
use super::types::{
    ForgeMissingWorktree, ForgeRepository, ForgeWorktreeBlocker, ForgeWorktreeState,
};
use super::worktree::within;

/// Host identity used to decide whether readiness or authentication questions still apply.
pub fn host_of(repository: &ForgeRepository) -> String {
    format!("{}:{}", repository.forge, repository.host)
}

/// First repository recognized by remote order and URL order.
pub fn recognize(
    inspection: &Inspection,
    recognize_url: impl Fn(&str) -> Option<ForgeRepository>,
) -> Option<ForgeRepository> {
    for remote in remote_order(inspection.upstream.as_deref(), &inspection.remotes) {
        for url in &remote.urls {
            if let Some(repository) = recognize_url(url) {
                return Some(repository);
            }
        }
    }
    None
}

/// The upstream branch with the first URL of its remote recognized by a provider.
pub fn upstream_of(
    inspection: &Inspection,
    recognize_url: impl Fn(&str) -> bool,
) -> Option<(String, String)> {
    let tracked = upstream_branch(inspection.upstream.as_deref(), &inspection.remotes)?;
    let remote = tracked.remote.urls.iter().find(|url| recognize_url(url))?;
    Some((remote.clone(), tracked.branch.clone()))
}

/// Key identifying one upstream discovery round.
pub fn discovery_key(remote: &str, branch: &str) -> String {
    format!("{remote}\n{branch}")
}

/// Decide whether sandbox writable roots allow writing checkout and shared Git directory.
pub fn blocker_of(
    root: &str,
    additional_writable_roots: &[String],
    checkout_root: &str,
    common_dir: &str,
    mode: &str,
) -> Option<ForgeWorktreeBlocker> {
    if mode == "danger-full-access" {
        return None;
    }
    if mode == "read-only" {
        return Some(ForgeWorktreeBlocker::ReadOnly);
    }
    let granted = std::iter::once(root)
        .chain(additional_writable_roots.iter().map(String::as_str))
        .any(|directory| within(directory, common_dir));
    if within(root, checkout_root) && granted {
        None
    } else {
        Some(ForgeWorktreeBlocker::OutsideWritableRoot)
    }
}

/// Decide whether a Session inside its created worktree lost it and whether its branch remains.
pub fn missing_worktree(
    config: &GitConfig,
    state: &ForgeWorktreeState,
    directory: &str,
) -> Result<Option<ForgeMissingWorktree>, String> {
    let Some(created) = &state.created else {
        return Ok(None);
    };
    if !within(&created.path, directory) {
        return Ok(None);
    }
    let path = std::path::Path::new(&created.path);
    if !state.restoring && path.exists() {
        if let Ok(Some(inspection)) = super::git::inspect_checkout(config, &created.path) {
            let expected = std::fs::canonicalize(&created.path).ok();
            let actual = std::fs::canonicalize(&inspection.checkout.root).ok();
            if expected.is_some() && expected == actual {
                let common = std::fs::canonicalize(&inspection.common_dir).ok();
                if let Ok(Some(source)) =
                    super::git::inspect_checkout(config, &created.repository_root)
                {
                    let source_common = std::fs::canonicalize(&source.common_dir).ok();
                    if common.is_some() && common == source_common {
                        return Ok(None);
                    }
                }
            }
        }
    }
    match has_branch(config, &created.repository_root, &created.branch) {
        Ok(exists) => Ok(Some(ForgeMissingWorktree {
            branch_exists: Some(exists),
        })),
        Err(error) if state.restoring => {
            let _ = error;
            Ok(Some(ForgeMissingWorktree {
                branch_exists: None,
            }))
        }
        Err(error) => Err(error.to_string()),
    }
}

/// Measure branch-scope local changes while suppressing measurement failures to absent UI rows.
pub fn local_measurement(
    config: &GitConfig,
    inspection: &Inspection,
    state: &ForgeWorktreeState,
) -> Option<super::types::ForgeLocalChanges> {
    local_changes(config, inspection, state.created.as_ref())
        .ok()
        .flatten()
}
