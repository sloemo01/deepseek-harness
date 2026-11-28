//! Relocatable, integrity-recorded production packages carried by one Desktop release.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dsh_host::control::DESKTOP_HOST_PROTOCOL_VERSION;
use dsh_prelude::anyhow::{Context as _, bail, ensure};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value, json};
use dsh_prelude::{futures, tokio::fs};
use sha2::{Digest, Sha256};

/// Descriptor at the root of the immutable Desktop resource tree.
pub const DESKTOP_RUNTIME_FILE: &str = "desktop-runtime.json";
/// Private package installed beside dsh to boot the Desktop Host process.
pub const DESKTOP_HOST_PACKAGE: &str = "@deepseek-ai/dsh-desktop-host";
const DSH_PACKAGE: &str = "@deepseek-ai/dsh";

/// Release facts embedded in the bundled runtime descriptor.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopRelease {
    pub schema_version: u64,
    pub version: String,
    pub host_protocol_version: u64,
    pub node_version: String,
    pub pnpm_version: String,
}

/// Host-owned package available to external plugins through a directory link.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopSharedPackage {
    pub name: String,
    pub version: String,
    pub path: String,
}

/// Final bytes and executable permissions of a runtime file.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRuntimeFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub executable: bool,
}

/// One signed application's production dependency tree.
///
/// `files` deliberately retains JSON values after startup reads. The TypeScript
/// oracle checks shared records and release compatibility at package time but
/// intentionally leaves file rows unvalidated on the startup path; retaining
/// rows preserves that externally visible behavior exactly. Build sealing and
/// verification construct rows through [`DesktopRuntimeFile`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct DesktopRuntimeDescriptor {
    pub schema_version: u64,
    pub release: DesktopRelease,
    pub platform: String,
    pub arch: String,
    pub shared_packages: Vec<DesktopSharedPackage>,
    pub files: Vec<Value>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeTarget {
    pub platform: String,
    pub arch: String,
}

impl RuntimeTarget {
    pub fn current() -> Self {
        Self {
            platform: match std::env::consts::OS {
                "macos" => "darwin",
                "windows" => "win32",
                other => other,
            }
            .to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
        }
    }
}

fn is_record(value: &Value) -> bool {
    value.is_object()
}

fn valid_semver(value: &str) -> bool {
    let stripped = value.strip_prefix('v').unwrap_or(value);
    semver::Version::parse(stripped).is_ok()
}

fn valid_package_name(name: &str) -> bool {
    fn segment(value: &str) -> bool {
        !value.is_empty()
            && value
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            && value.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'.' | b'_' | b'~' | b'-')
            })
    }
    if let Some(scoped) = name.strip_prefix('@') {
        let Some((scope, package)) = scoped.split_once('/') else {
            return false;
        };
        segment(scope) && segment(package)
    } else {
        segment(name)
    }
}

/// Resolve one portable resource path without permitting traversal or absolute paths.
pub fn runtime_path(root: impl AsRef<Path>, path: &str) -> dsh_prelude::anyhow::Result<PathBuf> {
    let invalid = path.is_empty()
        || Path::new(path).is_absolute()
        || path.contains('\\')
        || path.contains(':')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..");
    ensure!(
        !invalid,
        "desktop runtime: invalid relative path {}",
        json!(path)
    );
    let mut output = root.as_ref().to_path_buf();
    for part in path.split('/') {
        output.push(part);
    }
    Ok(output)
}

