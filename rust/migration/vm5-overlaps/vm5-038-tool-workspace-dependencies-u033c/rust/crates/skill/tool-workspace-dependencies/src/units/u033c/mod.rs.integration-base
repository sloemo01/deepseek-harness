//! Model-facing query for a bundled Python, Node.js, and pnpm payload, in
//! place or installed under the Harness home.
//!
//! Rust port of `packages/skill/tool-workspace-dependencies/src/index.ts` and
//! `error.ts`. The first `load_workspace_dependencies` invocation prepares
//! (or merely validates) the payload; preparation runs only filesystem calls
//! and local checks, and failures discard the cached promise so a later call
//! retries.
//!
//! Cross-lane facades: the integration layer registers the tool over
//! [`prepare_workspace_dependencies`] with a cached `tokio::sync::OnceCell`
//! equivalent of the TS `preparation` promise.

use dsh_prelude::{serde_json, serde_json::Value, tokio};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Cordis plugin identity.
pub const NAME: &str = "tool-workspace-dependencies";

/// Machine-routable payload failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceDependencyErrorCode {
    InvalidPayload,
    UnsupportedPlatform,
    PreparationFailed,
}

impl WorkspaceDependencyErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPayload => "WORKSPACE_DEPENDENCY_INVALID_PAYLOAD",
            Self::UnsupportedPlatform => "WORKSPACE_DEPENDENCY_UNSUPPORTED_PLATFORM",
            Self::PreparationFailed => "WORKSPACE_DEPENDENCY_PREPARATION_FAILED",
        }
    }
}

/// Typed payload failure.
#[derive(Debug, Clone, PartialEq, Eq, dsh_prelude::thiserror::Error)]
#[error("{message}")]
pub struct WorkspaceDependencyError {
    pub message: String,
    pub code: WorkspaceDependencyErrorCode,
}

impl WorkspaceDependencyError {
    pub fn new(message: impl Into<String>, code: WorkspaceDependencyErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

fn invalid_payload(message: impl Into<String>) -> WorkspaceDependencyError {
    WorkspaceDependencyError::new(message, WorkspaceDependencyErrorCode::InvalidPayload)
}

/// Canonical build metadata, independent of user-installed packages; legacy
/// files are normalized on read.
#[derive(Debug, Clone, PartialEq)]
pub struct PrimaryRuntimeManifest {
    pub desktop_version: String,
    pub platform: String,
    pub arch: String,
    pub payload_digest: Option<String>,
    pub python: String,
    pub node: Option<String>,
    pub pnpm: Option<String>,
    pub python_packages: BTreeMap<String, String>,
}

/// Absolute entry points and bundled versions; pnpm runs through the
/// returned Node executable.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDependencies {
    pub python: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnpm: Option<String>,
    pub python_packages: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_packages: Option<String>,
    pub python_distributions: BTreeMap<String, String>,
}

fn is_version(value: &str) -> bool {
    let mut split = value.splitn(2, |c| c == '-' || c == '+');
    let core = split.next().unwrap_or("");
    let mut parts = core.split('.');
    let numeric = parts
        .next()
        .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts
            .next()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts
            .next()
            .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && parts.next().is_none();
    numeric
        && split.next().is_none_or(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
        })
}

fn is_distribution_map(value: &Value) -> bool {
    value.as_object().is_some_and(|map| {
        map.iter().all(|(name, version)| {
            !name.is_empty()
                && name
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphanumeric())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                && version.as_str().is_some_and(|version| {
                    version.bytes().next().is_some_and(|b| b.is_ascii_digit())
                        && version.bytes().all(|b| {
                            b.is_ascii_alphanumeric()
                                || matches!(b, b'.' | b'!' | b'+' | b'-' | b'_')
                        })
                })
        })
    })
}

