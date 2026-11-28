//! Directory navigation derived only from the files in one loaded diff.
//!
//! This is the native, allocation-explicit projection of `client/file-tree.ts`.
//! Git paths are forward-slash separated on every platform.

use std::collections::HashSet;

use crate::units::u044::types::ForgeDiffFile;

/// A changed file or a compacted chain of directories containing changed files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangedFileNode {
    File {
        path: String,
        name: String,
        file: Box<ForgeDiffFile>,
    },
    Directory {
        path: String,
        name: String,
        children: Vec<ChangedFileNode>,
    },
}

impl ChangedFileNode {
    pub fn path(&self) -> &str {
        match self {
            Self::File { path, .. } | Self::Directory { path, .. } => path,
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::File { name, .. } | Self::Directory { name, .. } => name,
        }
    }
    pub fn children(&self) -> &[ChangedFileNode] {
        match self {
            Self::Directory { children, .. } => children,
            Self::File { .. } => &[],
        }
    }
}

#[derive(Default)]
struct Directory {
    path: String,
    name: String,
    directories: Vec<Directory>,
    files: Vec<ForgeDiffFile>,
}

impl Directory {
    fn child_mut(&mut self, name: &str) -> &mut Directory {
        if let Some(index) = self.directories.iter().position(|item| item.name == name) {
            return &mut self.directories[index];
        }
        let path = if self.path.is_empty() {
            name.to_string()
        } else {
            format!("{}/{name}", self.path)
        };
        self.directories.push(Directory {
            path,
            name: name.to_string(),
            directories: Vec::new(),
            files: Vec::new(),
        });
        self.directories.last_mut().expect("child just inserted")
    }
}

fn utf16_units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn ordered(mut nodes: Vec<ChangedFileNode>) -> Vec<ChangedFileNode> {
    // JavaScript `<` compares UTF-16 code units, not Unicode scalar values; the difference is
    // observable for supplementary-plane paths beside BMP paths U+E000..U+FFFF.
    nodes.sort_by(|left, right| utf16_units(left.name()).cmp(&utf16_units(right.name())));
    nodes
}

fn children_of(directory: &Directory) -> Vec<ChangedFileNode> {
    let directories = directory
        .directories
        .iter()
        .map(|child| {
            let mut leaf = child;
            let mut name = child.name.clone();
            while leaf.files.is_empty() && leaf.directories.len() == 1 {
                let next = &leaf.directories[0];
                name.push('/');
                name.push_str(&next.name);
                leaf = next;
            }
            ChangedFileNode::Directory {
                path: leaf.path.clone(),
                name,
                children: children_of(leaf),
            }
        })
        .collect();
    let files = directory
        .files
        .iter()
        .map(|file| {
            let name = file.path[file.path.rfind('/').map_or(0, |at| at + 1)..].to_string();
            ChangedFileNode::File {
                path: file.path.clone(),
                name,
                file: Box::new(file.clone()),
            }
        })
        .collect();
    let mut out = ordered(directories);
    out.extend(ordered(files));
    out
}

/// Build a directory-first tree, compacting directories with a single directory child.
pub fn changed_file_tree(files: &[ForgeDiffFile]) -> Vec<ChangedFileNode> {
    let mut root = Directory::default();
    for file in files {
        let mut directory = &mut root;
        let parts: Vec<&str> = file.path.split('/').collect();
        for name in parts.iter().take(parts.len().saturating_sub(1)) {
            directory = directory.child_mut(name);
        }
        directory.files.push(file.clone());
    }
    children_of(&root)
}

/// Read every file in the tree's depth-first display order, independent of folds and filtering.
pub fn files_in_tree_order(nodes: &[ChangedFileNode]) -> Vec<ForgeDiffFile> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            ChangedFileNode::File { file, .. } => out.push((**file).clone()),
            ChangedFileNode::Directory { children, .. } => {
                out.extend(files_in_tree_order(children))
            }
        }
    }
    out
}

/// Find viewed files and directories whose every file is viewed.
///
/// Unlike a short-circuiting `all`, every child is visited before the directory result is
/// decided; viewed files below an unviewed sibling therefore still appear in the result.
pub fn viewed_nodes(nodes: &[ChangedFileNode], viewed: &HashSet<String>) -> HashSet<String> {
    fn visit(node: &ChangedFileNode, viewed: &HashSet<String>, done: &mut HashSet<String>) -> bool {
        let complete = match node {
            ChangedFileNode::File { path, .. } => viewed.contains(path),
            ChangedFileNode::Directory { children, .. } => {
                let results: Vec<bool> = children
                    .iter()
                    .map(|child| visit(child, viewed, done))
                    .collect();
                results.iter().all(|complete| *complete)
            }
        };
        if complete {
            done.insert(node.path().to_string());
        }
        complete
    }
    let mut done = HashSet::new();
    for node in nodes {
        visit(node, viewed, &mut done);
    }
    done
}

/// Keep matching files and their ancestors without changing directory identities.
pub fn filter_file_tree(nodes: &[ChangedFileNode], query: &str) -> Vec<ChangedFileNode> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return nodes.to_vec();
    }
    let mut out = Vec::new();
    for node in nodes {
        match node {
            ChangedFileNode::File { path, name, file } => {
                if path.to_lowercase().contains(&needle)
                    || file
                        .previous_path
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&needle)
                {
                    out.push(ChangedFileNode::File {
                        path: path.clone(),
                        name: name.clone(),
                        file: file.clone(),
                    });
                }
            }
            ChangedFileNode::Directory {
                path,
                name,
                children,
            } => {
                let children = filter_file_tree(children, &needle);
                if !children.is_empty() {
                    out.push(ChangedFileNode::Directory {
                        path: path.clone(),
                        name: name.clone(),
                        children,
                    });
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ForgeDiffStatus;

    fn file(path: &str) -> ForgeDiffFile {
        ForgeDiffFile {
            path: path.into(),
            previous_path: None,
            status: ForgeDiffStatus::Modified,
            binary: false,
            oversized: false,
            untracked: false,
            additions: 0,
            deletions: 0,
            hunks: vec![],
            layer: crate::units::u044::types::ForgeFileLayer::Implementation,
            digest: String::new(),
        }
    }

    #[test]
    fn compacts_single_directory_chains_and_orders_directories_first() {
        let tree = changed_file_tree(&[file("z/a/b/c.rs"), file("a.rs")]);
        assert_eq!(tree[0].name(), "z/a/b");
        assert_eq!(tree[1].name(), "a.rs");
    }

    #[test]
    fn viewed_directories_require_every_child_but_visit_all_children() {
        let tree = changed_file_tree(&[file("d/seen.rs"), file("d/unseen.rs")]);
        let mut viewed = HashSet::new();
        viewed.insert("d/seen.rs".to_string());
        let nodes = viewed_nodes(&tree, &viewed);
        assert!(nodes.contains("d/seen.rs"));
        assert!(!nodes.contains("d"));
    }
}
