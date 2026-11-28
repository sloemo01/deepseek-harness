//! Relocatable Desktop runtime inventory and integrity verification.

use super::common::*;
use dsh_prelude::{
    anyhow::bail,
    serde::{Deserialize, Serialize},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const DESKTOP_RUNTIME_FILE: &str = "desktop-runtime.json";
pub const DESKTOP_HOST_PACKAGE: &str = "@deepseek-ai/dsh-desktop-host";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopSharedPackage {
    pub name: String,
    pub version: String,
    pub path: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRuntimeFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub executable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRelease {
    pub version: String,
    #[serde(rename = "nodeVersion")]
    pub node_version: String,
    #[serde(rename = "pnpmVersion")]
    pub pnpm_version: String,
    #[serde(rename = "hostProtocolVersion")]
    pub host_protocol_version: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRuntimeDescriptor {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub release: DesktopRelease,
    pub platform: String,
    pub arch: String,
    #[serde(rename = "sharedPackages")]
    pub shared_packages: Vec<DesktopSharedPackage>,
    pub files: Vec<DesktopRuntimeFile>,
}

fn valid_package_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 214 || name.contains('\\') || name.contains(':') {
        return false;
    }
    let valid_part = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'.' | b'_' | b'~' | b'-')
            })
            && part
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    };
    if let Some(scoped) = name.strip_prefix('@') {
        let mut parts = scoped.split('/');
        let scope = parts.next().unwrap_or_default();
        let package = parts.next().unwrap_or_default();
        parts.next().is_none() && valid_part(scope) && valid_part(package)
    } else {
        !name.contains('/') && valid_part(name)
    }
}

pub fn runtime_path(root: impl AsRef<Path>, path: &str) -> Result<PathBuf> {
    let parts = safe_relative_portable(path)?;
    let mut output = root.as_ref().to_path_buf();
    for part in parts {
        output.push(part);
    }
    Ok(output)
}

fn runtime_files(root: &Path) -> Result<Vec<(PathBuf, String)>> {
    let mut files = Vec::new();
    fn visit(root: &Path, directory: &Path, files: &mut Vec<(PathBuf, String)>) -> Result<()> {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let path = entry.path();
            let name = normalize_slashes(path.strip_prefix(root)?);
            if name == DESKTOP_RUNTIME_FILE {
                continue;
            }
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.is_dir() {
                visit(root, &path, files)?;
            } else if metadata.is_file() && !metadata.file_type().is_symlink() {
                files.push((path, name));
            } else {
                bail!("desktop runtime: unsupported filesystem entry {name}");
            }
        }
        Ok(())
    }
    visit(root, root, &mut files)?;
    Ok(files)
}

