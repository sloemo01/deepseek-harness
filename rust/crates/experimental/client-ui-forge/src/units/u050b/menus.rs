//! Platform-neutral state and row models of the base-branch and commit menus.

use crate::units::u044::commit_range::{RangeStart, range_start};
use crate::units::u044::types::{
    ForgeBaseBranch, ForgeBaseBranches, ForgeCommit, ForgeCommitRange,
};

/// Characters of a commit object name shown by the picker.
pub const SHORT_COMMIT: usize = 7;

/// Result vocabulary of a remote read, without prescribing the transport error type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteRead<T> {
    Ready(Result<T, String>),
    Loading,
}

/// One selectable base row: a branch, or the automatic fork point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseOption {
    pub key: String,
    pub name: String,
    pub base: Option<ForgeBaseBranch>,
    pub tag: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseGroup {
    pub id: String,
    pub label: String,
    pub options: Vec<BaseOption>,
}

/// Filter and group base branches exactly as the menu does. The automatic fork
/// point of a host default branch suppresses the identical remote row.
pub fn base_groups(
    value: Option<&ForgeBaseBranches>,
    query: &str,
    translate: impl Fn(&str) -> String,
) -> Vec<BaseGroup> {
    let needle = query.trim().to_lowercase();
    let matches = |name: &str| name.to_lowercase().contains(&needle);
    let automatic = value.and_then(|value| value.automatic.as_ref());
    let mut groups = Vec::new();
    let automatic_options = automatic
        .filter(|automatic| matches(&automatic.name))
        .map(|automatic| {
            vec![BaseOption {
                key: "automatic".into(),
                name: automatic.name.clone(),
                base: None,
                tag: Some(translate(if automatic.worktree {
                    "diff.base.worktree"
                } else {
                    "diff.base.automatic"
                })),
            }]
        })
        .unwrap_or_default();
    groups.push(BaseGroup {
        id: "automatic".into(),
        label: translate("diff.base.automatic"),
        options: automatic_options,
    });
    groups.push(BaseGroup {
        id: "remote".into(),
        label: translate("diff.base.remote"),
        options: value
            .map(|value| value.remote.as_slice())
            .unwrap_or(&[])
            .iter()
            .filter(|branch| {
                matches(&branch.name)
                    && (automatic.is_none_or(|automatic| {
                        automatic.worktree || branch.name != automatic.name
                    }))
            })
            .map(|branch| BaseOption {
                key: branch.r#ref.clone(),
                name: branch.name.clone(),
                base: Some(branch.clone()),
                tag: None,
            })
            .collect(),
    });
    groups.push(BaseGroup {
        id: "local".into(),
        label: translate("diff.base.local"),
        options: value
            .map(|value| value.local.as_slice())
            .unwrap_or(&[])
            .iter()
            .filter(|branch| matches(&branch.name))
            .map(|branch| BaseOption {
                key: branch.r#ref.clone(),
                name: branch.name.clone(),
                base: Some(branch.clone()),
                tag: None,
            })
            .collect(),
    });
    groups
        .into_iter()
        .filter(|group| !group.options.is_empty())
        .collect()
}

/// Browser-independent state of the base menu's disclosure and search field.
#[derive(Clone, Debug, Default)]
pub struct BaseMenuModel {
    pub open: bool,
    pub query: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BasePick {
    Unchanged,
    Choose(Option<ForgeBaseBranch>),
}

impl BaseMenuModel {
    pub fn shown(&self, visible: bool) -> bool {
        visible && self.open
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
    }

    /// Close first, then choose only when the selected ref differs. `None` is
    /// the automatic fork point.
    pub fn pick(
        &mut self,
        base: Option<ForgeBaseBranch>,
        chosen: Option<&ForgeBaseBranch>,
    ) -> BasePick {
        self.close();
        if base.as_ref().map(|base| base.r#ref.as_str()) == chosen.map(|base| base.r#ref.as_str()) {
            BasePick::Unchanged
        } else {
            BasePick::Choose(base)
        }
    }
}

/// Name the shown commits on the trigger.
pub fn commits_label(
    chosen: Option<&ForgeCommitRange>,
    all: impl FnOnce() -> String,
    range: impl FnOnce(&str, &str) -> String,
) -> String {
    let Some(chosen) = chosen else { return all() };
    if chosen.from == chosen.to {
        chosen.from.chars().take(SHORT_COMMIT).collect()
    } else {
        range(
            &chosen.from.chars().take(SHORT_COMMIT).collect::<String>(),
            &chosen.to.chars().take(SHORT_COMMIT).collect::<String>(),
        )
    }
}

/// State owned by the commit picker while it is mounted.
#[derive(Clone, Debug, Default)]
pub struct CommitMenuModel {
    pub open: bool,
    pub attempt: u64,
    pub rejected: bool,
    pub shift: bool,
    pub anchor: Option<String>,
    pub loaded_key: Option<String>,
}

pub enum CommitChoice {
    Unchanged,
    All,
    Range(ForgeCommitRange),
    Rejected,
}

impl CommitMenuModel {
    pub fn key(version: &str, attempt: u64) -> String {
        format!("{version}\n{attempt}")
    }

