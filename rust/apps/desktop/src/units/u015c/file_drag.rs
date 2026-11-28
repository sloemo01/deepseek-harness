//! Native copy drags authorized only for the product main frame and the active Host.
//!
//! The byte/resource validation, authorization checks, digest verification, and version pinning
//! live here. OS drag icons and temporary-file lifetime are narrow adapter traits because GPUI
//! drag-and-drop has no Electron `startDrag` counterpart.

use std::{
    future::Future,
    path::{Path, PathBuf},
};

use dsh_prelude::{async_trait, serde_json::Value, tokio};
use dsh_util_file_drag::units::u067c::{DesktopFileSource, DragFileName, resolve_drag_file_name};
use sha2::{Digest, Sha256};

use super::login_shell_environment::LoginShellCancellation;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalResource {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
}

fn invalid_drag_request() -> String {
    "Invalid file drag request".to_string()
}

fn naming(object: &dsh_prelude::serde_json::Map<String, Value>) -> Result<DragFileName, String> {
    let media_type = object
        .get("mediaType")
        .and_then(Value::as_str)
        .ok_or_else(invalid_drag_request)?
        .to_string();
    if let Some(name) = object.get("name") {
        if !name.is_null() && !name.is_string() {
            return Err(invalid_drag_request());
        }
    }
    if let Some(extension) = object.get("outputExtension") {
        if !extension.is_null() && !extension.is_string() {
            return Err(invalid_drag_request());
        }
    }
    Ok(DragFileName {
        name: object
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string),
        media_type,
        output_extension: object
            .get("outputExtension")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

fn hex_lower_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Parse an untrusted file-drag preparation request.
///
/// Desktop structured clone carries byte arrays; JSON test/wire projections carry arrays of
/// byte values. Both forms are accepted only at this parser boundary.
pub fn request_of(value: &Value) -> Result<DesktopFileSource, String> {
    let Some(object) = value.as_object() else {
        return Err(invalid_drag_request());
    };
    let naming = naming(object)?;
    match object.get("kind").and_then(Value::as_str) {
        Some("bytes") => {
            let bytes = match object.get("bytes") {
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|item| {
                        item.as_u64()
                            .and_then(|byte| u8::try_from(byte).ok())
                            .ok_or_else(invalid_drag_request)
                    })
                    .collect::<Result<Vec<_>, _>>()?,
                _ => return Err(invalid_drag_request()),
            };
            Ok(DesktopFileSource::Bytes {
                name: naming.name,
                media_type: naming.media_type,
                output_extension: naming.output_extension,
                bytes,
            })
        }
        Some("resource") => {
            let address = object
                .get("address")
                .and_then(Value::as_str)
                .ok_or_else(invalid_drag_request)?
                .to_string();
            let sha256 = object
                .get("sha256")
                .and_then(Value::as_str)
                .map(str::to_string);
            if sha256.as_deref().is_some_and(|value| !hex_lower_64(value)) {
                return Err(invalid_drag_request());
            }
            let size = object.get("size").and_then(Value::as_u64);
            if object.contains_key("size") && size.is_none() {
                return Err(invalid_drag_request());
            }
            if size.is_some_and(|value| value > (1u64 << 53) - 1) {
                return Err(invalid_drag_request());
            }
            Ok(DesktopFileSource::Resource {
                name: naming.name,
                media_type: naming.media_type,
                output_extension: naming.output_extension,
                address,
                sha256,
                size,
            })
        }
        _ => Err(invalid_drag_request()),
    }
}

/// Metadata identity/version equivalent to the oracle's `Stats` comparison.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileVersion {
    pub is_file: bool,
    pub device: u64,
    pub inode: u64,
    pub modified_nanos: i128,
    pub changed_nanos: i128,
    pub size: u64,
}

pub fn file_version(metadata: &std::fs::Metadata) -> FileVersion {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return FileVersion {
            is_file: metadata.is_file(),
            device: metadata.dev(),
            inode: metadata.ino(),
            modified_nanos: metadata.mtime() as i128 * 1_000_000_000
                + metadata.mtime_nsec() as i128,
            changed_nanos: metadata.ctime() as i128 * 1_000_000_000 + metadata.ctime_nsec() as i128,
            size: metadata.size(),
        };
    }
    #[cfg(not(unix))]
    {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
        let created = metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok());
        FileVersion {
            is_file: metadata.is_file(),
            device: 0,
            inode: 0,
            modified_nanos: modified.map_or(0, |time| time.as_nanos() as i128),
            changed_nanos: created.map_or(0, |time| time.as_nanos() as i128),
            size: metadata.len(),
        }
    }
}

