//! Trusted-window original-file operations.
//!
//! Native download/clipboard integration is split into policy (here) and OS/webview adapters.
//! No renderer-supplied path is ever accepted; the adapter supplies only events and bytes.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::Value,
};
use dsh_util_file_drag::units::u067c::{DragFileName, resolve_drag_file_name};
use url::Url;

use super::login_shell_environment::{ProcessEnvironment, resolve_duration_ms};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub enum FileSaveMode {
    Download,
    SaveAs,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileSaveRequest {
    pub url: Url,
    pub name: Option<String>,
    pub media_type: Option<String>,
    pub mode: FileSaveMode,
}

/// Parse untrusted IPC input exactly as `saveRequest` does. URL syntax errors propagate as
/// unsupported input text rather than being confused with a malformed envelope.
pub fn save_request(value: &Value) -> Result<FileSaveRequest, String> {
    let invalid = || "Invalid file save request".to_string();
    let Some(object) = value.as_object() else {
        return Err(invalid());
    };
    let Some(raw_url) = object.get("url").and_then(Value::as_str) else {
        return Err(invalid());
    };
    if let Some(name) = object.get("name") {
        if !name.is_string() {
            return Err(invalid());
        }
    }
    if let Some(media_type) = object.get("mediaType") {
        if !media_type.is_string() {
            return Err(invalid());
        }
    }
    let mode = match object.get("mode").and_then(Value::as_str) {
        Some("download") => FileSaveMode::Download,
        Some("saveAs") => FileSaveMode::SaveAs,
        _ => return Err(invalid()),
    };
    let url = Url::parse(raw_url).map_err(|error| error.to_string())?;
    if !matches!(url.scheme(), "https" | "http" | "blob" | "data")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Unsupported file source".to_string());
    }
    Ok(FileSaveRequest {
        url,
        name: object
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string),
        media_type: object
            .get("mediaType")
            .and_then(Value::as_str)
            .map(str::to_string),
        mode,
    })
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub enum FileSaveResult {
    Cancelled,
    Requested,
    Saved { path: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileActionLimits {
    pub image_read_timeout_ms: u64,
    pub image_read_max_bytes: usize,
    pub download_timeout_ms: u64,
}

pub fn resolve_file_action_limits(env: &ProcessEnvironment) -> Result<FileActionLimits, String> {
    let max_bytes = match env.get("DSH_DESKTOP_IMAGE_READ_MAX_BYTES") {
        Some(raw) => raw.parse::<usize>().ok(),
        None => Some(64 * 1024 * 1024),
    };
    let Some(max_bytes) = max_bytes else {
        return Err("DSH_DESKTOP_IMAGE_READ_MAX_BYTES must be a positive integer".to_string());
    };
    if max_bytes < 1 {
        return Err("DSH_DESKTOP_IMAGE_READ_MAX_BYTES must be a positive integer".to_string());
    }
    Ok(FileActionLimits {
        image_read_timeout_ms: resolve_duration_ms(
            env,
            "DSH_DESKTOP_IMAGE_READ_TIMEOUT_MS",
            30_000,
        )?,
        image_read_max_bytes: max_bytes,
        download_timeout_ms: resolve_duration_ms(
            env,
            "DSH_DESKTOP_FILE_DOWNLOAD_TIMEOUT_MS",
            300_000,
        )?,
    })
}

/// Allocate the collision-free destination used for a direct download. The zero-length
/// reservation is created with create-new semantics and is returned only after successful creation.
pub fn reserve_download_destination(downloads: &Path, name: &str) -> std::io::Result<PathBuf> {
    let base = downloads.join(name);
    let extension = base
        .extension()
        .map(|value| value.to_string_lossy().into_owned());
    let stem = match &extension {
        Some(extension) => {
            let text = base.to_string_lossy();
            text[..text.len() - extension.len() - 1].to_string()
        }
        None => base.to_string_lossy().into_owned(),
    };
    for index in 0usize.. {
        let destination = match (&extension, index) {
            (Some(extension), 0) => format!("{stem}.{extension}"),
            (Some(extension), index) => format!("{stem} ({index}).{extension}"),
            (None, 0) => stem.clone(),
            (None, index) => format!("{stem} ({index})"),
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
        {
            Ok(_) => return Ok(PathBuf::from(destination)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

/// Resolve the export filename from download metadata and caller naming policy.
pub fn save_file_name(
    request_name: Option<&str>,
    item_filename: &str,
    item_mime: &str,
    request_media_type: Option<&str>,
) -> String {
    resolve_drag_file_name(&DragFileName {
        name: request_name
            .map(str::to_string)
            .or_else(|| Some(item_filename.to_string())),
        media_type: if item_mime.is_empty() {
            request_media_type.unwrap_or("").to_string()
        } else {
            item_mime.to_string()
        },
        output_extension: None,
    })
}

fn loopback_host(host: Option<&str>) -> bool {
    matches!(host, Some("localhost" | "127.0.0.1" | "::1" | "[::1]"))
}

/// Validate a clipboard original URL. The private application Host is forbidden even through
/// loopback aliases; credentials and non-HTTP schemes are forbidden.
pub fn checked_clipboard_image_url(value: &str, host_url: Option<&str>) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "Invalid image URL".to_string())?;
    let application = host_url.and_then(|host| Url::parse(host).ok());
    let application_host = application.as_ref().is_some_and(|application| {
        url.port_or_known_default() == application.port_or_known_default()
            && (url.host_str() == application.host_str() || loopback_host(url.host_str()))
    });
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || application_host
    {
        return Err("Invalid image URL".to_string());
    }
    Ok(url)
}

pub struct ImageFetchResponse {
    pub status: u16,
    pub location: Option<String>,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// HTTP carrier used by the native adapter. Implementations must send no credentials, use
/// `redirect: error`/manual semantics, no referrer, and enforce caller cancellation/deadline.
#[async_trait]
pub trait ClipboardImageTransport: Send + Sync {
    async fn fetch(&self, url: &Url, timeout_ms: u64) -> Result<ImageFetchResponse, String>;
}

/// Read an original image through at most 20 validated manual redirects and enforce the byte cap.
/// Transport adapters return a complete body because native HTTP stacks differ; the cap is still
/// enforced here before bytes cross the trust boundary.
pub async fn read_clipboard_image<T: ClipboardImageTransport + ?Sized>(
    transport: &T,
    initial: Url,
    host_url: Option<&str>,
    limits: FileActionLimits,
) -> Result<(Vec<u8>, String), String> {
    let mut url = initial;
    for redirects in 0..=20usize {
        let response = transport.fetch(&url, limits.image_read_timeout_ms).await?;
        if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            if redirects >= 20 {
                return Err("Invalid image redirect".to_string());
            }
            let Some(location) = response.location else {
                return Err("Invalid image redirect".to_string());
            };
            let resolved = url
                .join(&location)
                .map_err(|_| "Invalid image redirect".to_string())?;
            url = checked_clipboard_image_url(resolved.as_str(), host_url)?;
            continue;
        }
        if !(200..300).contains(&response.status) {
            return Err("Original image unavailable".to_string());
        }
        if response.body.len() > limits.image_read_max_bytes {
            return Err("Original image exceeds the download limit".to_string());
        }
        return Ok((response.body, response.content_type));
    }
    Err("Invalid image redirect".to_string())
}

/// State transition when a download reaches Chromium's terminal `done` event.
pub fn download_done_result(
    completed: bool,
    cancelled: bool,
    save_path: String,
) -> Result<FileSaveResult, String> {
    if completed {
        Ok(FileSaveResult::Saved { path: save_path })
    } else if cancelled {
        Ok(FileSaveResult::Cancelled)
    } else {
        Err("File download interrupted".to_string())
    }
}

pub type PendingDownloads = HashMap<String, FileSaveRequest>;

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_save_request_and_rejects_bad_sources() {
        let parsed = save_request(&json!({"url":"https://example.com/a","mode":"saveAs","name":"x.png","mediaType":"image/png"})).unwrap();
        assert_eq!(parsed.mode, FileSaveMode::SaveAs);
        assert_eq!(parsed.name.as_deref(), Some("x.png"));
        assert_eq!(
            save_request(&json!({"url":"ftp://example.com/a","mode":"download"})).unwrap_err(),
            "Unsupported file source"
        );
        assert_eq!(
            save_request(&json!({"url":"https://u@example.com/a","mode":"download"})).unwrap_err(),
            "Unsupported file source"
        );
        assert_eq!(
            save_request(&json!({"url":"https://example.com/a","mode":"open"})).unwrap_err(),
            "Invalid file save request"
        );
    }

    #[test]
    fn validates_clipboard_url_and_excludes_private_host() {
        assert!(
            checked_clipboard_image_url(
                "https://example.com/image.png",
                Some("http://127.0.0.1:3000")
            )
            .is_ok()
        );
        assert_eq!(
            checked_clipboard_image_url(
                "http://localhost:3000/image.png",
                Some("http://127.0.0.1:3000")
            )
            .unwrap_err(),
            "Invalid image URL"
        );
        assert!(checked_clipboard_image_url("blob:https://example.com/x", None).is_err());
    }

    #[test]
    fn destination_suffixes_collision_counts() {
        let root =
            std::env::temp_dir().join(format!("dsh-file-action-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let first = reserve_download_destination(&root, "image.png").unwrap();
        let second = reserve_download_destination(&root, "image.png").unwrap();
        assert!(first.ends_with("image.png"));
        assert!(second.ends_with("image (1).png"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
