use std::path::{Path, PathBuf};

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::io::AsyncWriteExt;

use crate::units::u017a::failure::InvalidDataError;
use crate::units::u017a::hash::fingerprint_file;
use crate::units::u017a::types::{
    DesktopPackageQualification, DesktopRetainedFile, DesktopRetainedManifest,
    DesktopRetainedSource, positive_id, repository_name, sha512_base64_shape,
};

fn invalid(path: &str, code: &str) -> dsh_prelude::anyhow::Error {
    InvalidDataError::new(path, code).into()
}

fn filename_valid(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn production_source_valid(source_ref: &str) -> bool {
    if source_ref == "master" {
        return true;
    }
    let Some(rest) = source_ref.strip_prefix("dsh-v") else {
        return false;
    };
    !rest.is_empty()
        && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

fn object<'a>(
    value: &'a Value,
    path: &str,
) -> Result<&'a dsh_prelude::serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| invalid(path, "invalid_type"))
}

fn reject_unknown(
    map: &dsh_prelude::serde_json::Map<String, Value>,
    allowed: &[&str],
) -> Result<()> {
    if let Some(name) = map.keys().find(|name| !allowed.contains(&name.as_str())) {
        return Err(invalid(name, "unrecognized_keys"));
    }
    Ok(())
}

fn string_field<'a>(
    map: &'a dsh_prelude::serde_json::Map<String, Value>,
    name: &str,
) -> Result<&'a str> {
    map.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(name, "invalid_type"))
}

fn validate_source_value(value: &Value) -> Result<()> {
    let source = object(value, "source")?;
    reject_unknown(
        source,
        &[
            "repository",
            "runId",
            "attempt",
            "commit",
            "workflowCommit",
            "sourceRef",
            "channel",
            "runnerName",
            "target",
            "preset",
            "productVersion",
            "version",
            "testReleaseId",
            "publishRequested",
            "qualification",
        ],
    )?;
    if !repository_name(string_field(source, "repository")?) {
        return Err(invalid("source.repository", "invalid_string"));
    }
    for name in ["runId", "attempt"] {
        if !positive_id(string_field(source, name)?) {
            return Err(invalid(&format!("source.{name}"), "invalid_string"));
        }
    }
    for name in ["commit", "workflowCommit"] {
        let value = string_field(source, name)?;
        if value.len() != 40
            || !value
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'))
        {
            return Err(invalid(&format!("source.{name}"), "invalid_string"));
        }
    }
    for name in ["sourceRef", "runnerName", "productVersion", "version"] {
        if string_field(source, name)?.is_empty() {
            return Err(invalid(&format!("source.{name}"), "too_small"));
        }
    }
    if !matches!(string_field(source, "channel")?, "nightly" | "stable") {
        return Err(invalid("source.channel", "invalid_enum_value"));
    }
    if !matches!(
        string_field(source, "target")?,
        "mac-arm64" | "mac-x64" | "win-x64"
    ) {
        return Err(invalid("source.target", "invalid_enum_value"));
    }
    if !matches!(string_field(source, "preset")?, "test" | "production") {
        return Err(invalid("source.preset", "invalid_enum_value"));
    }
    match source.get("testReleaseId") {
        Some(Value::String(value))
            if value.len() == 32
                && value
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) => {}
        Some(Value::Null) => {}
        _ => return Err(invalid("source.testReleaseId", "invalid_string")),
    }
    if source
        .get("publishRequested")
        .is_some_and(|value| !value.is_boolean())
    {
        return Err(invalid("source.publishRequested", "invalid_type"));
    }
    if !matches!(
        string_field(source, "qualification")?,
        "signed" | "notarized" | "unsigned" | "unnotarized"
    ) {
        return Err(invalid("source.qualification", "invalid_enum_value"));
    }
    if string_field(source, "preset")? == "production"
        && !production_source_valid(string_field(source, "sourceRef")?)
    {
        return Err(InvalidDataError::message("Production source must be master or dsh-v*").into());
    }
    Ok(())
}

pub fn validate_retained_source_value(value: &Value) -> Result<DesktopRetainedSource> {
    validate_source_value(value)?;
    Ok(dsh_prelude::serde_json::from_value(value.clone())?)
}

