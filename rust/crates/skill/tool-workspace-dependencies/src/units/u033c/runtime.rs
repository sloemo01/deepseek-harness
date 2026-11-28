//! Payload metadata validation, path resolution, copying, and the
//! installation state machine from `index.ts`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::fs;

use crate::units::u033c::error::{
    PreparationFailure, WorkspaceDependencyError, WorkspaceDependencyErrorCode, invalid_payload,
    invalid_payload_io,
};

fn is_ascii_digit(byte: u8) -> bool {
    byte.is_ascii_digit()
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Exact equivalent of the TypeScript `/^\d+\.\d+\.\d+(?:[-+][\w.-]+)?$/u`.
fn version_pattern_matches(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut position = 0;
    let digits = |position: &mut usize| {
        let start = *position;
        while *position < bytes.len() && is_ascii_digit(bytes[*position]) {
            *position += 1;
        }
        *position > start
    };
    if !digits(&mut position) {
        return false;
    }
    if bytes.get(position) != Some(&b'.') {
        return false;
    }
    position += 1;
    if !digits(&mut position) {
        return false;
    }
    if bytes.get(position) != Some(&b'.') {
        return false;
    }
    position += 1;
    if !digits(&mut position) {
        return false;
    }
    if position == bytes.len() {
        return true;
    }
    if !matches!(bytes[position], b'-' | b'+') {
        return false;
    }
    position += 1;
    let suffix_start = position;
    while position < bytes.len()
        && (is_word_byte(bytes[position]) || matches!(bytes[position], b'.' | b'-'))
    {
        position += 1;
    }
    position == bytes.len() && position > suffix_start
}

/// Exact equivalent of `/^[a-f0-9]{64}$/u`.
fn digest_pattern_matches(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Exact equivalent of `/^[A-Za-z0-9][A-Za-z0-9._-]*$/u`.
fn distribution_name_matches(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Exact equivalent of `/^\d[\w.!+-]*$/u`.
fn distribution_version_matches(text: &str) -> bool {
    let bytes = text.as_bytes();
    !bytes.is_empty()
        && is_ascii_digit(bytes[0])
        && bytes[1..]
            .iter()
            .all(|byte| is_word_byte(*byte) || matches!(byte, b'.' | b'!' | b'+' | b'-'))
}

/// Exact equivalent of `name.toLowerCase().replace(/[-_.]+/gu, '-')`.
fn normalize_distribution_name(name: &str) -> String {
    let lowercase = name.to_lowercase();
    let mut normalized = String::with_capacity(lowercase.len());
    let mut in_run = false;
    for character in lowercase.chars() {
        if matches!(character, '-' | '_' | '.') {
            if !in_run {
                normalized.push('-');
                in_run = true;
            }
        } else {
            normalized.push(character);
            in_run = false;
        }
    }
    normalized
}

const PLATFORMS: [&str; 3] = ["win32", "darwin", "linux"];
const ARCHES: [&str; 2] = ["x64", "arm64"];

/// Canonical build metadata, independent of user-installed packages; legacy
/// files are normalized on read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct PrimaryRuntimeManifest {
    /// Desktop build version carrying the payload.
    #[serde(rename = "desktopVersion")]
    pub desktop_version: String,
    /// Payload target platform (`win32`, `darwin`, or `linux`).
    pub platform: String,
    /// Payload target architecture (`x64` or `arm64`).
    pub arch: String,
    /// Locked payload identity; absent only in installations made before
    /// payload hashing.
    #[serde(rename = "payloadDigest", skip_serializing_if = "Option::is_none")]
    pub payload_digest: Option<String>,
    /// Bundled Python interpreter version.
    pub python: String,
    /// Absent when the payload ships no Node.js.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Bundled pnpm version; requires a bundled Node.js executable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnpm: Option<String>,
    /// All recorded Python distribution versions; empty for legacy files
    /// without a distribution map.
    #[serde(rename = "pythonPackages")]
    pub python_packages: BTreeMap<String, String>,
}

/// Absolute entry points and bundled versions; pnpm runs through the returned
/// Node executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkspaceDependencies {
    /// Absolute Python interpreter path.
    pub python: String,
    /// Absolute Node.js executable path; absent when the payload ships none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Absolute pnpm script path; absent when the payload ships no pnpm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnpm: Option<String>,
    /// Absolute Python `site-packages` directory.
    #[serde(rename = "pythonPackages")]
    pub python_packages: String,
    /// Absolute Node.js `node_modules` directory; absent without Node.js.
    #[serde(rename = "nodePackages", skip_serializing_if = "Option::is_none")]
    pub node_packages: Option<String>,
    /// Locked distribution versions; excludes packages users add to the
    /// installed environment.
    #[serde(rename = "pythonDistributions")]
    pub python_distributions: BTreeMap<String, String>,
}

fn is_version(value: &Value) -> bool {
    value.as_str().is_some_and(version_pattern_matches)
}

fn is_distribution_map(value: &Value) -> bool {
    match value.as_object() {
        None => false,
        Some(map) => map.iter().all(|(name, version)| {
            distribution_name_matches(name)
                && version.as_str().is_some_and(distribution_version_matches)
        }),
    }
}

fn invalid_metadata() -> PreparationFailure {
    invalid_payload("primary runtime: invalid metadata", None).into()
}

/// Validate payload JSON and normalize legacy component fields to top-level
/// versions.
///
/// Returns canonical metadata with one Python distribution map and no
/// components field, or `WORKSPACE_DEPENDENCY_INVALID_PAYLOAD` for malformed
/// or mixed formats, duplicate distribution names, or inconsistent legacy
/// metadata.
pub fn parse_primary_runtime(value: &Value) -> Result<PrimaryRuntimeManifest, PreparationFailure> {
    if !value.is_object() {
        return Err(invalid_metadata());
    }
    let legacy = value.get("components").is_some();
    let versions = if legacy { &value["components"] } else { value };
    if !versions.is_object()
        || (legacy
            && ["python", "node", "pnpm"]
                .iter()
                .any(|key| value.get(*key).is_some()))
    {
        return Err(invalid_metadata());
    }
    let object = value.as_object().unwrap();
    let version_object = versions.as_object().unwrap();
    let python_packages_value = match object.get("pythonPackages") {
        None if legacy => None,
        present => present,
    };
    let python = version_object.get("python");
    let node = version_object.get("node");
    let pnpm = version_object.get("pnpm");
    let desktop_version = object.get("desktopVersion");
    let platform = object.get("platform");
    let arch = object.get("arch");
    let payload_digest = object.get("payloadDigest");

    let desktop_version_valid = desktop_version
        .and_then(Value::as_str)
        .is_some_and(|text| !text.is_empty());
    let platform_valid = platform
        .and_then(Value::as_str)
        .is_some_and(|text| PLATFORMS.contains(&text));
    let arch_valid = arch
        .and_then(Value::as_str)
        .is_some_and(|text| ARCHES.contains(&text));
    let python_valid = python.is_some_and(is_version);
    let node_valid = node.is_none_or(is_version);
    let pnpm_valid = pnpm.is_none_or(|value| is_version(value) && node.is_some());
    let digest_valid =
        payload_digest.is_none_or(|value| value.as_str().is_some_and(digest_pattern_matches));
    let packages_valid = match python_packages_value {
        Some(map) => is_distribution_map(map),
        None => legacy,
    };
    if !desktop_version_valid
        || !platform_valid
        || !arch_valid
        || !python_valid
        || !node_valid
        || !pnpm_valid
        || !digest_valid
        || !packages_valid
    {
        return Err(invalid_metadata());
    }

    let mut entries: Vec<(String, String)> = match python_packages_value {
        Some(Value::Object(map)) => map
            .iter()
            .map(|(name, version)| (name.clone(), version.as_str().unwrap().to_string()))
            .collect(),
        _ => Vec::new(),
    };
    let mut distributions = BTreeSet::new();
    for (name, _) in &entries {
        let normalized = normalize_distribution_name(name);
        if !distributions.insert(normalized) {
            return Err(invalid_metadata());
        }
    }
    if distributions.len() != entries.len() {
        return Err(invalid_metadata());
    }

    // Only the old on-disk format duplicates these versions. New manifests use
    // the distribution map alone.
    if legacy {
        for name in ["numpy", "pandas"] {
            let legacy_version = version_object.get(name);
            if !legacy_version.is_some_and(is_version) {
                return Err(invalid_metadata());
            }
            let legacy_text = legacy_version.unwrap().as_str().unwrap();
            if let Some((_, distribution_version)) = entries
                .iter()
                .find(|(entry, _)| normalize_distribution_name(entry) == name)
                && distribution_version != legacy_text
            {
                return Err(PreparationFailure::Dependency(invalid_payload(
                    format!("primary runtime: conflicting {name} distribution version"),
                    None,
                )));
            }
        }
    }

    let mut python_packages = BTreeMap::new();
    for (name, version) in entries.drain(..) {
        python_packages.insert(name, version);
    }

    Ok(PrimaryRuntimeManifest {
        desktop_version: desktop_version.unwrap().as_str().unwrap().to_string(),
        platform: platform.unwrap().as_str().unwrap().to_string(),
        arch: arch.unwrap().as_str().unwrap().to_string(),
        payload_digest: payload_digest.and_then(Value::as_str).map(str::to_string),
        python: python.unwrap().as_str().unwrap().to_string(),
        node: node.and_then(Value::as_str).map(str::to_string),
        pnpm: pnpm.and_then(Value::as_str).map(str::to_string),
        python_packages,
    })
}

/// Read and normalize build metadata without rewriting the source file.
///
/// Returns validated top-level versions and target identifiers, including for
/// legacy components manifests. Missing or invalid `runtime.json` produces
/// `WORKSPACE_DEPENDENCY_INVALID_PAYLOAD`; other read failures, such as
/// `EACCES`, propagate unchanged.
pub async fn read_primary_runtime(
    root: impl AsRef<Path>,
) -> Result<PrimaryRuntimeManifest, PreparationFailure> {
    let path = root.as_ref().join("runtime.json");
    let text = match fs::read_to_string(&path).await {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(PreparationFailure::Dependency(invalid_payload_io(
                "primary runtime: runtime.json is missing",
                &error,
            )));
        }
        Err(error) => return Err(PreparationFailure::Io(error)),
    };
    let value: Value = match dsh_prelude::serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            return Err(PreparationFailure::Dependency(
                WorkspaceDependencyError::new(
                    format!("primary runtime: runtime.json is not valid JSON: {error}"),
                    WorkspaceDependencyErrorCode::InvalidPayload,
                    Some(error.to_string()),
                    None,
                ),
            ));
        }
    };
    parse_primary_runtime(&value)
}