pub fn same_version(before: &FileVersion, after: &FileVersion) -> bool {
    after.is_file
        && before.device == after.device
        && before.inode == after.inode
        && before.modified_nanos == after.modified_nanos
        && before.changed_nanos == after.changed_nanos
        && before.size == after.size
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

/// Verify a local resource's size and SHA-256 while pinned to one file version.
pub async fn verified_version(
    resource: &LocalResource,
    signal: Option<&LoginShellCancellation>,
) -> std::io::Result<Option<FileVersion>> {
    if signal.is_some_and(LoginShellCancellation::is_aborted) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "aborted",
        ));
    }
    let before = tokio::fs::metadata(&resource.path).await?;
    let before = file_version(&before);
    if !before.is_file || before.size != resource.size {
        return Ok(None);
    }
    let body = tokio::fs::read(&resource.path).await?;
    if signal.is_some_and(LoginShellCancellation::is_aborted) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "aborted",
        ));
    }
    let after = file_version(&tokio::fs::metadata(&resource.path).await?);
    Ok(
        (same_version(&before, &after) && hex(&Sha256::digest(&body)) == resource.sha256)
            .then_some(after),
    )
}

pub async fn cancellable<T>(
    operation: impl Future<Output = T>,
    signal: &LoginShellCancellation,
) -> Result<T, String> {
    if signal.is_aborted() {
        return Err("aborted".to_string());
    }
    tokio::select! {
        value = operation => Ok(value),
        _ = async {
            while !signal.is_aborted() {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
        } => Err("aborted".to_string()),
    }
}

/// Temporary/borrowed file lifecycle backing the opaque handle. The missing cross-lane
/// `file-drag-files` implementation must provide this seam; desktop policy never exposes paths.
#[async_trait]
pub trait DragFileStore: Send + Sync {
    async fn prepare(&self, bytes: &[u8], naming: &DragFileName) -> Result<String, String>;
    fn borrow(&self, path: &Path) -> String;
    fn take(&self, handle: &str, remove: bool) -> Option<PathBuf>;
    async fn release(&self, handle: &str) -> Result<(), String>;
    async fn dispose(&self) -> Result<(), String>;
}

/// Validate a Host-authorized resource for borrowing. Returns `None` when callers must fall
/// back to byte copying, exactly as the Electron implementation does.
pub async fn authorized_resource_version(
    source_name: &DragFileName,
    expected_sha256: Option<&str>,
    expected_size: Option<u64>,
    resource: Option<LocalResource>,
    signal: Option<&LoginShellCancellation>,
) -> Result<Option<(LocalResource, FileVersion)>, String> {
    let Some(resource) = resource else {
        return Ok(None);
    };
    let Some(file_name) = resource
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
    else {
        return Ok(None);
    };
    if file_name != resolve_drag_file_name(source_name)
        || expected_sha256.is_some_and(|expected| expected != resource.sha256)
        || expected_size.is_some_and(|expected| expected != resource.size)
    {
        return Ok(None);
    }
    match verified_version(&resource, signal).await {
        Ok(Some(version)) => Ok(Some((resource, version))),
        Ok(None) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_bytes_and_validates_resource_metadata() {
        let bytes =
            request_of(&json!({"kind":"bytes","bytes":[1,2,3],"mediaType":"text/plain"})).unwrap();
        assert!(matches!(bytes, DesktopFileSource::Bytes { bytes, .. } if bytes == vec![1,2,3]));
        assert!(
            request_of(
                &json!({"kind":"resource","address":"x","mediaType":"text/plain","sha256":"A"})
            )
            .is_err()
        );
        assert!(
            request_of(
                &json!({"kind":"resource","address":"x","mediaType":"text/plain","size":-1})
            )
            .is_err()
        );
        let resource = request_of(&json!({"kind":"resource","address":"x","mediaType":"text/plain","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","size":0})).unwrap();
        assert!(matches!(
            resource,
            DesktopFileSource::Resource { size: Some(0), .. }
        ));
    }

    #[test]
    fn hex_hash_is_lower_case() {
        assert_eq!(
            hex(&Sha256::digest([])),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
