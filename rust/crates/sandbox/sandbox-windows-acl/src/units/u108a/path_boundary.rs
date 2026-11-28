//! Canonical directory-boundary checks for workspace and temp capabilities.

use std::io;
#[cfg(test)]
use std::path::Component;
use std::path::{Path, PathBuf};

fn canonical(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

#[cfg(test)]
fn normalize_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            Component::RootDir | Component::Prefix(_) => None,
            Component::CurDir => None,
            Component::ParentDir => Some("..".into()),
        })
        .collect()
}

/// Whether canonical `root` is the same directory as canonical `candidate` or
/// contains it. Canonicalization is mandatory so alias spellings cannot
/// create a second capability boundary.
pub fn canonical_contains(root: &Path, candidate: &Path) -> io::Result<bool> {
    let root = canonical(root)?;
    let candidate = canonical(candidate)?;
    if root == candidate {
        return Ok(true);
    }
    #[cfg(windows)]
    {
        Ok(candidate.strip_prefix(root).is_ok())
    }
    #[cfg(not(windows))]
    {
        // The production target is Windows. The portable implementation keeps
        // exact component semantics for tests and non-Windows development.
        Ok(candidate.strip_prefix(root).is_ok())
    }
}

fn paths_overlap(first: &Path, second: &Path) -> io::Result<bool> {
    Ok(canonical_contains(first, second)? || canonical_contains(second, first)?)
}

/// Whether a temp parent is inside the workspace, where every child below it
/// would inherit the standing workspace capability.
pub fn is_temp_root_inside_workspace(workspace_root: &Path, temp_root: &Path) -> io::Result<bool> {
    canonical_contains(workspace_root, temp_root)
}

/// Reject a temp parent inside the workspace.
pub fn assert_temp_root_outside_workspace(
    workspace_root: &Path,
    temp_root: &Path,
) -> Result<(), String> {
    match is_temp_root_inside_workspace(workspace_root, temp_root) {
        Ok(true) => Err(format!(
            "Windows ACL temp root must be outside the workspace: workspace={}; temp={}",
            workspace_root.display(),
            temp_root.display()
        )),
        Ok(false) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

/// Reject overlap between an actual private temp directory and any writable
/// directory: either inheritance direction would merge the two capabilities.
pub fn assert_private_temp_disjoint(
    writable_dirs: &[impl AsRef<Path>],
    temp_dir: &Path,
) -> Result<(), String> {
    for writable in writable_dirs {
        let writable = writable.as_ref();
        if paths_overlap(writable, temp_dir).map_err(|error| error.to_string())? {
            return Err(format!(
                "AclSandbox private temp directory must be disjoint from writable directories: writable={}; temp={}",
                writable.display(),
                temp_dir.display()
            ));
        }
    }
    Ok(())
}

/// Portable lexical containment used only after both paths have already been
/// canonicalized; exposed for exact unit tests of boundary semantics.
pub fn canonicalized_contains(root: &Path, candidate: &Path) -> bool {
    root == candidate || candidate.strip_prefix(root).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_boundary_rejects_parent_and_sibling() {
        assert!(canonicalized_contains(Path::new("/a/b"), Path::new("/a/b")));
        assert!(canonicalized_contains(
            Path::new("/a/b"),
            Path::new("/a/b/c")
        ));
        assert!(!canonicalized_contains(
            Path::new("/a/b"),
            Path::new("/a/bc")
        ));
        assert!(!canonicalized_contains(Path::new("/a/b"), Path::new("/a")));
    }

    #[test]
    fn normalization_does_not_treat_dotdot_as_child() {
        assert_eq!(
            normalize_components(Path::new("/a/../b")),
            vec!["a", "..", "b"]
        );
    }
}