fn runtime_files(root: &Path) -> dsh_prelude::anyhow::Result<Vec<(PathBuf, String)>> {
    fn visit(
        root: &Path,
        directory: &Path,
        files: &mut Vec<(PathBuf, String)>,
    ) -> dsh_prelude::anyhow::Result<()> {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            if relative == DESKTOP_RUNTIME_FILE {
                continue;
            }
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                visit(root, &path, files)?;
            } else if file_type.is_file() {
                files.push((path, relative));
            } else {
                bail!("desktop runtime: unsupported filesystem entry {relative}");
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    visit(root, root, &mut files)?;
    Ok(files)
}

fn sha256_hex(body: &[u8]) -> String {
    Sha256::digest(body)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn runtime_file(
    path: &Path,
    name: String,
    body: &[u8],
) -> dsh_prelude::anyhow::Result<DesktopRuntimeFile> {
    let executable = if cfg!(windows) {
        false
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::symlink_metadata(path)?.permissions().mode() & 0o111 != 0
        }
        #[cfg(not(unix))]
        {
            false
        }
    };
    Ok(DesktopRuntimeFile {
        path: name,
        bytes: body.len() as u64,
        sha256: sha256_hex(body),
        executable,
    })
}

/// Inventory a materialized runtime without following links or including its descriptor.
pub fn inventory_desktop_runtime(
    root: impl AsRef<Path>,
) -> dsh_prelude::anyhow::Result<Vec<DesktopRuntimeFile>> {
    let mut files = runtime_files(root.as_ref())?
        .into_iter()
        .map(|(path, name)| {
            let body = std::fs::read(&path)?;
            runtime_file(&path, name, &body)
        })
        .collect::<dsh_prelude::anyhow::Result<Vec<_>>>()?;
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

async fn inventory_runtime_concurrently(
    root: &Path,
) -> dsh_prelude::anyhow::Result<Vec<DesktopRuntimeFile>> {
    use futures::stream::{self, StreamExt};
    let entries = runtime_files(root)?;
    let files = stream::iter(entries.into_iter().map(|(path, name)| async move {
        let body = fs::read(&path).await?;
        runtime_file(&path, name, &body)
    }))
    .buffer_unordered(8)
    .collect::<Vec<_>>()
    .await;
    let mut files = files
        .into_iter()
        .collect::<dsh_prelude::anyhow::Result<Vec<_>>>()?;
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

fn file_value(file: DesktopRuntimeFile) -> Value {
    serde_json::to_value(file).expect("runtime file serialization")
}

/// Seal the final runtime tree after materialization and native signing.
pub fn write_desktop_runtime(
    root: impl AsRef<Path>,
    release: &DesktopRelease,
    shared_names: &[String],
    target: &RuntimeTarget,
) -> dsh_prelude::anyhow::Result<DesktopRuntimeDescriptor> {
    let root = root.as_ref();
    let metadata = runtime_metadata(root, release, shared_names, target)?;
    let files = inventory_desktop_runtime(root)?
        .into_iter()
        .map(file_value)
        .collect();
    write_runtime_descriptor(root, DesktopRuntimeDescriptor { files, ..metadata })
}

/// Seal a materialized runtime with bounded concurrent reads.
pub async fn write_desktop_runtime_async(
    root: impl AsRef<Path>,
    release: &DesktopRelease,
    shared_names: &[String],
    target: &RuntimeTarget,
) -> dsh_prelude::anyhow::Result<DesktopRuntimeDescriptor> {
    let root = root.as_ref();
    let metadata = runtime_metadata(root, release, shared_names, target)?;
    let files = inventory_runtime_concurrently(root)
        .await?
        .into_iter()
        .map(file_value)
        .collect();
    write_runtime_descriptor(root, DesktopRuntimeDescriptor { files, ..metadata })
}

fn runtime_metadata(
    root: &Path,
    release: &DesktopRelease,
    shared_names: &[String],
    target: &RuntimeTarget,
) -> dsh_prelude::anyhow::Result<DesktopRuntimeDescriptor> {
    let unique = shared_names.iter().cloned().collect::<BTreeSet<_>>();
    let mut shared_packages = Vec::new();
    for name in unique {
        ensure!(
            valid_package_name(&name),
            "desktop runtime: invalid shared package {name}"
        );
        let path = format!("node_modules/{name}");
        let manifest_path = runtime_path(root, &path)?.join("package.json");
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(&manifest_path).with_context(|| {
                format!("desktop runtime: failed reading shared package manifest {name}")
            })?)?;
        let version = manifest["version"].as_str();
        if !is_record(&manifest)
            || manifest["name"].as_str() != Some(name.as_str())
            || version.is_none_or(|version| !valid_semver(version))
        {
            bail!("desktop runtime: invalid shared package manifest {name}");
        }
        shared_packages.push(DesktopSharedPackage {
            name,
            version: version.expect("checked").to_owned(),
            path,
        });
    }
    Ok(DesktopRuntimeDescriptor {
        schema_version: 1,
        release: release.clone(),
        platform: target.platform.clone(),
        arch: target.arch.clone(),
        shared_packages,
        files: Vec::new(),
    })
}

fn write_runtime_descriptor(
    root: &Path,
    descriptor: DesktopRuntimeDescriptor,
) -> dsh_prelude::anyhow::Result<DesktopRuntimeDescriptor> {
    std::fs::write(
        root.join(DESKTOP_RUNTIME_FILE),
        format!("{}\n", serde_json::to_string_pretty(&descriptor)?),
    )?;
    Ok(descriptor)
}

/// Read packaged metadata and check shared package records.
pub fn read_desktop_runtime(
    root: impl AsRef<Path>,
) -> dsh_prelude::anyhow::Result<DesktopRuntimeDescriptor> {
    let text = std::fs::read_to_string(root.as_ref().join(DESKTOP_RUNTIME_FILE))?;
    let value: Value = serde_json::from_str(&text)?;
    ensure!(
        is_record(&value)
            && value["platform"].is_string()
            && value["arch"].is_string()
            && value["sharedPackages"].is_array()
            && value["files"].is_array(),
        "desktop runtime: invalid descriptor"
    );
    ensure!(
        is_record(&value["release"])
            && value["release"]["version"].is_string()
            && value["release"]["nodeVersion"].is_string()
            && value["release"]["pnpmVersion"].is_string(),
        "desktop runtime: invalid release fields"
    );
    let release: DesktopRelease = serde_json::from_value(value["release"].clone())?;
    let mut shared_packages = Vec::new();
    for entry in value["sharedPackages"].as_array().expect("checked") {
        let valid = is_record(entry)
            && entry["name"].as_str().is_some_and(valid_package_name)
            && entry["version"].as_str().is_some_and(valid_semver)
            && entry["name"].as_str().is_some_and(|name| {
                entry["path"].as_str() == Some(format!("node_modules/{name}").as_str())
            });
        ensure!(valid, "desktop runtime: invalid shared package record");
        shared_packages.push(DesktopSharedPackage {
            name: entry["name"].as_str().expect("checked").to_owned(),
            version: entry["version"].as_str().expect("checked").to_owned(),
            path: entry["path"].as_str().expect("checked").to_owned(),
        });
    }
    ensure!(
        shared_packages
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<BTreeSet<_>>()
            .len()
            == shared_packages.len(),
        "desktop runtime: duplicate shared package"
    );
    for name in [DSH_PACKAGE, DESKTOP_HOST_PACKAGE] {
        let matching = shared_packages
            .iter()
            .find(|entry| entry.name == name)
            .is_some_and(|entry| entry.version == release.version);
        ensure!(matching, "desktop runtime: missing or mismatched {name}");
    }
    Ok(DesktopRuntimeDescriptor {
        schema_version: value["schemaVersion"].as_u64().unwrap_or_default(),
        release,
        platform: value["platform"].as_str().expect("checked").to_owned(),
        arch: value["arch"].as_str().expect("checked").to_owned(),
        shared_packages,
        files: value["files"].as_array().expect("checked").clone(),
    })
}

/// Validate release data read from an installed or packaged filesystem resource.
pub fn parse_desktop_release(
    release: &DesktopRelease,
) -> dsh_prelude::anyhow::Result<DesktopRelease> {
    ensure!(
        release.schema_version == 1
            && valid_semver(&release.version)
            && release.host_protocol_version == u64::from(DESKTOP_HOST_PROTOCOL_VERSION)
            && valid_semver(&release.node_version)
            && valid_semver(&release.pnpm_version),
        "dsh desktop: invalid desktop release metadata"
    );
    Ok(release.clone())
}

fn comparable_files(files: &[Value]) -> Vec<Value> {
    if !cfg!(windows) {
        return files.to_vec();
    }
    files
        .iter()
        .map(|file| {
            let mut file = file.clone();
            if let Some(object) = file.as_object_mut() {
                object.remove("executable");
            }
            file
        })
        .collect()
}

/// Verify every packaged runtime file against its recorded bytes and permissions at build time.
pub async fn verify_desktop_runtime(
    root: impl AsRef<Path>,
    expected_version: &str,
    target: &RuntimeTarget,
) -> dsh_prelude::anyhow::Result<DesktopRuntimeDescriptor> {
    let root = root.as_ref();
    let descriptor = read_desktop_runtime(root)?;
    ensure!(
        descriptor.schema_version == 1
            && descriptor.platform == target.platform
            && descriptor.arch == target.arch,
        "desktop runtime: invalid descriptor or incompatible platform/architecture"
    );
    let release = parse_desktop_release(&descriptor.release)?;
    ensure!(
        release.version == expected_version,
        "desktop runtime: bundled {} is not the expected {expected_version}",
        release.version
    );
    for entry in &descriptor.shared_packages {
        let manifest_path = runtime_path(root, &entry.path)?.join("package.json");
        let manifest: Value = serde_json::from_str(&std::fs::read_to_string(manifest_path)?)?;
        ensure!(
            is_record(&manifest)
                && manifest["name"].as_str() == Some(entry.name.as_str())
                && manifest["version"].as_str() == Some(entry.version.as_str()),
            "desktop runtime: shared package metadata mismatch for {}",
            entry.name
        );
    }
    let actual = inventory_runtime_concurrently(root)
        .await?
        .into_iter()
        .map(file_value)
        .collect::<Vec<_>>();
    ensure!(
        comparable_files(&descriptor.files) == comparable_files(&actual),
        "desktop runtime: integrity verification failed"
    );
    Ok(descriptor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names_match_npm_shape() {
        assert!(valid_package_name("dsh"));
        assert!(valid_package_name("@deepseek-ai/dsh-desktop-host"));
        assert!(!valid_package_name("@deepseek-ai"));
        assert!(!valid_package_name("UPPER"));
        assert!(!valid_package_name("a/b/c"));
    }

    #[test]
    fn rejects_nonportable_paths() {
        for path in [
            "../outside",
            "/absolute",
            "C:/absolute",
            "a\\b",
            "a//b",
            "./a",
            "",
        ] {
            assert!(runtime_path("/runtime", path).is_err(), "{path}");
        }
        assert!(runtime_path("/runtime", "a/b").is_ok());
    }
}
