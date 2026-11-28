//! Local checkout diff contract.
//!
//! `u044::local_diff` contains the deep, synchronous native-Git port. The
//! re-exports here are intentional: the migration unit boundary is an
//! ownership artifact, while integrators need one stable `u051a` surface.

use std::path::{Component, Path};

pub use crate::units::u044::local_diff::{
    DiffError, DiffResult, ForkPoint, ahead_of, base_branches, chosen_fork_point, fork_point,
    local_changes, local_commits, local_old_text, local_text,
};

/// Whether a diff path stays inside the checkout: relative, without NUL, and
/// without a `..` segment. Both slash kinds are separators, as in the source.
pub fn inside_checkout(path: &str) -> bool {
    if path.is_empty()
        || path.contains('\0')
        || path.starts_with('/')
        || path.len() >= 2 && path.as_bytes()[1] == b':' && path.as_bytes()[0].is_ascii_alphabetic()
    {
        return false;
    }
    !Path::new(path)
        .components()
        .any(|part| matches!(part, Component::ParentDir))
        && !path.split('\\').any(|part| part == "..")
}

#[cfg(test)]
mod tests {
    use super::inside_checkout;

    #[test]
    fn checkout_paths_match_the_source_rule() {
        assert!(inside_checkout("src/main.rs"));
        assert!(inside_checkout("a/../b") == false);
        assert!(inside_checkout("a\\..\\b") == false);
        assert!(!inside_checkout("/tmp/x"));
        assert!(!inside_checkout("C:/temp/x"));
        assert!(!inside_checkout(""));
        assert!(!inside_checkout("a\0b"));
    }
}