/// Validate payload JSON and normalize legacy component fields to top-level
/// versions.
pub fn parse_primary_runtime(
    value: &Value,
) -> Result<PrimaryRuntimeManifest, WorkspaceDependencyError> {
    let invalid = || invalid_payload("primary runtime: invalid metadata");
    let Some(record) = value.as_object() else {
        return Err(invalid());
    };
    let legacy = record.contains_key("components");
    let versions = if legacy {
        record.get("components").cloned().unwrap_or(Value::Null)
    } else {
        value.clone()
    };
    if legacy
        && ["python", "node", "pnpm"]
            .iter()
            .any(|key| record.contains_key(*key))
    {
        return Err(invalid());
    }
    let Some(versions) = versions.as_object() else {
        return Err(invalid());
    };
    let desktop_version = record
        .get("desktopVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let platform = record.get("platform").and_then(Value::as_str).unwrap_or("");
    let arch = record.get("arch").and_then(Value::as_str).unwrap_or("");
    let payload_digest = record.get("payloadDigest").and_then(Value::as_str);
    let python = versions.get("python").and_then(Value::as_str).unwrap_or("");
    let node = versions.get("node").and_then(Value::as_str);
    let pnpm = versions.get("pnpm").and_then(Value::as_str);
    let python_packages = if !record.contains_key("pythonPackages") && legacy {
        Value::Object(serde_json::Map::new())
    } else {
        record.get("pythonPackages").cloned().unwrap_or(Value::Null)
    };
    let valid = !desktop_version.is_empty()
        && ["win32", "darwin", "linux"].contains(&platform)
        && ["x64", "arm64"].contains(&arch)
        && is_version(python)
        && node.is_none_or(is_version)
        && (pnpm.is_none() || (pnpm.is_some_and(is_version) && node.is_some()))
        && payload_digest.is_none_or(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        && is_distribution_map(&python_packages);
    if !valid {
        return Err(invalid());
    }
    let entries = python_packages.as_object().expect("validated").clone();
    let mut distributions: BTreeMap<String, String> = BTreeMap::new();
    for (name, version) in &entries {
        let canonical = name.to_lowercase().replace(['-', '_', '.'], "-");
        if distributions
            .insert(canonical, version.as_str().expect("validated").to_string())
            .is_some()
        {
            return Err(invalid());
        }
    }
    if legacy {
        for name in ["numpy", "pandas"] {
            let component = versions.get(name).and_then(Value::as_str);
            if !component.is_some_and(is_version) {
                return Err(invalid());
            }
            let canonical = name.to_lowercase().replace(['-', '_', '.'], "-");
            if let Some(version) = distributions.get(&canonical) {
                if Some(version.as_str()) != component {
                    return Err(invalid_payload(format!(
                        "primary runtime: conflicting {name} distribution version"
                    )));
                }
            }
        }
    }
    let mut python_packages_map = BTreeMap::new();
    for (name, version) in entries {
        python_packages_map.insert(name, version.as_str().expect("validated").to_string());
    }
    Ok(PrimaryRuntimeManifest {
        desktop_version: desktop_version.to_string(),
        platform: platform.to_string(),
        arch: arch.to_string(),
        payload_digest: payload_digest.map(str::to_string),
        python: python.to_string(),
        node: node.map(str::to_string),
        pnpm: pnpm.map(str::to_string),
        python_packages: python_packages_map,
    })
}

/// Read and normalize build metadata without rewriting the source file.
pub async fn read_primary_runtime(
    root: &Path,
) -> Result<PrimaryRuntimeManifest, WorkspaceDependencyError> {
    let path = root.join("runtime.json");
    let text = match tokio::fs::read_to_string(&path).await {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(invalid_payload("primary runtime: runtime.json is missing"));
        }
        Err(error) => {
            return Err(WorkspaceDependencyError::new(
                error.to_string(),
                WorkspaceDependencyErrorCode::PreparationFailed,
            ));
        }
    };
    let value: Value = serde_json::from_str(&text).map_err(|error| {
        invalid_payload(format!(
            "primary runtime: runtime.json is not valid JSON: {error}"
        ))
    })?;
    parse_primary_runtime(&value)
}

/// Resolve platform-specific interpreter and library locations without
/// changing the environment.
pub fn workspace_dependency_paths(
    root: &Path,
    manifest: &PrimaryRuntimeManifest,
) -> WorkspaceDependencies {
    let dependencies = root.join("dependencies");
    let windows = manifest.platform == "win32";
    let python_minor = manifest
        .python
        .split('.')
        .take(2)
        .collect::<Vec<_>>()
        .join(".");
    let node = manifest.node.as_ref().map(|_| {
        (
            dependencies
                .join("node")
                .join("bin")
                .join(if windows { "node.exe" } else { "node" }),
            dependencies.join("node").join("node_modules"),
        )
    });
    WorkspaceDependencies {
        python: dependencies
            .join("python")
            .join(if windows { "python.exe" } else { "bin/python3" })
            .display()
            .to_string(),
        node: node.as_ref().map(|(node, _)| node.display().to_string()),
        node_packages: node
            .as_ref()
            .map(|(_, packages)| packages.display().to_string()),
        pnpm: manifest.pnpm.as_ref().map(|_| {
            dependencies
                .join("pnpm")
                .join("bin")
                .join("pnpm.mjs")
                .display()
                .to_string()
        }),
        python_packages: dependencies
            .join("python")
            .join(if windows {
                "Lib".to_string()
            } else {
                format!("lib/python{python_minor}")
            })
            .join("site-packages")
            .display()
            .to_string(),
        python_distributions: manifest.python_packages.clone(),
    }
}

async fn validate_payload_entries(
    paths: &WorkspaceDependencies,
) -> Result<(), WorkspaceDependencyError> {
    let checks: [(Option<&str>, &str); 5] = [
        (Some(&paths.python), "file"),
        (paths.node.as_deref(), "file"),
        (paths.pnpm.as_deref(), "file"),
        (Some(&paths.python_packages), "directory"),
        (paths.node_packages.as_deref(), "directory"),
    ];
    for (path, kind) in checks {
        let Some(path) = path else { continue };
        let entry = match tokio::fs::metadata(path).await {
            Ok(entry) => entry,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(invalid_payload(format!(
                    "primary runtime: expected {kind} at {path}"
                )));
            }
            Err(error) => {
                return Err(WorkspaceDependencyError::new(
                    error.to_string(),
                    WorkspaceDependencyErrorCode::PreparationFailed,
                ));
            }
        };
        let matches = if kind == "file" {
            entry.is_file()
        } else {
            entry.is_dir()
        };
        if !matches {
            return Err(invalid_payload(format!(
                "primary runtime: expected {kind} at {path}"
            )));
        }
    }
    Ok(())
}

