//! Directory navigation derived only from the files in one loaded diff.

use std::collections::HashSet;

use crate::units::u044::types::ForgeDiffFile;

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
    fn child_mut<'a>(&'a mut self, name: &str) -> &'a mut Directory {
        if let Some(index) = self.directories.iter().position(|d| d.name == name) {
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
            ..Directory::default()
        });
        self.directories.last_mut().expect("just pushed")
    }
}

fn sorted<T: AsRef<str>>(mut items: Vec<(T, ChangedFileNode)>) -> Vec<ChangedFileNode> {
    items.sort_by(|a, b| a.0.as_ref().cmp(b.0.as_ref()));
    items.into_iter().map(|(_, node)| node).collect()
}

fn children_of(directory: &Directory) -> Vec<ChangedFileNode> {
    let mut directories = Vec::new();
    for child in &directory.directories {
        let mut leaf = child;
        let mut name = child.name.clone();
        while leaf.files.is_empty() && leaf.directories.len() == 1 {
            let next = &leaf.directories[0];
            name.push('/');
            name.push_str(&next.name);
            leaf = next;
        }
        directories.push((
            name.clone(),
            ChangedFileNode::Directory {
                path: leaf.path.clone(),
                name,
                children: children_of(leaf),
            },
        ));
    }
    let mut files = Vec::new();
    for file in &directory.files {
        let name = file
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&file.path)
            .to_string();
        files.push((
            name.clone(),
            ChangedFileNode::File {
                path: file.path.clone(),
                name,
                file: Box::new(file.clone()),
            },
        ));
    }
    let mut out = sorted(directories);
    out.extend(sorted(files));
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

/// Read every file in depth-first display order.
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

/// Paths of viewed files and directories whose every file is viewed.
pub fn viewed_nodes(nodes: &[ChangedFileNode], viewed: &HashSet<String>) -> HashSet<String> {
    fn visit(node: &ChangedFileNode, viewed: &HashSet<String>, done: &mut HashSet<String>) -> bool {
        let complete = match node {
            ChangedFileNode::File { path, .. } => viewed.contains(path),
            ChangedFileNode::Directory { children, .. } => {
                children.iter().all(|child| visit(child, viewed, done))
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
            ChangedFileNode::File { path, file, .. } => {
                if path.to_lowercase().contains(&needle)
                    || file
                        .previous_path
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&needle)
                {
                    out.push(node.clone());
                }
            }
            ChangedFileNode::Directory {
                path,
                name,
                children,
            } => {
                let filtered = filter_file_tree(children, &needle);
                if !filtered.is_empty() {
                    out.push(ChangedFileNode::Directory {
                        path: path.clone(),
                        name: name.clone(),
                        children: filtered,
                    });
                }
            }
        }
    }
    out
}
