//! Branch-name rules and branch labels shared by the Host and the Client,
//! transcribed from `packages/experimental/client-ui-forge/src/branch-name.ts`.

/// Prefix of the full names of local branches.
pub const LOCAL_REF_PREFIX: &str = "refs/heads/";

/// Prefix of the full names of remote-tracking branches.
pub const REMOTE_REF_PREFIX: &str = "refs/remotes/";

/// Why a name cannot be a new branch name: Git's rules for `refs/heads/<name>`,
/// plus the worktree service's refusal of a leading `-`.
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
    /// The discriminant string the TypeScript union uses.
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

/// Characters Git refuses anywhere in a ref name: ASCII controls, `~ ^ : ? * [`,
/// and the backslash.
fn forbidden(character: char) -> bool {
    matches!(
        character,
        '\u{0}'..='\u{1f}' | '\u{7f}' | '~' | '^' | ':' | '?' | '*' | '[' | '\\'
    )
}

/// Find the first rule a new branch name breaks. `git check-ref-format` stays
/// the final check on the Host.
///
/// Returns the broken rule, or `None` when the name passes every rule.
pub fn branch_name_problem(name: &str) -> Option<BranchNameProblem> {
    if name.is_empty() {
        return Some(BranchNameProblem::Empty);
    }
    if name.chars().any(char::is_whitespace) {
        return Some(BranchNameProblem::Space);
    }
    if name.chars().any(forbidden) {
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
    let mut segments = name.split('/');
    if segments.clone().any(|segment| segment.starts_with('.')) {
        return Some(BranchNameProblem::DotSegment);
    }
    if segments.any(|segment| segment.ends_with(".lock")) {
        return Some(BranchNameProblem::LockSegment);
    }
    None
}

/// The name a branch shows: a full local or remote-tracking branch name without
/// its `refs/heads/` or `refs/remotes/` prefix; any other revision, such as a
/// short name an earlier panel recorded, as it is.
pub fn branch_label(reference: &str) -> &str {
    for prefix in [LOCAL_REF_PREFIX, REMOTE_REF_PREFIX] {
        if reference.starts_with(prefix) && reference.len() > prefix.len() {
            return &reference[prefix.len()..];
        }
    }
    reference
}

/// Whether a revision is the full name of a remote-tracking branch, which a
/// worktree creation fetches first.
pub fn is_remote_ref(reference: Option<&str>) -> bool {
    match reference {
        Some(reference) => {
            reference.starts_with(REMOTE_REF_PREFIX) && reference.len() > REMOTE_REF_PREFIX.len()
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_in_order() {
        assert_eq!(branch_name_problem(""), Some(BranchNameProblem::Empty));
        assert_eq!(branch_name_problem("a b"), Some(BranchNameProblem::Space));
        assert_eq!(branch_name_problem("a\tb"), Some(BranchNameProblem::Space));
        assert_eq!(
            branch_name_problem("a~b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("a^b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("a:b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("a?b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("a*b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("a[b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("a\\b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("a\u{7f}b"),
            Some(BranchNameProblem::Character)
        );
        assert_eq!(
            branch_name_problem("-name"),
            Some(BranchNameProblem::LeadingDash)
        );
        assert_eq!(
            branch_name_problem("/name"),
            Some(BranchNameProblem::LeadingSlash)
        );
        assert_eq!(
            branch_name_problem("name/"),
            Some(BranchNameProblem::TrailingSlash)
        );
        assert_eq!(
            branch_name_problem("a//b"),
            Some(BranchNameProblem::DoubleSlash)
        );
        assert_eq!(
            branch_name_problem("a..b"),
            Some(BranchNameProblem::DoubleDot)
        );
        assert_eq!(
            branch_name_problem("name."),
            Some(BranchNameProblem::TrailingDot)
        );
        assert_eq!(branch_name_problem("@"), Some(BranchNameProblem::At));
        assert_eq!(
            branch_name_problem("a@{b"),
            Some(BranchNameProblem::AtBrace)
        );
        assert_eq!(
            branch_name_problem("a/.b"),
            Some(BranchNameProblem::DotSegment)
        );
        assert_eq!(
            branch_name_problem(".hidden"),
            Some(BranchNameProblem::DotSegment)
        );
        assert_eq!(
            branch_name_problem("a/b.lock"),
            Some(BranchNameProblem::LockSegment)
        );
        assert_eq!(branch_name_problem("feature/x"), None);
        assert_eq!(branch_name_problem("main"), None);
    }

    #[test]
    fn labels() {
        assert_eq!(branch_label("refs/heads/main"), "main");
        assert_eq!(branch_label("refs/remotes/origin/main"), "origin/main");
        assert_eq!(branch_label("refs/heads/"), "refs/heads/");
        assert_eq!(branch_label("main"), "main");
        assert_eq!(branch_label("refs/tags/v1"), "refs/tags/v1");
    }

    #[test]
    fn remote_refs() {
        assert!(is_remote_ref(Some("refs/remotes/origin/main")));
        assert!(!is_remote_ref(Some("refs/remotes/")));
        assert!(!is_remote_ref(Some("refs/heads/main")));
        assert!(!is_remote_ref(None));
    }
}
