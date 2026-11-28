//! Branch-name rules and labels shared by host and client.

pub const LOCAL_REF_PREFIX: &str = "refs/heads/";
pub const REMOTE_REF_PREFIX: &str = "refs/remotes/";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BranchNameProblem {
    Empty,
    Space,
    Character,
    LeadingDash,
    LeadingSlash,
    TrailingSlash,
    DoubleSlash,
    DoubleDot,
    TrailingDot,
    At,
    AtBrace,
    DotSegment,
    LockSegment,
}

impl BranchNameProblem {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Space => "space",
            Self::Character => "character",
            Self::LeadingDash => "leading-dash",
            Self::LeadingSlash => "leading-slash",
            Self::TrailingSlash => "trailing-slash",
            Self::DoubleSlash => "double-slash",
            Self::DoubleDot => "double-dot",
            Self::TrailingDot => "trailing-dot",
            Self::At => "at",
            Self::AtBrace => "at-brace",
            Self::DotSegment => "dot-segment",
            Self::LockSegment => "lock-segment",
        }
    }
}

fn forbidden_character(c: char) -> bool {
    c.is_control() || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
}

/// First Git branch-format rule broken by `name`, including the worktree service's leading-dash refusal.
pub fn branch_name_problem(name: &str) -> Option<BranchNameProblem> {
    if name.is_empty() {
        return Some(BranchNameProblem::Empty);
    }
    if name.chars().any(char::is_whitespace) {
        return Some(BranchNameProblem::Space);
    }
    if name.chars().any(forbidden_character) {
        return Some(BranchNameProblem::Character);
    }
    if name.starts_with('-') {
        return Some(BranchNameProblem::LeadingDash);
    }
    if name.starts_with('/') {
        return Some(BranchNameProblem::LeadingSlash);
    }
    if name.ends_with('/') {
        return Some(BranchNameProblem::TrailingSlash);
    }
    if name.contains("//") {
        return Some(BranchNameProblem::DoubleSlash);
    }
    if name.contains("..") {
        return Some(BranchNameProblem::DoubleDot);
    }
    if name.ends_with('.') {
        return Some(BranchNameProblem::TrailingDot);
    }
    if name == "@" {
        return Some(BranchNameProblem::At);
    }
    if name.contains("@{") {
        return Some(BranchNameProblem::AtBrace);
    }
    if name.split('/').any(|s| s.starts_with('.')) {
        return Some(BranchNameProblem::DotSegment);
    }
    if name.split('/').any(|s| s.ends_with(".lock")) {
        return Some(BranchNameProblem::LockSegment);
    }
    None
}

/// Display name of a full local or remote-tracking branch ref; other revisions are unchanged.
pub fn branch_label(r#ref: &str) -> &str {
    for prefix in [LOCAL_REF_PREFIX, REMOTE_REF_PREFIX] {
        if r#ref.starts_with(prefix) && r#ref.len() > prefix.len() {
            return &r#ref[prefix.len()..];
        }
    }
    r#ref
}

/// Whether `ref` is the full name of a remote-tracking branch.
pub fn is_remote_ref(r#ref: Option<&str>) -> bool {
    r#ref.is_some_and(|r| r.starts_with(REMOTE_REF_PREFIX) && r.len() > REMOTE_REF_PREFIX.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_branch_names() {
        assert_eq!(branch_name_problem(""), Some(BranchNameProblem::Empty));
        assert_eq!(branch_name_problem("a b"), Some(BranchNameProblem::Space));
        assert_eq!(
            branch_name_problem("-x"),
            Some(BranchNameProblem::LeadingDash)
        );
        assert_eq!(
            branch_name_problem("x//y"),
            Some(BranchNameProblem::DoubleSlash)
        );
        assert_eq!(
            branch_name_problem("x/.y"),
            Some(BranchNameProblem::DotSegment)
        );
        assert_eq!(
            branch_name_problem("x/y.lock"),
            Some(BranchNameProblem::LockSegment)
        );
        assert_eq!(branch_name_problem("feature/x"), None);
        assert_eq!(branch_label("refs/remotes/origin/main"), "origin/main");
        assert!(is_remote_ref(Some("refs/remotes/origin/main")));
    }
}
