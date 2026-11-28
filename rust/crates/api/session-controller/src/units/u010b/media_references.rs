//! Authenticated GET/HEAD `/api/file` bounded file responses.
//!
//! Paths and MIME types do not restrict access; authentication belongs to the
//! connection service outside this module. A request without the current `v`
//! version redirects, uncached, to the versioned URL, whose response is
//! cacheable indefinitely.

use crate::units::u003::remote::CancelToken;
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

const BASE_HEADERS: [(&str, &str); 2] = [
    ("X-Content-Type-Options", "nosniff"),
    // HTML and SVG files may be opened directly on the authenticated API origin.
    ("Content-Security-Policy", "sandbox; default-src 'none'"),
];
const NO_STORE_CACHE: &str = "private, no-store";
const VERSIONED_CACHE: &str = "private, max-age=31536000, immutable";

fn no_store_headers() -> BTreeMap<String, String> {
    let mut headers = BTreeMap::new();
    for (key, value) in BASE_HEADERS {
        headers.insert(key.to_owned(), value.to_owned());
    }
    headers.insert("Cache-Control".to_owned(), NO_STORE_CACHE.to_owned());
    headers
}

fn versioned_headers() -> BTreeMap<String, String> {
    let mut headers = BTreeMap::new();
    for (key, value) in BASE_HEADERS {
        headers.insert(key.to_owned(), value.to_owned());
    }
    headers.insert("Cache-Control".to_owned(), VERSIONED_CACHE.to_owned());
    headers
}

/// Structured filesystem error taxonomy consumed by the media endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsError {
    pub message: String,
    pub code: String,
}

impl FsError {
    pub fn new(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: code.into(),
        }
    }

    fn io(verb: &str, path: &Path, error: std::io::Error) -> Self {
        let code = match error.kind() {
            ErrorKind::NotFound => "FS_NOT_FOUND",
            ErrorKind::PermissionDenied => "FS_PERMISSION_DENIED",
            _ => "FS_IO_ERROR",
        };
        Self::new(
            format!("{verb} failed for {}: {error}", path.display()),
            code,
        )
    }

    fn aborted(verb: &str) -> Self {
        Self::new(format!("{verb} aborted"), "FS_ABORTED")
    }
}

impl std::fmt::Display for FsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for FsError {}

/// A path resolved by a backend into a stable identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFsTarget {
    /// Opaque key for target lookup. The local backend uses a realpath-like string.
    pub target_key: String,
    /// Model/UI-facing display path.
    pub display_path: String,
}

/// Metadata about a target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaFsInfo {
    pub version: String,
    pub target_type: MediaFsType,
    pub size: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaFsType {
    File,
    Directory,
    Other,
}

/// Composed filesystem provider seam (`ctx.fs`) required by the endpoint.
#[async_trait]
pub trait MediaFileSystem: Send + Sync {
    async fn resolve(&self, path: &str, signal: &CancelToken) -> Result<MediaFsTarget, FsError>;
    async fn stat(
        &self,
        target: &MediaFsTarget,
        signal: &CancelToken,
    ) -> Result<Option<MediaFsInfo>, FsError>;
    async fn read_bytes(
        &self,
        target: &MediaFsTarget,
        signal: &CancelToken,
        max_bytes: u64,
    ) -> Result<Vec<u8>, FsError>;
}

/// Native local filesystem provider used by desktop and host integrations.
pub struct LocalMediaFileSystem;

impl LocalMediaFileSystem {
    fn throw_if_aborted(signal: &CancelToken, verb: &str) -> Result<(), FsError> {
        if signal.is_cancelled() {
            Err(FsError::aborted(verb))
        } else {
            Ok(())
        }
    }
}

fn normalize_absolute(path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for component in Path::new(path).components() {
        match component {
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
        }
    }
    out
}

