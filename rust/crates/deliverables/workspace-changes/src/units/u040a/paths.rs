//! Path classification and display forms for changed files.
//!
//! Ported from `packages/deliverables/workspace-changes/src/paths.ts`.

use std::collections::HashSet;

use dsh_prelude::tokio;
use std::path::{Component, Path, PathBuf};

/// Slash-separated form of a native relative path.
pub fn to_posix(path: &str) -> String {
    path.split(std::path::MAIN_SEPARATOR)
        .collect::<Vec<_>>()
        .join("/")
}

fn normalize_components(path: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {}
            Component::ParentDir => {
                if out.last().is_some_and(|last| last != "..") {
                    out.pop();
                } else {
                    out.push("..".to_string());
                }
            }
            Component::Normal(part) => out.push(part.to_string_lossy().into_owned()),
        }
    }
    out
}

fn relative_components(from: &Path, to: &Path) -> Option<Vec<String>> {
    if from.is_absolute() != to.is_absolute() {
        return None;
    }
    let a = normalize_components(from);
    let b = normalize_components(to);
    let mut common = 0;
    while common < a.len() && common < b.len() && a[common] == b[common] {
        common += 1;
    }
    let mut rel = vec!["..".to_string(); a.len() - common];
    rel.extend(b[common..].iter().cloned());
    Some(rel)
}

/// Lexical relative path in the style of Node's `path.relative`.
pub fn relative_path(from: &str, to: &str) -> String {
    let from_path = Path::new(from);
    let to_path = Path::new(to);
    if let Some(stripped) = to_path.strip_prefix(from_path).ok().filter(|_| from == to) {
        return stripped.to_string_lossy().into_owned();
    }
    match relative_components(from_path, to_path) {
        Some(parts) => parts.join(std::path::MAIN_SEPARATOR_STR),
        None => to.to_string(),
    }
}

/// Whether `path` is `root` or lies under it.
pub fn is_inside(root: &str, path: &str) -> bool {
    let root_path = Path::new(root);
    let path = Path::new(path);
    if root_path.as_os_str().is_empty() {
        return false;
    }
    path == root_path || path.starts_with(root_path)
}

/// Canonical spellings of the host `/tmp` and platform temporary area.
pub async fn temporary_roots_default() -> Vec<String> {
    temporary_roots(&[
        "/tmp".to_string(),
        std::env::temp_dir().to_string_lossy().into_owned(),
    ])
    .await
}

/// Canonical spellings of the temporary directories a workspace-write sandbox grants.
pub async fn temporary_roots(candidates: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    for root in candidates {
        for value in [root.clone(), canonical_path(root).await] {
            if seen.insert(value.clone()) {
                roots.push(value);
            }
        }
    }
    roots
}

/// Symlink-resolved path, resolving a missing path through its nearest existing ancestor.
pub async fn canonical_path(path: &str) -> String {
    let original = path;
    let mut missing = Vec::new();
    let mut head = PathBuf::from(path);
    loop {
        match tokio::fs::canonicalize(&head).await {
            Ok(real) => {
                let mut out = real;
                for part in missing.iter().rev() {
                    out.push(part);
                }
                return out.to_string_lossy().into_owned();
            }
            Err(_) => {
                let Some(parent) = head.parent().map(Path::to_path_buf) else {
                    return original.to_string();
                };
                if parent == head || parent.parent().is_none() {
                    return original.to_string();
                }
                let Some(name) = head
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                else {
                    return original.to_string();
                };
                missing.push(name);
                head = parent;
            }
        }
    }
}

/// Whether a file lives under a temporary root.
pub fn is_temporary_path(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|root| is_inside(root, path))
}

/// Sort key and label of a changed file.
pub fn display_path_of(absolute: &str, cwd: &str, root: &str, home: &str) -> String {
    if is_inside(cwd, absolute) || is_inside(root, absolute) {
        return to_posix(&relative_path(cwd, absolute));
    }
    if !home.is_empty() && is_inside(home, absolute) {
        return format!("~/{}", to_posix(&relative_path(home, absolute)));
    }
    to_posix(absolute)
}

/// The durable `path` field: relative inside the working directory, absolute elsewhere.
pub fn durable_path_of(absolute: &str, cwd: &str) -> String {
    if is_inside(cwd, absolute) {
        to_posix(&relative_path(cwd, absolute))
    } else {
        absolute.to_string()
    }
}

/// Code-unit order of display paths.
pub fn compare_display(a: &str, b: &str) -> std::cmp::Ordering {
    a.cmp(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_and_durable_paths_match_source_cases() {
        let cwd = "/home/u/proj/pkg";
        let root = "/home/u/proj";
        let home = "/home/u";
        assert_eq!(
            display_path_of("/home/u/proj/pkg/src/a.ts", cwd, root, home),
            "src/a.ts"
        );
        assert_eq!(
            display_path_of("/home/u/proj/other/b.ts", cwd, root, home),
            "../other/b.ts"
        );
        assert_eq!(
            display_path_of("/home/u/.zshrc", cwd, root, home),
            "~/.zshrc"
        );
        assert_eq!(display_path_of("/etc/hosts", cwd, root, home), "/etc/hosts");
        assert_eq!(
            display_path_of("/home/u/.zshrc", cwd, root, ""),
            "/home/u/.zshrc"
        );
        assert_eq!(durable_path_of("/home/u/proj/pkg/a.ts", cwd), "a.ts");
        assert_eq!(
            durable_path_of("/home/u/proj/b.ts", cwd),
            "/home/u/proj/b.ts"
        );
    }

    #[test]
    fn display_sort_is_code_unit_order() {
        let mut displays = vec!["src/b", "~/x", "../a", "/etc/h", "src/a"];
        displays.sort_by(|a, b| compare_display(a, b));
        assert_eq!(displays, vec!["../a", "/etc/h", "src/a", "src/b", "~/x"]);
    }
    #[tokio::test]
    async fn canonical_path_resolves_missing_files_through_nearest_existing_ancestor() {
        let root = std::env::temp_dir().join(format!("dsh-canonical-test-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(root.join("real/nested"))
            .await
            .unwrap();
        #[cfg(unix)]
        tokio::fs::symlink(root.join("real"), root.join("link"))
            .await
            .unwrap();
        #[cfg(windows)]
        tokio::fs::symlink_dir(root.join("real"), root.join("link"))
            .await
            .unwrap();
        let real = tokio::fs::canonicalize(root.join("real")).await.unwrap();
        let canonical = canonical_path(&root.join("link/nested/new.txt").to_string_lossy()).await;
        assert_eq!(canonical, real.join("nested/new.txt").to_string_lossy());
        let canonical =
            canonical_path(&root.join("link/missing/deeper/new.txt").to_string_lossy()).await;
        assert_eq!(
            canonical,
            real.join("missing/deeper/new.txt").to_string_lossy()
        );
        assert_eq!(
            canonical_path("/definitely/missing/root/file").await,
            "/definitely/missing/root/file"
        );
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
}
