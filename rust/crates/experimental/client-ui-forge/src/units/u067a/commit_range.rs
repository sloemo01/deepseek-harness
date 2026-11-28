//! Checks of a chosen run of commits against a commit list, transcribed from
//! `packages/experimental/client-ui-forge/src/commit-range.ts`.

use serde::{Deserialize, Serialize};

/// One commit of a commit list, oldest first within the list. Mirror of the
/// forge vocabulary's `ForgeCommit` (owned by the forge crate); defined
/// locally because the workspace lockfile fixes this crate's dependency
/// edges during the migration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeCommit {
    pub sha: String,
    /// First parent, or null for a root commit.
    pub parent: Option<String>,
    pub title: String,
    pub author: Option<String>,
    #[serde(rename = "authoredAt")]
    pub authored_at: String,
}

/// Consecutive commits a changes view shows instead of its whole comparison,
/// named by full object names in the order the commit list shows them, oldest
/// first; the view shows the changes from the first commit's first parent to
/// the last. Mirror of the oracle `ForgeCommitRange` (owned by the shared
/// types unit; kept local until that unit lands).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ForgeCommitRange {
    /// First, oldest commit shown.
    pub from: String,
    /// Last, newest commit shown; equal to `from` for one commit.
    pub to: String,
}

/// Result of [`range_start`]: the first chosen commit, or why the run does
/// not describe a linear range of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RangeStart<'a> {
    /// The first chosen commit.
    Commit(&'a ForgeCommit),
    /// An end is not listed, or `to` is listed before `from`.
    Missing,
    /// A commit of the run does not have the commit listed before it as its
    /// first parent.
    NotLinear,
}

/// Find the first commit of a chosen run in a commit list. Two ends describe
/// the run only when each commit after the first has the commit listed before
/// it as its first parent, so the changes from the first commit's first parent
/// to the last commit are exactly the run's changes.
///
/// * `commits` — listed commits, oldest first.
/// * `range` — the chosen run.
pub fn range_start<'a>(commits: &'a [ForgeCommit], range: &ForgeCommitRange) -> RangeStart<'a> {
    let first = commits.iter().position(|commit| commit.sha == range.from);
    let last = commits.iter().position(|commit| commit.sha == range.to);
    let (first, last) = match (first, last) {
        (Some(first), Some(last)) => (first, last),
        // TypeScript: `findIndex` yields -1 for a missing end; `last < first`
        // (-1 < anything) is then true, so both ends missing or one missing is
        // `missing` — except when `from` is missing and `to` is listed, where
        // `start` is undefined, which is `missing` too. Every missing-end case
        // is `missing`.
        _ => return RangeStart::Missing,
    };
    if last < first {
        return RangeStart::Missing;
    }
    let start = &commits[first];
    for index in (first + 1)..=last {
        if commits[index].parent.as_deref() != Some(commits[index - 1].sha.as_str()) {
            return RangeStart::NotLinear;
        }
    }
    RangeStart::Commit(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(sha: &str, parent: Option<&str>) -> ForgeCommit {
        ForgeCommit {
            sha: sha.to_owned(),
            parent: parent.map(str::to_owned),
            title: String::new(),
            author: None,
            authored_at: String::new(),
        }
    }

    fn list() -> Vec<ForgeCommit> {
        vec![
            commit("a", None),
            commit("b", Some("a")),
            commit("c", Some("b")),
            commit("d", Some("c")),
        ]
    }

    #[test]
    fn linear_runs() {
        let commits = list();
        let range = ForgeCommitRange {
            from: "b".into(),
            to: "d".into(),
        };
        match range_start(&commits, &range) {
            RangeStart::Commit(start) => assert_eq!(start.sha, "b"),
            other => panic!("expected the first commit, got {other:?}"),
        }
        let one = ForgeCommitRange {
            from: "c".into(),
            to: "c".into(),
        };
        assert!(matches!(range_start(&commits, &one), RangeStart::Commit(_)));
    }

    #[test]
    fn missing_ends() {
        let commits = list();
        for (from, to) in [("x", "c"), ("b", "x"), ("d", "b")] {
            let range = ForgeCommitRange {
                from: from.into(),
                to: to.into(),
            };
            assert_eq!(
                range_start(&commits, &range),
                RangeStart::Missing,
                "{from}..{to}"
            );
        }
    }

    #[test]
    fn non_linear_runs() {
        let mut commits = list();
        commits[2].parent = Some("a".to_owned());
        let range = ForgeCommitRange {
            from: "a".into(),
            to: "d".into(),
        };
        assert_eq!(range_start(&commits, &range), RangeStart::NotLinear);
    }
}