pub fn validate_retained_manifest_value(value: &Value) -> Result<DesktopRetainedManifest> {
    let root = object(value, "")?;
    reject_unknown(root, &["schemaVersion", "source", "files"])?;
    if root.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(invalid("schemaVersion", "invalid_literal"));
    }
    let source_value = root
        .get("source")
        .ok_or_else(|| invalid("source", "invalid_type"))?;
    validate_source_value(source_value)?;
    let files_value = root
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("files", "invalid_type"))?;
    if files_value.is_empty() {
        return Err(invalid("files", "too_small"));
    }
    for file in files_value {
        let file = object(file, "files")?;
        reject_unknown(file, &["name", "size", "sha512"])?;
        if !filename_valid(string_field(file, "name")?) {
            return Err(invalid("files.name", "invalid_string"));
        }
        if file
            .get("size")
            .and_then(Value::as_u64)
            .is_none_or(|size| size == 0)
        {
            return Err(invalid("files.size", "too_small"));
        }
        if !sha512_base64_shape(string_field(file, "sha512")?) {
            return Err(invalid("files.sha512", "invalid_string"));
        }
    }
    Ok(dsh_prelude::serde_json::from_value(value.clone())?)
}

async fn real_directory(path: &Path) -> Result<PathBuf> {
    let info = dsh_prelude::tokio::fs::symlink_metadata(path).await?;
    if !info.is_dir() || info.file_type().is_symlink() {
        return Err(anyhow!("desktop release store: expected a real directory"));
    }
    Ok(dsh_prelude::tokio::fs::canonicalize(path).await?)
}

async fn fingerprint(path: &Path) -> Result<DesktopRetainedFile> {
    let info = dsh_prelude::tokio::fs::symlink_metadata(path).await?;
    if !info.is_file() || info.file_type().is_symlink() {
        return Err(anyhow!("desktop release store: expected a regular file"));
    }
    let digest = fingerprint_file(path).await?;
    if digest.size == 0 {
        return Err(anyhow!("desktop release store: empty artifact"));
    }
    Ok(DesktopRetainedFile {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
        size: digest.size,
        sha512: digest.sha512,
    })
}

fn node_temp_suffix() -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let bytes = dsh_prelude::uuid::Uuid::new_v4().into_bytes();
    bytes[..6]
        .iter()
        .map(|byte| CHARS[(*byte as usize) % CHARS.len()] as char)
        .collect()
}

async fn mkdir_private(path: &Path) -> Result<()> {
    dsh_prelude::tokio::fs::create_dir_all(path).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dsh_prelude::tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .await?;
    }
    Ok(())
}

async fn write_private_new(path: &Path, contents: &str) -> Result<()> {
    let mut options = dsh_prelude::tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options.open(path).await?;
    file.write_all(contents.as_bytes()).await?;
    file.flush().await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dsh_prelude::tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .await?;
    }
    Ok(())
}

async fn copy_file_exclusive(source: &Path, destination: &Path) -> Result<()> {
    let mut input = dsh_prelude::tokio::fs::File::open(source).await?;
    let mut options = dsh_prelude::tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut output = options.open(destination).await?;
    dsh_prelude::tokio::io::copy(&mut input, &mut output).await?;
    output.flush().await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = dsh_prelude::tokio::fs::metadata(source).await {
            dsh_prelude::tokio::fs::set_permissions(
                destination,
                std::fs::Permissions::from_mode(metadata.permissions().mode() & 0o777),
            )
            .await?;
        }
    }
    Ok(())
}

/// Resolve an attempt beneath an absolute, machine-owned releases root.
pub fn retained_desktop_path(root: &str, run_id: &str, attempt: &str) -> Result<String> {
    if !Path::new(root).is_absolute() {
        return Err(anyhow!("desktop release store: root must be absolute"));
    }
    if !positive_id(run_id) || !positive_id(attempt) {
        return Err(invalid("runId", "invalid_string"));
    }
    Ok(Path::new(root)
        .join(run_id)
        .join(attempt)
        .to_string_lossy()
        .to_string())
}