fn executable_bit(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

fn runtime_file(path: &Path, name: &str) -> Result<DesktopRuntimeFile> {
    let body = fs::read(path)?;
    Ok(DesktopRuntimeFile {
        path: name.to_owned(),
        bytes: body.len() as u64,
        sha256: sha256_hex(&body),
        executable: !cfg!(windows) && executable_bit(path),
    })
}

pub fn inventory_desktop_runtime(root: impl AsRef<Path>) -> Result<Vec<DesktopRuntimeFile>> {
    let root = root.as_ref();
    let mut files = runtime_files(root)?
        .into_iter()
        .map(|(path, name)| runtime_file(&path, &name))
        .collect::<Result<Vec<_>>>()?;
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(files)
}

fn runtime_metadata(
    root: &Path,
    release: DesktopRelease,
    shared_names: &[impl AsRef<str>],
    target: &Target,
) -> Result<(
    u32,
    DesktopRelease,
    String,
    String,
    Vec<DesktopSharedPackage>,
)> {
    let mut unique: Vec<String> = shared_names
        .iter()
        .map(|name| name.as_ref().to_owned())
        .collect();
    unique.sort();
    unique.dedup();
    let mut shared = Vec::new();
    for name in unique {
        if !valid_package_name(&name) {
            bail!("desktop runtime: invalid shared package {name}");
        }
        let path = format!("node_modules/{name}");
        let manifest_path = runtime_path(root, &path)?.join("package.json");
        let manifest: dsh_prelude::serde_json::Value =
            dsh_prelude::serde_json::from_str(&fs::read_to_string(&manifest_path)?)?;
        let object = manifest.as_object().ok_or_else(|| {
            dsh_prelude::anyhow::anyhow!("desktop runtime: invalid shared package manifest {name}")
        })?;
        let version = object
            .get("version")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if object.get("name").and_then(|value| value.as_str()) != Some(name.as_str())
            || !valid_semver(version)
        {
            bail!("desktop runtime: invalid shared package manifest {name}");
        }
        shared.push(DesktopSharedPackage {
            name,
            version: version.to_owned(),
            path,
        });
    }
    Ok((
        1,
        release,
        target.platform.clone(),
        target.arch.clone(),
        shared,
    ))
}

pub fn write_desktop_runtime(
    root: impl AsRef<Path>,
    release: DesktopRelease,
    shared_names: &[impl AsRef<str>],
    target: &Target,
) -> Result<DesktopRuntimeDescriptor> {
    let root = root.as_ref();
    let (schema_version, release, platform, arch, shared_packages) =
        runtime_metadata(root, release, shared_names, target)?;
    let descriptor = DesktopRuntimeDescriptor {
        schema_version,
        release,
        platform,
        arch,
        shared_packages,
        files: inventory_desktop_runtime(root)?,
    };
    fs::write(
        root.join(DESKTOP_RUNTIME_FILE),
        format!(
            "{}\n",
            dsh_prelude::serde_json::to_string_pretty(&descriptor)?
        ),
    )?;
    Ok(descriptor)
}

pub fn read_desktop_runtime(root: impl AsRef<Path>) -> Result<DesktopRuntimeDescriptor> {
    let root = root.as_ref();
    let descriptor: DesktopRuntimeDescriptor =
        dsh_prelude::serde_json::from_str(&fs::read_to_string(root.join(DESKTOP_RUNTIME_FILE))?)
            .map_err(|_| dsh_prelude::anyhow::anyhow!("desktop runtime: invalid descriptor"))?;
    if descriptor.schema_version != 1
        || descriptor.platform.is_empty()
        || descriptor.arch.is_empty()
    {
        bail!("desktop runtime: invalid descriptor");
    }
    if descriptor.release.version.is_empty()
        || descriptor.release.node_version.is_empty()
        || descriptor.release.pnpm_version.is_empty()
    {
        bail!("desktop runtime: invalid release fields");
    }
    let mut names = std::collections::HashSet::new();
    for entry in &descriptor.shared_packages {
        if !valid_package_name(&entry.name)
            || !valid_semver(&entry.version)
            || entry.path != format!("node_modules/{}", entry.name)
            || !names.insert(entry.name.clone())
        {
            bail!("desktop runtime: invalid shared package record");
        }
    }
    for name in ["@deepseek-ai/dsh", DESKTOP_HOST_PACKAGE] {
        if descriptor
            .shared_packages
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.version.as_str())
            != Some(descriptor.release.version.as_str())
        {
            bail!("desktop runtime: missing or mismatched {name}");
        }
    }
    Ok(descriptor)
}

pub async fn verify_desktop_runtime(
    root: impl AsRef<Path>,
    expected_version: &str,
    target: &Target,
) -> Result<DesktopRuntimeDescriptor> {
    let root = root.as_ref();
    let descriptor = read_desktop_runtime(root)?;
    if descriptor.schema_version != 1
        || descriptor.platform != target.platform
        || descriptor.arch != target.arch
    {
        bail!("desktop runtime: invalid descriptor or incompatible platform/architecture");
    }
    if descriptor.release.version != expected_version {
        bail!(
            "desktop runtime: bundled {} is not the expected {expected_version}",
            descriptor.release.version
        );
    }
    for entry in &descriptor.shared_packages {
        let manifest_path = runtime_path(root, &entry.path)?.join("package.json");
        let manifest: dsh_prelude::serde_json::Value =
            dsh_prelude::serde_json::from_str(&fs::read_to_string(manifest_path)?)?;
        if manifest.get("name").and_then(|value| value.as_str()) != Some(entry.name.as_str())
            || manifest.get("version").and_then(|value| value.as_str())
                != Some(entry.version.as_str())
        {
            bail!(
                "desktop runtime: shared package metadata mismatch for {}",
                entry.name
            );
        }
    }
    let actual = inventory_desktop_runtime(root)?;
    let comparable = |items: &[DesktopRuntimeFile]| -> Vec<DesktopRuntimeFile> {
        if cfg!(windows) {
            items
                .iter()
                .cloned()
                .map(|mut item| {
                    item.executable = false;
                    item
                })
                .collect()
        } else {
            items.to_vec()
        }
    };
    if dsh_prelude::serde_json::to_string(&comparable(&descriptor.files))?
        != dsh_prelude::serde_json::to_string(&comparable(&actual))?
    {
        bail!("desktop runtime: integrity verification failed");
    }
    Ok(descriptor)
}