async fn resolve_local(path: &str) -> Result<MediaFsTarget, FsError> {
    if path.trim().is_empty() {
        return Err(FsError::new(
            "file_path must be a non-empty string",
            "FS_NOT_FOUND",
        ));
    }
    let display = normalize_absolute(path);
    match tokio::fs::canonicalize(&display).await {
        Ok(real) => {
            return Ok(MediaFsTarget {
                target_key: real.to_string_lossy().into_owned(),
                display_path: display.to_string_lossy().into_owned(),
            });
        }
        Err(error) if error.kind() != ErrorKind::NotFound => {
            return Err(FsError::io("resolve", &display, error));
        }
        Err(_) => {}
    }

    // For a missing target, canonicalize the nearest existing ancestor and
    // re-append the missing suffix, preserving identity across symlinked ancestors.
    let mut missing = Vec::new();
    let mut cursor = display.clone();
    loop {
        let Some(parent) = cursor.parent().map(Path::to_path_buf) else {
            return Ok(MediaFsTarget {
                target_key: display.to_string_lossy().into_owned(),
                display_path: display.to_string_lossy().into_owned(),
            });
        };
        if let Some(leaf) = cursor.file_name() {
            missing.push(PathBuf::from(leaf));
        }
        match tokio::fs::canonicalize(&parent).await {
            Ok(real_parent) => {
                let metadata = tokio::fs::metadata(&real_parent)
                    .await
                    .map_err(|error| FsError::io("resolve", &real_parent, error))?;
                if !metadata.is_dir() {
                    return Err(FsError::new(
                        format!(
                            "cannot resolve \"{}\": a parent path segment is not a directory",
                            display.display()
                        ),
                        "FS_NOT_FOUND",
                    ));
                }
                let mut target_key = real_parent;
                for component in missing.iter().rev() {
                    target_key.push(component);
                }
                return Ok(MediaFsTarget {
                    target_key: target_key.to_string_lossy().into_owned(),
                    display_path: display.to_string_lossy().into_owned(),
                });
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                cursor = parent;
            }
            Err(error) => return Err(FsError::io("resolve", &display, error)),
        }
    }
}

fn file_version(metadata: &std::fs::Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return format!(
            "{}:{}:{}:{}:{}",
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.mtime_nsec(),
            metadata.ctime_nsec()
        );
    }
    #[cfg(not(unix))]
    {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        format!("0:0:{}:{modified}:{modified}", metadata.len())
    }
}

fn info_for(metadata: std::fs::Metadata) -> MediaFsInfo {
    let target_type = if metadata.is_file() {
        MediaFsType::File
    } else if metadata.is_dir() {
        MediaFsType::Directory
    } else {
        MediaFsType::Other
    };
    MediaFsInfo {
        version: file_version(&metadata),
        target_type,
        size: metadata.is_file().then(|| metadata.len()),
    }
}

#[async_trait]
impl MediaFileSystem for LocalMediaFileSystem {
    async fn resolve(&self, path: &str, signal: &CancelToken) -> Result<MediaFsTarget, FsError> {
        Self::throw_if_aborted(signal, "resolve")?;
        let target = resolve_local(path).await?;
        Self::throw_if_aborted(signal, "resolve")?;
        Ok(target)
    }

    async fn stat(
        &self,
        target: &MediaFsTarget,
        signal: &CancelToken,
    ) -> Result<Option<MediaFsInfo>, FsError> {
        Self::throw_if_aborted(signal, "stat")?;
        let path = PathBuf::from(&target.target_key);
        match tokio::fs::metadata(&path).await {
            Ok(metadata) => {
                Self::throw_if_aborted(signal, "stat")?;
                Ok(Some(info_for(metadata)))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(FsError::io("stat", &path, error)),
        }
    }

    async fn read_bytes(
        &self,
        target: &MediaFsTarget,
        signal: &CancelToken,
        max_bytes: u64,
    ) -> Result<Vec<u8>, FsError> {
        Self::throw_if_aborted(signal, "read")?;
        let path = PathBuf::from(&target.target_key);
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(|error| FsError::io("read", &path, error))?;
        if !metadata.is_file() {
            return Err(FsError::new(
                format!("read failed for {}: not a regular file", path.display()),
                "FS_NOT_REGULAR_FILE",
            ));
        }
        if metadata.len() > max_bytes {
            return Err(FsError::new(
                format!(
                    "read failed for {}: file exceeds byte limit",
                    path.display()
                ),
                "FS_TOO_LARGE",
            ));
        }
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|error| FsError::io("read", &path, error))?;
        Self::throw_if_aborted(signal, "read")?;
        if bytes.len() as u64 > max_bytes {
            return Err(FsError::new(
                format!(
                    "read failed for {}: file exceeds byte limit",
                    path.display()
                ),
                "FS_TOO_LARGE",
            ));
        }
        Ok(bytes)
    }
}

/// Minimal absolute/relative URL surface required by this buffered endpoint.
/// The connection integration owns complete URL parsing; this type preserves the
/// raw URL and implements URLSearchParams-compatible query lookup plus the
/// query-only relative redirect form used by `/api/file`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaUrl {
    raw: String,
}