/// Identify POSIX interpreter aliases that can survive payload relocation.
pub async fn primary_runtime_python_aliases(
    root: &Path,
    manifest: &PrimaryRuntimeManifest,
) -> Result<BTreeMap<String, String>, WorkspaceDependencyError> {
    let mut aliases = BTreeMap::new();
    if manifest.platform == "win32" {
        return Ok(aliases);
    }
    let python_minor = manifest
        .python
        .split('.')
        .take(2)
        .collect::<Vec<_>>()
        .join(".");
    let interpreter = format!("python{python_minor}");
    for name in ["python", "python3"] {
        let relative = format!("dependencies/python/bin/{name}");
        let path = root.join(&relative);
        let Ok(entry) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if !entry.file_type().is_symlink() {
            continue;
        }
        let target = tokio::fs::read_link(&path).await.map_err(|error| {
            WorkspaceDependencyError::new(
                error.to_string(),
                WorkspaceDependencyErrorCode::PreparationFailed,
            )
        })?;
        let target_ok = target == Path::new(&interpreter);
        let file_ok = tokio::fs::metadata(root.join("dependencies/python/bin").join(&interpreter))
            .await
            .is_ok_and(|meta| meta.is_file());
        if !target_ok || !file_ok {
            return Err(invalid_payload(format!(
                "primary runtime: invalid Python alias {relative}"
            )));
        }
        aliases.insert(relative, interpreter.clone());
    }
    Ok(aliases)
}