fn python_major_minor(python: &str) -> String {
    let mut parts = python.split('.');
    let major = parts.next().unwrap_or("");
    let minor = parts.next().unwrap_or("");
    format!("{major}.{minor}")
}

/// Identify POSIX interpreter aliases that can survive payload relocation.
///
/// Returns relative alias paths mapped to their sibling interpreter filename;
/// regular command files are omitted. An interpreter alias that does not
/// point directly to the versioned regular file produces
/// `WORKSPACE_DEPENDENCY_INVALID_PAYLOAD`.
pub async fn primary_runtime_python_aliases(
    root: impl AsRef<Path>,
    manifest: &PrimaryRuntimeManifest,
) -> Result<BTreeMap<String, String>, PreparationFailure> {
    let root = root.as_ref();
    let mut aliases = BTreeMap::new();
    if manifest.platform == "win32" {
        return Ok(aliases);
    }
    let interpreter = format!("python{}", python_major_minor(&manifest.python));
    for name in ["python", "python3"] {
        let relative = format!("dependencies/python/bin/{name}");
        let path = root.join(&relative);
        let entry = match fs::symlink_metadata(&path).await {
            Ok(entry) => entry,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(PreparationFailure::Io(error)),
        };
        if !entry.file_type().is_symlink() {
            continue;
        }
        let target = fs::read_link(&path).await.map_err(PreparationFailure::Io)?;
        if target != Path::new(&interpreter) {
            return Err(PreparationFailure::Dependency(invalid_payload(
                format!("primary runtime: invalid Python alias {relative}"),
                None,
            )));
        }
        // A missing interpreter propagates the raw filesystem error, matching
        // the TypeScript `lstat` rethrow.
        let interpreter_path = root.join("dependencies/python/bin").join(&interpreter);
        let interpreter_entry = fs::symlink_metadata(&interpreter_path)
            .await
            .map_err(PreparationFailure::Io)?;
        if !interpreter_entry.is_file() {
            return Err(PreparationFailure::Dependency(invalid_payload(
                format!("primary runtime: invalid Python alias {relative}"),
                None,
            )));
        }
        aliases.insert(relative, interpreter.clone());
    }
    Ok(aliases)
}