impl MediaUrl {
    pub fn new(raw: impl Into<String>) -> Self {
        Self { raw: raw.into() }
    }

    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Replace the query (and drop any fragment), the meaning of a `?...` relative redirect.
    pub fn join_query_redirect(&self, location: &str) -> Self {
        if !location.starts_with('?') {
            return Self::new(location.to_owned());
        }
        let without_fragment = self.raw.split('#').next().unwrap_or_default();
        let base = without_fragment.split('?').next().unwrap_or_default();
        Self::new(format!("{base}{location}"))
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                let value = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok());
                if let Some(value) = value {
                    out.push(value);
                    index += 3;
                } else {
                    out.push(bytes[index]);
                    index += 1;
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode_component(input: &str) -> String {
    let mut out = String::new();
    for byte in input.as_bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'*' | b'-' | b'.' | b'_');
        if keep {
            out.push(*byte as char);
        } else if *byte == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Native request model supplied by the connection integration.
#[derive(Clone)]
pub struct MediaRequest {
    pub method: String,
    pub url: MediaUrl,
    pub signal: CancelToken,
}

/// Native buffered response model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    /// `None` is the exact HTTP-null body used for HEAD and redirects.
    pub body: Option<Vec<u8>>,
}

impl MediaResponse {
    pub fn text(&self) -> Option<&str> {
        self.body
            .as_deref()
            .and_then(|body| std::str::from_utf8(body).ok())
    }
}

fn fail(request: &MediaRequest, status: u16, text: &str) -> MediaResponse {
    MediaResponse {
        status,
        headers: no_store_headers(),
        body: (request.method != "HEAD").then(|| text.as_bytes().to_vec()),
    }
}

fn first_query_param(url: &MediaUrl, key: &str) -> Option<String> {
    let without_fragment = url.as_str().split('#').next().unwrap_or_default();
    let query = without_fragment.split_once('?').map(|(_, query)| query)?;
    for pair in query.split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(name) == key {
            return Some(percent_decode(value));
        }
    }
    None
}

fn versioned_location(path: &str, version: &str) -> String {
    format!(
        "?path={}&v={}",
        percent_encode_component(path),
        percent_encode_component(version)
    )
}

/// MIME lookup compatible with the `mime-types` values the endpoint exposes for
/// common browser-displayed file formats. Unknown and extensionless paths use
/// the exact octet-stream fallback.
fn content_type_for(path: &str) -> String {
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let media_type = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "txt" | "text" | "log" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "xml" => "application/xml",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        _ => "application/octet-stream",
    };
    media_type.to_owned()
}

fn fs_error_status(code: &str) -> u16 {
    match code {
        "FS_NOT_FOUND" => 404,
        "FS_NOT_REGULAR_FILE" | "FS_PERMISSION_DENIED" | "FS_SANDBOX_DENIED" => 403,
        "FS_TOO_LARGE" => 413,
        "FS_ABORTED" => 499,
        _ => 500,
    }
}

/// Serve one bounded file response through the composed filesystem provider.
///
/// Provider errors in the structured filesystem taxonomy become their exact HTTP
/// statuses. Non-structured provider defects are outside this typed seam and are
/// reported by the integration layer rather than converted into successful data.
pub async fn serve_file<FS: MediaFileSystem + ?Sized>(
    request: &MediaRequest,
    fs: &FS,
    max_bytes: u64,
) -> Result<MediaResponse, FsError> {
    let path = first_query_param(&request.url, "path");
    if path.as_deref().is_none_or(str::is_empty) {
        return Ok(fail(request, 400, "missing path"));
    }
    let path = path.expect("checked");
    if path.contains('\0') || !Path::new(&path).is_absolute() {
        return Ok(fail(request, 400, "absolute path required"));
    }

    let outcome = async {
        let target = fs.resolve(&path, &request.signal).await?;
        let Some(info) = fs.stat(&target, &request.signal).await? else {
            return Ok::<MediaResponse, FsError>(fail(request, 404, "not found"));
        };
        if info.target_type != MediaFsType::File {
            return Ok(fail(request, 403, "not a regular file"));
        }
        if info.size.is_some_and(|size| size > max_bytes) {
            return Ok(fail(request, 413, "file exceeds byte limit"));
        }
        if first_query_param(&request.url, "v").as_deref() != Some(info.version.as_str()) {
            // Relative to the request URL, so deployment prefixes and the Desktop scheme are kept.
            let location = versioned_location(&path, &info.version);
            let mut headers = no_store_headers();
            headers.insert("Location".to_owned(), location);
            return Ok(MediaResponse {
                status: 302,
                headers,
                body: None,
            });
        }
        let mut headers = versioned_headers();
        headers.insert(
            "Content-Type".to_owned(),
            content_type_for(&target.display_path),
        );
        if request.method == "HEAD" {
            if let Some(size) = info.size {
                headers.insert("Content-Length".to_owned(), size.to_string());
            }
            return Ok(MediaResponse {
                status: 200,
                headers,
                body: None,
            });
        }
        let bytes = fs.read_bytes(&target, &request.signal, max_bytes).await?;
        headers.insert("Content-Length".to_owned(), bytes.len().to_string());
        Ok(MediaResponse {
            status: 200,
            headers,
            body: Some(bytes),
        })
    }
    .await;

    match outcome {
        Ok(response) => Ok(response),
        Err(error) => Ok(fail(request, fs_error_status(&error.code), &error.code)),
    }
}