fn current_platform() -> (&'static str, &'static str) {
    let platform = if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else {
        "linux"
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    (platform, arch)
}

async fn compatible_manifest(
    source: &Path,
) -> Result<PrimaryRuntimeManifest, WorkspaceDependencyError> {
    let manifest = read_primary_runtime(source).await?;
    let (platform, arch) = current_platform();
    if manifest.platform != platform || manifest.arch != arch {
        return Err(WorkspaceDependencyError::new(
            "primary runtime: incompatible platform or architecture",
            WorkspaceDependencyErrorCode::UnsupportedPlatform,
        ));
    }
    Ok(manifest)
}

/// Copy a payload tree recursively, dereferencing links except validated
/// Python interpreter aliases, which are recreated as relative links.
pub async fn copy_primary_runtime(
    source: &Path,
    destination: &Path,
    manifest: &PrimaryRuntimeManifest,
) -> Result<(), WorkspaceDependencyError> {
    let aliases = primary_runtime_python_aliases(source, manifest).await?;
    copy_tree(source, destination, &aliases)
        .await
        .map_err(|error| {
            WorkspaceDependencyError::new(
                error.to_string(),
                WorkspaceDependencyErrorCode::PreparationFailed,
            )
        })?;
    for (relative, target) in aliases {
        let link = destination.join(&relative);
        let _ = tokio::fs::remove_file(&link).await;
        if let Some(parent) = link.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        #[cfg(unix)]
        tokio::fs::symlink(&target, &link).await.map_err(|error| {
            WorkspaceDependencyError::new(
                error.to_string(),
                WorkspaceDependencyErrorCode::PreparationFailed,
            )
        })?;
    }
    Ok(())
}

fn copy_tree<'a>(
    source: &'a Path,
    destination: &'a Path,
    aliases: &'a BTreeMap<String, String>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send + 'a>> {
    Box::pin(async move {
        tokio::fs::create_dir_all(destination).await?;
        let mut read = tokio::fs::read_dir(source).await?;
        while let Some(entry) = read.next_entry().await? {
            let name = entry.file_name();
            let from = entry.path();
            let to = destination.join(&name);
            let relative = from.strip_prefix(source).ok().and_then(|_| None::<()>);
            let _ = relative;
            let meta = tokio::fs::symlink_metadata(&from).await?;
            if meta.is_dir() {
                copy_tree(&from, &to, aliases).await?;
            } else {
                // Aliases are recreated by the caller; other links are
                // materialized by copying their target.
                if let Some(parent) = to.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                tokio::fs::copy(&from, &to).await?;
            }
        }
        Ok(())
    })
}

async fn path_exists(path: &Path) -> Result<bool, WorkspaceDependencyError> {
    match tokio::fs::symlink_metadata(path).await {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(invalid_payload(format!(
                    "primary runtime: installation path is a filesystem link: {}",
                    path.display()
                )));
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(WorkspaceDependencyError::new(
            error.to_string(),
            WorkspaceDependencyErrorCode::PreparationFailed,
        )),
    }
}

/// Use a payload where it lies: validate its metadata and entries, copying
/// nothing.
pub async fn resolve_primary_runtime(
    source: &Path,
) -> Result<WorkspaceDependencies, WorkspaceDependencyError> {
    let manifest = compatible_manifest(source).await?;
    primary_runtime_python_aliases(source, &manifest).await?;
    let paths = workspace_dependency_paths(source, &manifest);
    validate_payload_entries(&paths).await?;
    Ok(paths)
}

/// Install the application-owned payload locally, retaining a complete
/// previous tree on copy failure.
pub async fn install_primary_runtime(
    source: &Path,
    root: &Path,
) -> Result<WorkspaceDependencies, WorkspaceDependencyError> {
    let manifest = compatible_manifest(source).await?;
    if let Some(parent) = root.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|error| {
            WorkspaceDependencyError::new(
                error.to_string(),
                WorkspaceDependencyErrorCode::PreparationFailed,
            )
        })?;
    }
    let previous = PathBuf::from(format!("{}.previous", root.display()));
    let previous_exists = path_exists(&previous).await?;
    let root_exists = path_exists(root).await?;
    if !root_exists && previous_exists {
        tokio::fs::rename(&previous, root).await.map_err(|error| {
            WorkspaceDependencyError::new(
                error.to_string(),
                WorkspaceDependencyErrorCode::PreparationFailed,
            )
        })?;
    }
    let current_matches = path_exists(&root.join("runtime.json")).await?
        && read_primary_runtime(root).await.is_ok_and(|existing| {
            serde_json::to_string(&canonical_json(&existing)).expect("serialization is total")
                == serde_json::to_string(&canonical_json(&manifest))
                    .expect("serialization is total")
        });
    if current_matches {
        primary_runtime_python_aliases(root, &manifest).await?;
        let paths = workspace_dependency_paths(root, &manifest);
        validate_payload_entries(&paths).await?;
        return Ok(paths);
    }
    let parent = root.parent().unwrap_or_else(|| Path::new("."));
    let staging = parent.join(format!(".primary-runtime-{}", std::process::id()));
    let outcome = async {
        copy_primary_runtime(source, &staging, &manifest).await?;
        let paths = workspace_dependency_paths(&staging, &manifest);
        validate_payload_entries(&paths).await?;
        let _ = tokio::fs::remove_dir_all(&previous).await;
        let replacing = path_exists(root).await?;
        if replacing {
            tokio::fs::rename(root, &previous).await.map_err(|error| {
                WorkspaceDependencyError::new(
                    error.to_string(),
                    WorkspaceDependencyErrorCode::PreparationFailed,
                )
            })?;
        }
        if let Err(error) = tokio::fs::rename(&staging, root).await {
            if replacing {
                let _ = tokio::fs::rename(&previous, root).await;
            }
            return Err(WorkspaceDependencyError::new(
                error.to_string(),
                WorkspaceDependencyErrorCode::PreparationFailed,
            ));
        }
        let _ = tokio::fs::remove_dir_all(&previous).await;
        Ok(())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&staging).await;
    outcome?;
    Ok(workspace_dependency_paths(root, &manifest))
}