/// Recursively copy `source` into `destination`, materializing filesystem
/// links (`dereference: true` in the TypeScript `cp`) and skipping excluded
/// paths.
fn copy_tree<'a>(
    source: &'a Path,
    destination: &'a Path,
    excluded: &'a BTreeSet<PathBuf>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send + 'a>> {
    Box::pin(async move {
        if excluded.contains(source) {
            return Ok(());
        }
        // `dereference: true`: follow links and copy what they point at.
        let metadata = fs::metadata(source).await?;
        if metadata.is_dir() {
            fs::create_dir_all(destination).await?;
            let mut entries = fs::read_dir(source).await?;
            while let Some(entry) = entries.next_entry().await? {
                let child_source = entry.path();
                let child_destination = destination.join(entry.file_name());
                copy_tree(&child_source, &child_destination, excluded).await?;
            }
        } else if metadata.is_file() {
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).await?;
            }
            fs::copy(source, destination).await?;
        }
        Ok(())
    })
}

/// Copy a payload, retaining only validated Python interpreter aliases as
/// relative links.
///
/// All other links are materialized. `destination` is an empty destination
/// owned by the caller. Resolves after every copied file and interpreter
/// alias is available independently of the source.
pub async fn copy_primary_runtime(
    source: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    manifest: &PrimaryRuntimeManifest,
) -> Result<(), PreparationFailure> {
    let source = source.as_ref();
    let destination = destination.as_ref();
    let aliases = primary_runtime_python_aliases(source, manifest).await?;
    let excluded: BTreeSet<PathBuf> = aliases.keys().map(|path| source.join(path)).collect();
    copy_tree(source, destination, &excluded).await?;
    for (path, target) in &aliases {
        let link = destination.join(path);
        if let Some(parent) = link.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(PreparationFailure::Io)?;
        }
        #[cfg(unix)]
        fs::symlink(target, &link)
            .await
            .map_err(PreparationFailure::Io)?;
        #[cfg(windows)]
        fs::symlink_file(target, &link)
            .await
            .map_err(PreparationFailure::Io)?;
    }
    Ok(())
}

