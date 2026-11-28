//! Validation of a chosen consecutive first-parent commit run.

use super::types::{ForgeCommit, ForgeCommitRange};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeStart {
    Missing,
    NotLinear,
}

/// Validate a range against commits listed oldest-first and return its first commit.
pub fn range_start<'a>(
    commits: &'a [ForgeCommit],
    range: &ForgeCommitRange,
) -> Result<&'a ForgeCommit, RangeStart> {
    let first = commits.iter().position(|c| c.sha == range.from);
    let last = commits.iter().position(|c| c.sha == range.to);
    let (Some(first), Some(last)) = (first, last) else {
        return Err(RangeStart::Missing);
    };
    if last < first {
        return Err(RangeStart::Missing);
    }
    for index in first + 1..=last {
        if commits[index].parent.as_deref() != Some(commits[index - 1].sha.as_str()) {
            return Err(RangeStart::NotLinear);
        }
    }
    Ok(&commits[first])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(sha: &str, parent: Option<&str>) -> ForgeCommit {
        ForgeCommit {
            sha: sha.into(),
            parent: parent.map(Into::into),
            title: String::new(),
            author: None,
            authored_at: String::new(),
        }
    }
    #[test]
    fn validates_linear_ranges() {
        let commits = vec![c("a", None), c("b", Some("a")), c("c", Some("b"))];
        assert!(
            range_start(
                &commits,
                &ForgeCommitRange {
                    from: "a".into(),
                    to: "c".into()
                }
            )
            .is_ok()
        );
        assert_eq!(
            range_start(
                &commits,
                &ForgeCommitRange {
                    from: "c".into(),
                    to: "a".into()
                }
            ),
            Err(RangeStart::Missing)
        );
    }
}