    pub fn shown(&self, visible: bool) -> bool {
        visible && self.open
    }

    pub fn should_load(&self, visible: bool, key: &str) -> bool {
        visible && self.loaded_key.as_deref() != Some(key)
    }

    pub fn mark_loaded(&mut self, key: &str) {
        self.loaded_key = Some(key.to_string());
    }

    pub fn close(&mut self) {
        self.open = false;
        self.rejected = false;
    }

    /// Pick all commits, one commit, or—with Shift—a consecutive first-parent
    /// run. Commits are ordered oldest-first, as both source list types are.
    pub fn pick(
        &mut self,
        sha: Option<&str>,
        commits: Option<&[ForgeCommit]>,
        chosen: Option<&ForgeCommitRange>,
    ) -> CommitChoice {
        let Some(sha) = sha else {
            self.close();
            self.anchor = None;
            return if chosen.is_some() {
                CommitChoice::All
            } else {
                CommitChoice::Unchanged
            };
        };
        let Some(commits) = commits else {
            self.close();
            self.anchor = None;
            return CommitChoice::Unchanged;
        };
        let order: Vec<&str> = commits.iter().map(|commit| commit.sha.as_str()).collect();
        let start = if self.shift
            && self
                .anchor
                .as_deref()
                .is_some_and(|anchor| order.contains(&anchor))
        {
            self.anchor.clone().expect("checked")
        } else {
            sha.to_string()
        };
        let start_index = order.iter().position(|item| *item == start);
        let end_index = order.iter().position(|item| *item == sha);
        let (Some(start_index), Some(end_index)) = (start_index, end_index) else {
            self.close();
            return CommitChoice::Unchanged;
        };
        let (from, to) = if start_index <= end_index {
            (start.as_str(), sha)
        } else {
            (sha, start.as_str())
        };
        let range = ForgeCommitRange {
            from: from.to_string(),
            to: to.to_string(),
        };
        if range_start(commits, &range) == Err(RangeStart::NotLinear) {
            self.rejected = true;
            return CommitChoice::Rejected;
        }
        self.close();
        if !self.shift || start == sha {
            self.anchor = Some(sha.to_string());
        }
        if chosen.is_some_and(|chosen| chosen.from == range.from && chosen.to == range.to) {
            CommitChoice::Unchanged
        } else {
            CommitChoice::Range(range)
        }
    }
}

/// Whether a zero-based listed commit falls inside the chosen inclusive range.
pub fn in_chosen_commits(
    index: usize,
    chosen: Option<&ForgeCommitRange>,
    commits: &[ForgeCommit],
) -> bool {
    let Some(chosen) = chosen else { return false };
    let order: Vec<&str> = commits.iter().map(|commit| commit.sha.as_str()).collect();
    let (Some(from), Some(to)) = (
        order.iter().position(|sha| *sha == chosen.from),
        order.iter().position(|sha| *sha == chosen.to),
    ) else {
        return false;
    };
    index >= from && index <= to
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(sha: &str, parent: Option<&str>) -> ForgeCommit {
        ForgeCommit {
            sha: sha.into(),
            parent: parent.map(Into::into),
            title: sha.into(),
            author: None,
            authored_at: String::new(),
        }
    }

    #[test]
    fn shift_selects_a_linear_run_oldest_first() {
        let commits = vec![
            commit("aaa", None),
            commit("bbb", Some("aaa")),
            commit("ccc", Some("bbb")),
        ];
        let mut menu = CommitMenuModel::default();
        menu.pick(Some("bbb"), Some(&commits), None);
        menu.shift = true;
        let picked = menu.pick(Some("aaa"), Some(&commits), None);
        match picked {
            CommitChoice::Range(range) => {
                assert_eq!(range.from, "aaa");
                assert_eq!(range.to, "bbb");
            }
            _ => panic!("expected range"),
        }
    }

    #[test]
    fn non_linear_run_is_rejected_without_closing() {
        let commits = vec![commit("aaa", None), commit("bbb", Some("other"))];
        let mut menu = CommitMenuModel {
            open: true,
            ..CommitMenuModel::default()
        };
        menu.shift = true;
        menu.anchor = Some("aaa".into());
        assert!(matches!(
            menu.pick(Some("bbb"), Some(&commits), None),
            CommitChoice::Rejected
        ));
        assert!(menu.open);
        assert!(menu.rejected);
    }

    #[test]
    fn base_rows_filter_and_suppress_default_duplicate() {
        let value = ForgeBaseBranches {
            automatic: Some(crate::units::u044::types::ForgeAutomaticBase {
                name: "origin/main".into(),
                worktree: false,
            }),
            remote: vec![ForgeBaseBranch {
                r#ref: "refs/remotes/origin/main".into(),
                name: "origin/main".into(),
            }],
            local: vec![ForgeBaseBranch {
                r#ref: "refs/heads/main".into(),
                name: "main".into(),
            }],
        };
        let groups = base_groups(Some(&value), "", |key| key.into());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].id, "automatic");
        assert_eq!(groups[1].id, "local");
    }
}