/// Copy an explicit file inventory, verify the copies, then expose one complete attempt atomically.
pub async fn retain_desktop_release(
    root: &str,
    source: &DesktopRetainedSource,
    paths: &[String],
) -> Result<String> {
    validate_retained_source_value(&dsh_prelude::serde_json::to_value(source)?)?;
    let destination = retained_desktop_path(root, &source.run_id, &source.attempt)?;
    let mut names = Vec::new();
    for path in paths {
        let name = Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if !filename_valid(&name) {
            return Err(invalid("files.name", "invalid_string"));
        }
        names.push(name);
    }
    if names.is_empty()
        || names.iter().collect::<std::collections::HashSet<_>>().len() != names.len()
    {
        return Err(anyhow!(
            "desktop release store: empty or duplicate file inventory"
        ));
    }
    let root_path = Path::new(root);
    mkdir_private(root_path).await?;
    real_directory(root_path).await?;
    let parent = root_path.join(&source.run_id);
    mkdir_private(&parent).await?;
    real_directory(&parent).await?;
    let claim = parent.join(format!("{}.lock", source.attempt));
    dsh_prelude::tokio::fs::create_dir(&claim).await?;
    let mut staging: Option<PathBuf> = None;
    let result = async {
        match dsh_prelude::tokio::fs::symlink_metadata(&destination).await {
            Ok(_) => return Err(anyhow!("desktop release store: attempt already exists")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let staging_path = parent.join(format!(".retaining-{}", node_temp_suffix()));
        dsh_prelude::tokio::fs::create_dir(&staging_path).await?;
        mkdir_private(&staging_path).await?;
        staging = Some(staging_path.clone());
        let mut files = Vec::new();
        for path in paths {
            let source_path = Path::new(path);
            let name = source_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            if name == "manifest.json" {
                return Err(anyhow!(
                    "desktop release store: manifest filename is reserved"
                ));
            }
            let before = fingerprint(source_path).await?;
            let copied = staging_path.join(&name);
            copy_file_exclusive(source_path, &copied).await?;
            let after = fingerprint(&copied).await?;
            if before.size != after.size || before.sha512 != after.sha512 {
                return Err(anyhow!(
                    "desktop release store: source changed during retention"
                ));
            }
            files.push(DesktopRetainedFile {
                name,
                size: after.size,
                sha512: after.sha512,
            });
        }
        let manifest = DesktopRetainedManifest {
            schema_version: 1,
            source: source.clone(),
            files,
        };
        let manifest_json = format!(
            "{}\n",
            dsh_prelude::serde_json::to_string_pretty(&manifest)?
        );
        write_private_new(&staging_path.join("manifest.json"), &manifest_json).await?;
        dsh_prelude::tokio::fs::rename(&staging_path, &destination).await?;
        staging = None;
        Ok(destination.clone())
    }
    .await;
    if let Some(staging_path) = staging {
        let _ = dsh_prelude::tokio::fs::remove_dir_all(&staging_path).await;
    }
    let _ = dsh_prelude::tokio::fs::remove_dir_all(&claim).await;
    result
}

/// Read and validate manifest identity without requiring unrelated retained files.
pub async fn read_retained_desktop_manifest(
    root: &str,
    run_id: &str,
    attempt: &str,
) -> Result<DesktopRetainedManifest> {
    let path = retained_desktop_path(root, run_id, attempt)?;
    real_directory(Path::new(root)).await?;
    real_directory(&Path::new(root).join(run_id)).await?;
    real_directory(Path::new(&path)).await?;
    let manifest_path = Path::new(&path).join("manifest.json");
    let info = dsh_prelude::tokio::fs::symlink_metadata(&manifest_path).await?;
    if !info.is_file() || info.file_type().is_symlink() {
        return Err(anyhow!("desktop release store: invalid manifest file"));
    }
    let value: Value = dsh_prelude::serde_json::from_str(
        &dsh_prelude::tokio::fs::read_to_string(&manifest_path).await?,
    )?;
    let manifest = validate_retained_manifest_value(&value)?;
    if manifest.source.run_id != run_id || manifest.source.attempt != attempt {
        return Err(anyhow!("desktop release store: attempt identity mismatch"));
    }
    if manifest
        .files
        .iter()
        .map(|file| &file.name)
        .collect::<std::collections::HashSet<_>>()
        .len()
        != manifest.files.len()
    {
        return Err(anyhow!("desktop release store: duplicate file inventory"));
    }
    Ok(manifest)
}

/// Verify every retained file against its immutable build manifest.
pub async fn verify_retained_desktop_release(
    root: &str,
    run_id: &str,
    attempt: &str,
) -> Result<DesktopRetainedManifest> {
    let manifest = read_retained_desktop_manifest(root, run_id, attempt).await?;
    let path = retained_desktop_path(root, run_id, attempt)?;
    for file in &manifest.files {
        let current = fingerprint(&Path::new(&path).join(&file.name)).await?;
        if current.size != file.size || current.sha512 != file.sha512 {
            return Err(anyhow!("desktop release store: changed file {}", file.name));
        }
    }
    Ok(manifest)
}

pub(crate) fn expected_qualification(
    target: crate::units::u017a::types::DesktopAutoUpdateTarget,
) -> DesktopPackageQualification {
    match target {
        crate::units::u017a::types::DesktopAutoUpdateTarget::WinX64 => {
            DesktopPackageQualification::Signed
        }
        _ => DesktopPackageQualification::Notarized,
    }
}

pub(crate) fn valid_production_source_ref(source_ref: &str) -> bool {
    production_source_valid(source_ref)
}