/// Resolve platform-specific interpreter and library locations without
/// changing the environment.
///
/// `root` is an absolute payload or installation directory. Returns absolute
/// paths for explicit script execution and recorded bundled Python versions.
pub fn workspace_dependency_paths(
    root: impl AsRef<Path>,
    manifest: &PrimaryRuntimeManifest,
) -> WorkspaceDependencies {
    let dependencies = root.as_ref().join("dependencies");
    let windows = manifest.platform == "win32";
    let node = manifest.node.as_ref().map(|_| {
        (
            dependencies
                .join("node")
                .join("bin")
                .join(if windows { "node.exe" } else { "node" })
                .to_string_lossy()
                .into_owned(),
            dependencies
                .join("node")
                .join("node_modules")
                .to_string_lossy()
                .into_owned(),
        )
    });
    let pnpm = manifest.pnpm.as_ref().map(|_| {
        dependencies
            .join("pnpm")
            .join("bin")
            .join("pnpm.mjs")
            .to_string_lossy()
            .into_owned()
    });
    let python = if windows {
        dependencies.join("python").join("python.exe")
    } else {
        dependencies.join("python").join("bin").join("python3")
    };
    let python_packages = if windows {
        dependencies
            .join("python")
            .join("Lib")
            .join("site-packages")
    } else {
        dependencies
            .join("python")
            .join("lib")
            .join(format!("python{}", python_major_minor(&manifest.python)))
            .join("site-packages")
    };
    WorkspaceDependencies {
        python: python.to_string_lossy().into_owned(),
        node: node.as_ref().map(|(node, _)| node.clone()),
        pnpm,
        python_packages: python_packages.to_string_lossy().into_owned(),
        node_packages: node.map(|(_, packages)| packages),
        python_distributions: manifest.python_packages.clone(),
    }
}

async fn validate_payload_entries(paths: &WorkspaceDependencies) -> Result<(), PreparationFailure> {
    let entries: [(Option<&str>, &str); 5] = [
        (Some(paths.python.as_str()), "file"),
        (paths.node.as_deref(), "file"),
        (paths.pnpm.as_deref(), "file"),
        (Some(paths.python_packages.as_str()), "directory"),
        (paths.node_packages.as_deref(), "directory"),
    ];
    for (path, kind) in entries {
        let Some(path) = path else { continue };
        let entry = match fs::metadata(path).await {
            Ok(entry) => entry,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(PreparationFailure::Dependency(invalid_payload_io(
                    format!("primary runtime: expected {kind} at {path}"),
                    &error,
                )));
            }
            Err(error) => return Err(PreparationFailure::Io(error)),
        };
        let valid = if kind == "file" {
            entry.is_file()
        } else {
            entry.is_dir()
        };
        if !valid {
            return Err(PreparationFailure::Dependency(invalid_payload(
                format!("primary runtime: expected {kind} at {path}"),
                None,
            )));
        }
    }
    Ok(())
}

