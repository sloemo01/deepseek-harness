//! Select Official bundle packages from the running installation without importing provider code.

use crate::units::u094c::types::InstallTarget;
use dsh_boot_app_boot::units::u093a::{ProfileManifest, bundle_patch_paths};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct OfficialInstallTargetError {
    pub message: String,
}

impl OfficialInstallTargetError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

fn manifest_at(file: &Path) -> Result<ProfileManifest, OfficialInstallTargetError> {
    let text = fs::read_to_string(file).map_err(|error| {
        OfficialInstallTargetError::new(format!(
            "failed to read manifest {}: {error}",
            file.display()
        ))
    })?;
    serde_json::from_str(&text).map_err(|error| {
        OfficialInstallTargetError::new(format!(
            "failed to parse manifest {}: {error}",
            file.display()
        ))
    })
}

fn lexically_resolved(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn workspace_package_manifests(root: &Path) -> Vec<(PathBuf, ProfileManifest)> {
    let packages = root.join("packages");
    let mut groups: Vec<PathBuf> = fs::read_dir(&packages)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    groups.sort();
    let mut matches = Vec::new();
    for group in groups {
        let mut children: Vec<PathBuf> = fs::read_dir(&group)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        children.sort();
        for child in children {
            let file = child.join("package.json");
            if file.is_file() {
                if let Ok(manifest) = manifest_at(&file) {
                    matches.push((file, manifest));
                }
            }
        }
    }
    matches
}

fn string_extra<'a>(manifest: &'a ProfileManifest, field: &str) -> Option<&'a str> {
    manifest.extra.get(field).and_then(Value::as_str)
}

/// Offer a source checkout link or an exact published package version.
///
/// Source installations are identified by the real CLI manifest and its
/// unpacked workspace dependencies. An incomplete checkout is an error, never
/// a registry fallback.
pub fn official_bundle_install_target(
    name: &str,
    install_anchor: &Path,
    version: &str,
) -> Result<InstallTarget, OfficialInstallTargetError> {
    let anchor = fs::canonicalize(install_anchor).map_err(|error| {
        OfficialInstallTargetError::new(format!(
            "failed to resolve installation anchor {}: {error}",
            install_anchor.display()
        ))
    })?;
    let installation = manifest_at(&anchor)?;
    let source = installation.name.as_deref() == Some("@deepseek-ai/dsh")
        && installation
            .dependencies
            .as_ref()
            .is_some_and(|dependencies| {
                dependencies
                    .values()
                    .any(|value| value.starts_with("workspace:"))
            });
    if !source {
        return Ok(InstallTarget {
            spec: format!("{name}@{version}"),
            version: version.into(),
        });
    }
    let anchor_dir = anchor.parent().unwrap_or_else(|| Path::new("/"));
    let root = lexically_resolved(&anchor_dir.join("../.."));
    let expected_anchor = root.join("apps").join("cli").join("package.json");
    let root_manifest_file = root.join("package.json");
    let root_is_checkout = root_manifest_file.is_file()
        && manifest_at(&root_manifest_file)
            .ok()
            .and_then(|manifest| manifest.name)
            .as_deref()
            == Some("@deepseek-ai/dsh-root");
    if anchor != expected_anchor || !root_is_checkout {
        return Err(OfficialInstallTargetError::new(format!(
            "Official bundle {name}: source DSH installation {} requires its complete workspace checkout",
            anchor.display()
        )));
    }
    let matches: Vec<(PathBuf, ProfileManifest)> = workspace_package_manifests(&root)
        .into_iter()
        .filter(|(_, manifest)| manifest.name.as_deref() == Some(name))
        .collect();
    if matches.len() != 1 {
        return Err(OfficialInstallTargetError::new(format!(
            "Official bundle {name}: expected one workspace package in {}, found {}; restore the checkout and run pnpm install",
            root.display(),
            matches.len()
        )));
    }
    let (file, manifest) = matches.into_iter().next().unwrap();
    let directory =
        fs::canonicalize(file.parent().unwrap_or_else(|| Path::new("/"))).map_err(|error| {
            OfficialInstallTargetError::new(format!(
                "failed to resolve workspace package {}: {error}",
                file.display()
            ))
        })?;
    let bundle = manifest.dsh.as_ref().and_then(|dsh| dsh.get("bundle"));
    if manifest.version.as_deref() != Some(version)
        || manifest.private == Some(true)
        || bundle.is_none()
    {
        return Err(OfficialInstallTargetError::new(format!(
            "Official bundle {name}: {} must declare a public bundle at DSH version {version}",
            file.display()
        )));
    }
    let main = string_extra(&manifest, "main").map(|main| directory.join(main));
    if main.as_ref().is_none_or(|path| !path.is_file()) {
        return Err(OfficialInstallTargetError::new(format!(
            "Official bundle {name}: built runtime is missing in {}; run pnpm install and pnpm run build in {}",
            directory.display(),
            root.display()
        )));
    }
    let patches =
        bundle_patch_paths(&directory, bundle.unwrap()).map_err(OfficialInstallTargetError::new)?;
    for patch in patches {
        if !patch.is_file() {
            return Err(OfficialInstallTargetError::new(format!(
                "Official bundle {name}: bundle patch {} is missing; restore the checkout",
                patch.display()
            )));
        }
    }
    Ok(InstallTarget {
        spec: format!("link:{}", directory.display()),
        version: version.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dsh-official-target-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn released_installation_uses_exact_registry_version() {
        let root = temp_root();
        let cli = root.join("apps/cli");
        fs::create_dir_all(&cli).unwrap();
        fs::write(
            cli.join("package.json"),
            serde_json::to_string(&json!({"name":"@deepseek-ai/dsh","dependencies":{"x":"1.0.0"}}))
                .unwrap(),
        )
        .unwrap();
        let target =
            official_bundle_install_target("pkg", &cli.join("package.json"), "1.2.3").unwrap();
        assert_eq!(target.spec, "pkg@1.2.3");
        let _ = fs::remove_dir_all(root);
    }
}
