//! Repository index: package manifests and file inventory without packer policy.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryPackage {
    pub name: String,
    pub directory: PathBuf,
    pub version: String,
    pub dependencies: BTreeSet<String>,
    pub files: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct RepositoryIndex {
    pub packages: BTreeMap<String, RepositoryPackage>,
}

fn package_dependencies(manifest: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for key in ["dependencies", "peerDependencies", "optionalDependencies"] {
        if let Some(object) = manifest.get(key).and_then(Value::as_object) {
            out.extend(object.keys().cloned());
        }
    }
    out
}

pub fn read_package(directory: &Path) -> anyhow::Result<Option<RepositoryPackage>> {
    let manifest_path = directory.join("package.json");
    if !manifest_path.is_file() {
        return Ok(None);
    }
    let manifest: Value = serde_json::from_slice(&fs::read(manifest_path)?)?;
    let Some(name) = manifest.get("name").and_then(Value::as_str) else {
        return Ok(None);
    };
    Ok(Some(RepositoryPackage {
        name: name.into(),
        directory: directory.into(),
        version: manifest
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.0.0")
            .into(),
        dependencies: package_dependencies(&manifest),
        files: manifest
            .get("files")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect()
            }),
    }))
}

/// Index workspace packages by scanning immediate directories recursively while pruning
/// node_modules, dot directories and build output.
pub fn index_workspaces(root: &Path) -> anyhow::Result<RepositoryIndex> {
    let mut packages = BTreeMap::new();
    fn walk(
        directory: &Path,
        packages: &mut BTreeMap<String, RepositoryPackage>,
    ) -> anyhow::Result<()> {
        if let Some(package) = read_package(directory)? {
            packages.entry(package.name.clone()).or_insert(package);
        }
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "node_modules"
                || name.starts_with('.')
                || matches!(name.as_str(), "target" | "dist" | "lib")
            {
                continue;
            }
            walk(&entry.path(), packages)?;
        }
        Ok(())
    }
    if root.is_dir() {
        walk(root, &mut packages)?;
    }
    Ok(RepositoryIndex { packages })
}

/// Resolve a dependency with Node's upward node_modules walk.
pub fn resolve_dependency(from_directory: &Path, name: &str) -> Option<PathBuf> {
    let mut directory = Some(from_directory);
    while let Some(current) = directory {
        let candidate = current.join("node_modules").join(name);
        if candidate.join("package.json").is_file() {
            return candidate.canonicalize().ok();
        }
        directory = current.parent();
    }
    None
}

/// Recursively collect regular files under `root`, applying `keep` to slash-normalized
/// root-relative paths. Dot directories and nested node_modules are package-manager residue.
pub fn collect_tree(
    root: &Path,
    keep: impl Fn(&str) -> bool,
    preserve_directories: bool,
) -> anyhow::Result<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    fn walk(
        root: &Path,
        directory: &Path,
        out: &mut BTreeMap<String, Vec<u8>>,
        keep: &dyn Fn(&str) -> bool,
        preserve: bool,
    ) -> anyhow::Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let name = entry.file_name().to_string_lossy().to_string();
            if ty.is_dir() {
                if !preserve && (name == "node_modules" || name.starts_with('.')) {
                    continue;
                }
                walk(root, &entry.path(), out, keep, preserve)?;
                continue;
            }
            if !ty.is_file() {
                continue;
            }
            let relative = entry
                .path()
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            if keep(&relative) {
                out.insert(relative, fs::read(entry.path())?);
            }
        }
        Ok(())
    }
    walk(root, root, &mut out, &keep, preserve_directories)?;
    Ok(out)
}