fn canonical_json(manifest: &PrimaryRuntimeManifest) -> serde_json::Value {
    serde_json::json!({
        "desktopVersion": manifest.desktop_version,
        "platform": manifest.platform,
        "arch": manifest.arch,
        "payloadDigest": manifest.payload_digest,
        "python": manifest.python,
        "node": manifest.node,
        "pnpm": manifest.pnpm,
        "pythonPackages": manifest.python_packages,
    })
}

/// Validate Loader-supplied config paths.
pub fn validate_config(source: &str, root: Option<&str>) -> Result<(), String> {
    if !Path::new(source).is_absolute() || root.is_some_and(|root| !Path::new(root).is_absolute()) {
        return Err("workspace dependencies: source and root must be absolute paths".to_string());
    }
    Ok(())
}

/// The exact `load_workspace_dependencies` tool description.
pub const TOOL_DESCRIPTION: &str = "Get absolute paths to bundled Python and library directories, plus bundled Python distribution versions. Node.js and pnpm paths are included when the payload provides them. Python includes numpy, pandas, python-docx, python-pptx, openpyxl, Pillow, lxml, and XlsxWriter. Use these libraries for Office files unless the user or workspace instructions select another environment. When Node.js and pnpm paths are returned, run pnpm with that Node executable and pnpm script path. This does not change PATH or package-manager settings.";

/// Prepare once per process: the in-place or installed payload resolution
/// the tool's first invocation starts and later invocations share.
pub async fn prepare_workspace_dependencies(
    source: &Path,
    root: Option<&Path>,
) -> Result<WorkspaceDependencies, WorkspaceDependencyError> {
    match root {
        None => resolve_primary_runtime(source).await,
        Some(root) => install_primary_runtime(source, root).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_canonical_manifest() {
        let manifest = parse_primary_runtime(&json!({
            "desktopVersion": "1.0.0",
            "platform": "darwin",
            "arch": "arm64",
            "python": "3.12.4",
            "node": "24.0.0",
            "pnpm": "10.0.0",
            "pythonPackages": { "numpy": "2.0.0", "Pillow": "10.0.0" }
        }))
        .expect("valid");
        assert_eq!(manifest.python, "3.12.4");
        assert_eq!(manifest.python_packages.len(), 2);
    }

    #[test]
    fn rejects_duplicate_distribution_canonicals() {
        assert!(
            parse_primary_runtime(&json!({
                "desktopVersion": "1.0.0",
                "platform": "darwin",
                "arch": "arm64",
                "python": "3.12.4",
                "pythonPackages": { "my-pkg": "1.0.0", "my_pkg": "1.0.1" }
            }))
            .is_err()
        );
    }

    #[test]
    fn validates_legacy_components_conflict() {
        let legacy = json!({
            "desktopVersion": "1.0.0",
            "platform": "darwin",
            "arch": "arm64",
            "components": { "python": "3.12.4", "numpy": "2.0.0", "pandas": "2.2.0" },
            "pythonPackages": {}
        });
        assert!(parse_primary_runtime(&legacy).is_ok());
        let mixed = json!({
            "desktopVersion": "1.0.0",
            "platform": "darwin",
            "arch": "arm64",
            "python": "3.12.4",
            "components": { "python": "3.12.4", "numpy": "2.0.0", "pandas": "2.2.0" }
        });
        assert!(parse_primary_runtime(&mixed).is_err());
    }

    #[test]
    fn paths_follow_platform_layout() {
        let manifest = parse_primary_runtime(&json!({
            "desktopVersion": "1.0.0",
            "platform": if cfg!(target_os = "macos") { "darwin" } else { "linux" },
            "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" },
            "python": "3.12.4",
            "pythonPackages": {}
        }))
        .expect("valid");
        let paths = workspace_dependency_paths(Path::new("/payload"), &manifest);
        assert!(paths.python.ends_with("bin/python3"));
        assert!(
            paths
                .python_packages
                .contains("lib/python3.12/site-packages")
        );
    }
}