async fn installation_exists(path: &Path) -> Result<bool, PreparationFailure> {
    match fs::symlink_metadata(path).await {
        Ok(entry) => {
            if entry.file_type().is_symlink() {
                return Err(PreparationFailure::Io(std::io::Error::other(format!(
                    "primary runtime: installation path is a filesystem link: {}",
                    path.display()
                ))));
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(PreparationFailure::Io(error)),
    }
}

async fn compatible_manifest(
    source: impl AsRef<Path>,
) -> Result<PrimaryRuntimeManifest, PreparationFailure> {
    let manifest = read_primary_runtime(source).await?;
    let host_platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let host_arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    if manifest.platform != host_platform || manifest.arch != host_arch {
        return Err(PreparationFailure::Dependency(
            WorkspaceDependencyError::new(
                "primary runtime: incompatible platform or architecture",
                WorkspaceDependencyErrorCode::UnsupportedPlatform,
                None,
                None,
            ),
        ));
    }
    Ok(manifest)
}

/// Use a payload where it lies: validate its metadata and entries, copying
/// nothing. Returns paths into the payload itself.
pub async fn resolve_primary_runtime(
    source: impl AsRef<Path>,
) -> Result<WorkspaceDependencies, PreparationFailure> {
    let source = source.as_ref();
    let manifest = compatible_manifest(source).await?;
    primary_runtime_python_aliases(source, &manifest).await?;
    let paths = workspace_dependency_paths(source, &manifest);
    validate_payload_entries(&paths).await?;
    Ok(paths)
}

/// Mirror of Node `rm(path, { recursive: true, force: true })`: removes
/// files, links, and trees; `ENOENT` is ignored while other failures
/// propagate.
async fn remove_force(path: &Path) -> std::io::Result<()> {
    let metadata = match fs::symlink_metadata(path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        fs::remove_dir_all(path).await
    } else {
        fs::remove_file(path).await
    }
}

/// Create a unique staging directory beside `root`, mirroring
/// `mkdtemp(join(dirname(root), '.primary-runtime-'))`.
async fn make_staging_dir(parent: &Path) -> std::io::Result<PathBuf> {
    for _ in 0..32 {
        let candidate = parent.join(format!(
            ".primary-runtime-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        match fs::create_dir(&candidate).await {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::other(
        "primary runtime: unable to allocate a staging directory",
    ))
}

/// Install the application-owned payload locally, retaining a complete
/// previous tree on copy failure.
///
/// Returns paths into the installed payload; no PATH or package-manager
/// configuration is changed.
pub async fn install_primary_runtime(
    source: impl AsRef<Path>,
    root: impl AsRef<Path>,
) -> Result<WorkspaceDependencies, PreparationFailure> {
    let source = source.as_ref();
    let root = root.as_ref();
    let manifest = compatible_manifest(source).await?;
    let parent = root.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .await
        .map_err(PreparationFailure::Io)?;
    let previous = PathBuf::from(format!("{}.previous", root.display()));
    let previous_exists = installation_exists(&previous).await?;
    let root_exists = installation_exists(root).await?;
    if !root_exists && previous_exists {
        fs::rename(&previous, root)
            .await
            .map_err(PreparationFailure::Io)?;
    }
    if installation_exists(&root.join("runtime.json")).await? {
        // An existing but malformed installation propagates its read failure,
        // matching the TypeScript `JSON.stringify(await readPrimaryRuntime(root))`
        // comparison inside the reuse check.
        let installed = read_primary_runtime(root).await?;
        if installed == manifest {
            primary_runtime_python_aliases(root, &manifest).await?;
            let paths = workspace_dependency_paths(root, &manifest);
            validate_payload_entries(&paths).await?;
            return Ok(paths);
        }
    }
    let staging = make_staging_dir(parent)
        .await
        .map_err(PreparationFailure::Io)?;
    let result: Result<(), PreparationFailure> = async {
        copy_primary_runtime(source, &staging, &manifest).await?;
        let paths = workspace_dependency_paths(&staging, &manifest);
        validate_payload_entries(&paths).await?;
        remove_force(&previous)
            .await
            .map_err(PreparationFailure::Io)?;
        let replacing = installation_exists(root).await?;
        if replacing {
            fs::rename(root, &previous)
                .await
                .map_err(PreparationFailure::Io)?;
        }
        if let Err(error) = fs::rename(&staging, root).await {
            if replacing {
                let _ = fs::rename(&previous, root).await;
            }
            return Err(PreparationFailure::Io(error));
        }
        remove_force(&previous)
            .await
            .map_err(PreparationFailure::Io)?;
        Ok(())
    }
    .await;
    // `finally` semantics: a cleanup failure supersedes even a failure in the
    // installation body, exactly as the TypeScript `finally` block does.
    remove_force(&staging)
        .await
        .map_err(PreparationFailure::Io)?;
    result?;
    Ok(workspace_dependency_paths(root, &manifest))
}