/// File-display contribution metadata for connection-route integration.
pub struct SessionMediaReferences;

impl SessionMediaReferences {
    pub const PATH: &'static str = "/api/file";
    pub const METHODS: [&str; 2] = ["GET", "HEAD"];
    pub const REQUEST_BODY: &'static str = "buffered";
}

#[cfg(test)]
mod tests {
    use super::{LocalMediaFileSystem, MediaRequest, serve_file};
    use crate::units::u003::remote::CancelToken;

    fn request(path: &str, method: &str) -> MediaRequest {
        let url = super::MediaUrl::new(format!(
            "http://127.0.0.1/api/file?path={}",
            super::percent_encode_component(path)
        ));
        MediaRequest {
            method: method.into(),
            url,
            signal: CancelToken::new(),
        }
    }

    async fn follow(initial: MediaRequest, fs: &LocalMediaFileSystem) -> super::MediaResponse {
        let first = serve_file(&initial, fs, 1024).await.unwrap();
        let Some(location) = first.headers.get("Location") else {
            return first;
        };
        let url = initial.url.join_query_redirect(location);
        let request = MediaRequest {
            method: initial.method,
            url,
            signal: initial.signal,
        };
        serve_file(&request, fs, 1024).await.unwrap()
    }

    #[tokio::test]
    async fn redirects_then_serves_versioned_file_with_protections() {
        let root = std::env::temp_dir().join(format!("dsh-media-test-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let path = root.join("image.png");
        tokio::fs::write(&path, b"png-bytes").await.unwrap();
        let fs = LocalMediaFileSystem;
        let response = follow(request(path.to_str().unwrap(), "GET"), &fs).await;
        assert_eq!(response.status, 200);
        assert_eq!(response.body.as_deref(), Some(&b"png-bytes"[..]));
        assert_eq!(response.headers.get("Content-Type").unwrap(), "image/png");
        assert_eq!(
            response.headers.get("Cache-Control").unwrap(),
            "private, max-age=31536000, immutable"
        );
        assert_eq!(
            response.headers.get("Content-Security-Policy").unwrap(),
            "sandbox; default-src 'none'"
        );
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    #[tokio::test]
    async fn rejects_malformed_missing_directory_and_head_has_null_body() {
        let root = std::env::temp_dir().join(format!("dsh-media-test-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let fs = LocalMediaFileSystem;
        assert_eq!(
            serve_file(&request("relative.png", "GET"), &fs, 1)
                .await
                .unwrap()
                .status,
            400
        );
        assert_eq!(
            serve_file(
                &request(root.join("missing").to_str().unwrap(), "GET"),
                &fs,
                1
            )
            .await
            .unwrap()
            .status,
            404
        );
        let directory = serve_file(&request(root.to_str().unwrap(), "GET"), &fs, 1)
            .await
            .unwrap();
        assert_eq!(directory.status, 403);
        let head = follow(request(root.to_str().unwrap(), "HEAD"), &fs).await;
        assert!(head.body.is_none());
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    #[test]
    fn query_pairs_decode_and_versioned_location_preserves_order() {
        assert_eq!(
            super::versioned_location("/tmp/a b.png", "v:1"),
            "?path=%2Ftmp%2Fa+b.png&v=v%3A1"
        );
    }
}
