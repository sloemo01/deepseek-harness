//! Shared file-action types, cancellation, and narrow platform capability facades.

use std::fmt;
use std::sync::Arc;

use dsh_prelude::anyhow;
use dsh_prelude::futures::future::LocalBoxFuture;
use dsh_prelude::thiserror::Error;
use dsh_prelude::tokio::sync::watch;

/// One-way cancellation shared by a caller and its asynchronous source reads.
///
/// This mirrors the oracle's `AbortSignal`: cancellation is permanent, and work
/// observes it at the same settlement points as the TypeScript implementation.
#[derive(Clone)]
pub struct Cancellation(watch::Sender<bool>);

impl Default for Cancellation {
    fn default() -> Self {
        Self(watch::channel(false).0)
    }
}

impl Cancellation {
    /// Cancel pending work; cancellation is not reversible.
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    /// Resolve once cancellation has been requested.
    pub async fn cancelled(&self) {
        let mut receiver = self.0.subscribe();
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }

    /// Whether cancellation has already been requested.
    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }
}

/// Original bytes and their normalized MIME type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceBytes {
    pub bytes: Arc<[u8]>,
    pub media_type: String,
}

impl SourceBytes {
    pub fn new(bytes: impl Into<Vec<u8>>, media_type: impl AsRef<str>) -> Self {
        Self {
            bytes: Arc::from(bytes.into()),
            media_type: normalize_blob_type(media_type.as_ref()),
        }
    }
}

/// Browser `Blob` type normalization: printable ASCII is lowercased and any
/// non-printable or non-ASCII input produces an empty type.
pub fn normalize_blob_type(value: &str) -> String {
    if value.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        value.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// Callback through the resource owner's authorized carrier.
pub type SourceReader =
    Arc<dyn Fn(Cancellation) -> LocalBoxFuture<'static, Result<SourceBytes, FileActionError>>>;

/// Original content. `url` identifies the original, never a resized preview.
#[derive(Clone)]
pub struct FileActionSource {
    pub url: String,
    /// Read through the owner's authorized carrier when `url` is not directly fetchable.
    pub read: Option<SourceReader>,
    pub name: Option<String>,
    pub media_type: Option<String>,
}

impl fmt::Debug for FileActionSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileActionSource")
            .field("url", &self.url)
            .field("read", &self.read.as_ref().map(|_| "<authorized reader>"))
            .field("name", &self.name)
            .field("media_type", &self.media_type)
            .finish()
    }
}

/// Explicit save destination policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SaveMode {
    Download,
    SaveAs,
}

impl SaveMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Download => "download",
            Self::SaveAs => "saveAs",
        }
    }
}

/// Result of an explicit save gesture. Only native completion supplies a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileSaveResult {
    Cancelled,
    Requested,
    Saved { path: String },
}

/// Native save input. `Bytes` is the native analogue of the oracle's temporary
/// blob URL: it is a short-lived original-byte copy that is never persisted by
/// this unit. `Url` remains the original captured URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeSaveContent {
    Url(String),
    Bytes(SourceBytes),
}

/// Desktop save request corresponding to the trusted TypeScript bridge call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeSaveRequest {
    pub content: NativeSaveContent,
    pub name: Option<String>,
    pub media_type: Option<String>,
    pub mode: SaveMode,
}

/// Desktop-owned operations exposed only to the trusted application frame.
///
/// Cross-lane facade: the desktop shell owner implements this interface. The
/// shell must not trust paths supplied by callers; it owns destination selection,
/// download completion, and credentialess cross-origin clipboard reads.
pub trait DesktopFileActions {
    fn save(
        &self,
        request: NativeSaveRequest,
    ) -> LocalBoxFuture<'static, Result<FileSaveResult, FileActionError>>;

    /// Read cross-origin HTTP(S) original bytes without credentials.
    fn read_clipboard_image(
        &self,
        url: String,
    ) -> LocalBoxFuture<'static, Result<SourceBytes, FileActionError>>;
}

/// Client transport used for same-origin or otherwise directly readable URLs.
///
/// Cross-lane facade: implementers enforce the product resource/authorization
/// policy. The supplied [`ReqwestSourceTransport`](crate::units::u166a::files::ReqwestSourceTransport)
/// implements the oracle's no-referrer public HTTP behavior; workspace resource
/// URLs normally arrive through `FileActionSource::read` instead.
pub trait SourceTransport {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        cancellation: Cancellation,
    ) -> LocalBoxFuture<'a, Result<SourceBytes, FileActionError>>;
}

/// Platform clipboard adapter for decoded pasteable PNG images.
///
/// Cross-lane/platform facade: GPUI and future browser-shell adapters implement
/// this narrow write. Keeping it outside the file-action model lets the same
/// source reading, decoding, cancellation and error ordering run on either UI.
pub trait ClipboardImageSink {
    fn write_png(&mut self, image: SourceBytes) -> Result<(), FileActionError>;
}

/// Browser-download-equivalent sink used when no desktop adapter is installed.
///
/// Cross-lane facade: the shell/download owner implements this as a download
/// request, not as a completed picker save. Consequently [`FileSaveResult::Requested`]
/// remains the only possible result and no destination path is fabricated.
pub trait DownloadSink {
    fn request_download(
        &self,
        name: String,
        content: SourceBytes,
    ) -> LocalBoxFuture<'static, Result<(), FileActionError>>;
}

/// Typed user-visible operation failures. Display strings intentionally match
/// the oracle where the oracle created an `Error` with a stable message.
#[derive(Debug, Error)]
pub enum FileActionError {
    #[error("File actions disposed")]
    Disposed,
    #[error("File operation cancelled")]
    Cancelled,
    #[error("Unsupported file source")]
    UnsupportedSource,
    #[error("Original file unavailable")]
    OriginalUnavailable,
    #[error("Save as requires Desktop")]
    SaveAsRequiresDesktop,
    #[error("Image conversion unavailable")]
    ImageConversionUnavailable,
    #[error("Image conversion failed")]
    ImageConversionFailed,
    #[error("File location unavailable")]
    FileLocationUnavailable,
    #[error("{0}")]
    Message(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl FileActionError {
    pub fn message(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}
