//! Explicit workspace-backed resolver for legacy JavaScript plugin packages.
//!
//! Native factories always win in the Loader. This resolver is only the narrow
//! compatibility path for entries that still name TypeScript plugin packages:
//! it resolves a package that is physically present in the workspace and lets
//! Node's own package/export resolution handle subpaths such as
//! `@deepseek-ai/dsh-plugin-manager/tools`.

use dsh_prelude::anyhow::Result;
use dsh_vendor_loader::units::u101b::{LegacyModule, LegacyResolver};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use url::Url;

/// Resolver bound to one immutable workspace/install root.
///
/// The scan is eager and loud for malformed package metadata. Unknown packages
/// return `None` so the Loader reports its normal unresolved-entry diagnostic;
/// this resolver never guesses a fallback module.
pub struct WorkspaceLegacyResolver {
    packages: BTreeMap<String, PathBuf>,
}

impl WorkspaceLegacyResolver {
    /// Scan `<root>/packages/*/*/package.json` once.
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        let mut packages = BTreeMap::new();
        let groups = match fs::read_dir(root.join("packages")) {
            Ok(groups) => groups,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self { packages });
            }
            Err(error) => return Err(error.into()),
        };
        for group in groups {
            let group = group?.path();
            if !group.is_dir() {
                continue;
            }
            for package in fs::read_dir(group)? {
                let package = package?.path();
                let manifest_path = package.join("package.json");
                if !manifest_path.is_file() {
                    continue;
                }
                let manifest: Value =
                    serde_json::from_slice(&fs::read(&manifest_path)?).map_err(|error| {
                        dsh_prelude::anyhow::anyhow!("parse {}: {error}", manifest_path.display())
                    })?;
                let Some(name) = manifest["name"].as_str() else {
                    continue;
                };
                packages.insert(name.to_owned(), package);
            }
        }
        Ok(Self { packages })
    }

    /// Package rows discovered at construction time.
    pub fn package_count(&self) -> usize {
        self.packages.len()
    }

    fn package_specifier(name: &str) -> Option<&str> {
        let mut segments = name.split('/');
        let scope = segments.next()?;
        let package = segments.next()?;
        if scope.starts_with('@') && !package.is_empty() {
            Some(name.split_at(scope.len() + 1 + package.len()).0)
        } else {
            None
        }
    }

    fn base_url(package: &Path) -> Option<String> {
        Url::from_file_path(package.join("cordis.yml"))
            .ok()
            .map(|url| url.into())
    }
}

impl LegacyResolver for WorkspaceLegacyResolver {
    fn resolve(&self, _id: &str, name: &str) -> Result<Option<LegacyModule>> {
        let Some(package_name) = Self::package_specifier(name) else {
            return Ok(None);
        };
        let Some(package) = self.packages.get(package_name) else {
            return Ok(None);
        };
        Ok(Some(LegacyModule {
            specifier: name.to_owned(),
            base_url: Self::base_url(package),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_workspace_package_and_preserves_subpath() {
        let temp = tempfile::tempdir().unwrap();
        let package = temp.path().join("packages/boot/plugin-manager");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@deepseek-ai/dsh-plugin-manager"}"#,
        )
        .unwrap();
        let resolver = WorkspaceLegacyResolver::new(temp.path()).unwrap();
        let module = resolver
            .resolve("plugin-manager", "@deepseek-ai/dsh-plugin-manager/tools")
            .unwrap()
            .unwrap();
        assert_eq!(module.specifier, "@deepseek-ai/dsh-plugin-manager/tools");
        assert!(
            module
                .base_url
                .unwrap()
                .ends_with("/packages/boot/plugin-manager/cordis.yml")
        );
        assert!(
            resolver
                .resolve("missing", "@deepseek-ai/dsh-missing")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn bare_or_relative_names_are_not_workspace_packages() {
        assert_eq!(
            WorkspaceLegacyResolver::package_specifier("plain-package"),
            None
        );
        assert_eq!(WorkspaceLegacyResolver::package_specifier("./local"), None);
        assert_eq!(
            WorkspaceLegacyResolver::package_specifier("@scope/pkg/subpath"),
            Some("@scope/pkg")
        );
    }
}
