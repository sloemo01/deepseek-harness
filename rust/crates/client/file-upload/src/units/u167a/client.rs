//! Session-addressed native client upload runtime.
//!
//! The browser oracle chooses either a page-owned fetch hook or a dedicated Web
//! Worker.  Native Rust has no Web Worker or Blob object; the equivalent seams
//! are an injected [`FileUploadTransport`] and [`ReqwestUploadTransport`], whose
//! asynchronous streaming body performs the same nonblocking background upload
//! role inside a Tokio application.  Exact-byte uploads keep the oracle's
//! base64 Remote fallback.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use bytes::Bytes;
use futures::StreamExt;
use serde_json::Value;

use crate::units::u167a::error::{CancellationToken, RemoteError, RemoteResult};
use crate::units::u167a::protocol::FILE_UPLOAD_ROUTE;
use crate::units::u167a::stream::{ByteStream, byte_stream_from_bytes};
use crate::units::u167a::types::{
    AttachmentId, EncodedFileUploadRequest, FileAttachmentRef, FileUploadReceiptId,
    FileUploadValue, ImageAttachmentRef, ImageDimensions, ImageMediaType, ImageUploadValue,
    SessionId,
};

/// Monotone byte progress reported while a body is consumed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileUploadProgress {
    pub loaded: u64,
    pub total: Option<u64>,
}

pub type ProgressCallback = Arc<dyn Fn(FileUploadProgress) + Send + Sync>;

/// Raw request body accepted by the background carrier.  `Blob` is owned bytes
/// with a known total; `Stream` is one-shot and has no known total.
pub enum FileUploadBody {
    Blob(Bytes),
    Stream(ByteStream),
}

/// Data accepted by the Session-addressed upload operation.
pub enum UploadData {
    Blob(Bytes),
    ExactBytes(Bytes),
    Stream(ByteStream),
}

/// One raw background upload request.
pub struct FileUploadRequest {
    /// Document/app-relative upload route, query string included.
    pub path: String,
    pub body: FileUploadBody,
    pub headers: BTreeMap<String, String>,
    pub signal: Option<CancellationToken>,
    pub on_progress: Option<ProgressCallback>,
}

/// Raw response needed by the upload result parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileUploadResponse {
    pub status: u16,
    pub body: String,
}

/// Transport seam corresponding to the browser page hook / background worker.
#[async_trait]
pub trait FileUploadTransport: Send + Sync {
    async fn post(
        &self,
        request: FileUploadRequest,
    ) -> Result<FileUploadResponse, FileUploadClientError>;
}

/// Remote fallback seam for exact bytes.
#[async_trait]
pub trait FileUploadRemoteFacade: Send + Sync {
    async fn upload(
        &self,
        session_id: SessionId,
        request: EncodedFileUploadRequest,
        signal: Option<CancellationToken>,
    ) -> RemoteResult<FileUploadValue>;
}

/// Client transport or malformed-result failure.  Business failures remain
/// values inside [`RemoteResult`], matching the TypeScript promise behavior.
#[derive(Clone, Debug, PartialEq)]
pub enum FileUploadClientError {
    Transport(String),
    InvalidResult(&'static str),
}

impl FileUploadClientError {
    pub fn transport(error: impl fmt::Display) -> Self {
        Self::Transport(error.to_string())
    }

    fn abort() -> Self {
        Self::Transport("AbortError: The operation was aborted.".to_owned())
    }
}

impl fmt::Display for FileUploadClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(message) => f.write_str(message),
            Self::InvalidResult(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for FileUploadClientError {}

/// The outer `Err` is a transport/malformed-response rejection; the inner
/// `RemoteResult` is the serialized business result returned by HTTP 200.
pub type ClientUploadResult<T> = Result<RemoteResult<T>, FileUploadClientError>;

/// Session-addressed upload service.
pub struct FileUploadRuntime {
    remote: Arc<dyn FileUploadRemoteFacade>,
    transport: Arc<dyn FileUploadTransport>,
}

impl FileUploadRuntime {
    pub fn new(
        remote: Arc<dyn FileUploadRemoteFacade>,
        transport: Arc<dyn FileUploadTransport>,
    ) -> Self {
        Self { remote, transport }
    }

    /// Post one body with the configured carrier.
    pub async fn post(
        &self,
        request: FileUploadRequest,
    ) -> Result<FileUploadResponse, FileUploadClientError> {
        self.transport.post(request).await
    }

    /// Store one file for a Session.  Owned opaque bytes and streams use the
    /// raw background route; exact bytes use the base64 Remote fallback.
    pub async fn upload(
        &self,
        session_id: SessionId,
        data: UploadData,
        name: Option<String>,
        signal: Option<CancellationToken>,
        on_progress: Option<ProgressCallback>,
    ) -> ClientUploadResult<FileUploadValue> {
        let body = match data {
            UploadData::ExactBytes(bytes) => {
                let result = self
                    .remote
                    .upload(
                        session_id,
                        EncodedFileUploadRequest {
                            data: BASE64.encode(bytes),
                            name,
                        },
                        signal,
                    )
                    .await;
                return Ok(result);
            }
            UploadData::Blob(bytes) => FileUploadBody::Blob(bytes),
            UploadData::Stream(stream) => FileUploadBody::Stream(stream),
        };
        let mut query = vec![("sessionId".to_owned(), session_id.to_string())];
        if let Some(name) = name {
            query.push(("name".to_owned(), name));
        }
        let body = self
            .post_raw(&encode_query(&query), body, signal, on_progress)
            .await?;
        parse_upload_result::<FileUploadValue>(&body)
    }

    /// Store one prompt image for a Session through the raw background carrier.
    pub async fn upload_image(
        &self,
        session_id: SessionId,
        data: Bytes,
        media_type: ImageMediaType,
        name: Option<String>,
        signal: Option<CancellationToken>,
        on_progress: Option<ProgressCallback>,
    ) -> ClientUploadResult<ImageUploadValue> {
        let mut query = vec![
            ("sessionId".to_owned(), session_id.to_string()),
            ("mediaType".to_owned(), media_type.as_str().to_owned()),
        ];
        if let Some(name) = name {
            query.push(("name".to_owned(), name));
        }
        let body = self
            .post_raw(
                &encode_query(&query),
                FileUploadBody::Blob(data),
                signal,
                on_progress,
            )
            .await?;
        parse_upload_result::<ImageUploadValue>(&body)
    }

    /// Post one raw body; a non-200 status is a transport failure.
    async fn post_raw(
        &self,
        query: &str,
        body: FileUploadBody,
        signal: Option<CancellationToken>,
        on_progress: Option<ProgressCallback>,
    ) -> Result<String, FileUploadClientError> {
        let mut headers = BTreeMap::new();
        headers.insert(
            "content-type".to_owned(),
            "application/octet-stream".to_owned(),
        );
        let response = self
            .post(FileUploadRequest {
                path: format!("{FILE_UPLOAD_ROUTE}?{query}"),
                body,
                headers,
                signal,
                on_progress,
            })
            .await?;
        if response.status != 200 {
            return Err(FileUploadClientError::Transport(format!(
                "file upload transport failed with HTTP {}",
                response.status
            )));
        }
        Ok(response.body)
    }
}

/// Native Reqwest carrier.  `base_url` plays the role of `document.baseURI`;
/// integration must supply the application base when routes remain relative.
/// Cookie and authentication state are owned by the injected client in native
/// integration, matching the browser oracle's credentials carrier role rather
/// than recreating browser cookie policy inside this package.
pub struct ReqwestUploadTransport {
    client: reqwest::Client,
    base_url: reqwest::Url,
}

impl ReqwestUploadTransport {
    pub fn new(base_url: reqwest::Url) -> Self {
        Self {
            client: reqwest::Client::new(),
            base_url,
        }
    }

    pub fn from_client(client: reqwest::Client, base_url: reqwest::Url) -> Self {
        Self { client, base_url }
    }
}

#[async_trait]
impl FileUploadTransport for ReqwestUploadTransport {
    async fn post(
        &self,
        request: FileUploadRequest,
    ) -> Result<FileUploadResponse, FileUploadClientError> {
        if request
            .signal
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            return Err(FileUploadClientError::abort());
        }
        let url = self
            .base_url
            .join(&request.path)
            .map_err(FileUploadClientError::transport)?;
        let mut headers = reqwest::header::HeaderMap::new();
        for (name, value) in &request.headers {
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(FileUploadClientError::transport)?;
            let value = reqwest::header::HeaderValue::from_str(value)
                .map_err(FileUploadClientError::transport)?;
            headers.insert(name, value);
        }

        let (stream, total) = match request.body {
            FileUploadBody::Blob(bytes) => {
                let total = bytes.len() as u64;
                (byte_stream_from_bytes(bytes), Some(total))
            }
            FileUploadBody::Stream(stream) => (stream, None),
        };
        let stream = report_progress(stream, request.on_progress, total);
        let body = reqwest::Body::wrap_stream(stream.map(|item| {
            item.map_err(|error| -> Box<dyn std::error::Error + Send + Sync> { Box::new(error) })
        }));
        let send = self.client.post(url).headers(headers).body(body).send();
        let response = if let Some(signal) = request.signal {
            tokio::select! {
                response = send => response.map_err(FileUploadClientError::transport)?,
                () = signal.cancelled() => return Err(FileUploadClientError::abort()),
            }
        } else {
            send.await.map_err(FileUploadClientError::transport)?
        };
        let status = response.status().as_u16();
        let body = response
            .text()
            .await
            .map_err(FileUploadClientError::transport)?;
        Ok(FileUploadResponse { status, body })
    }
}

fn report_progress(
    stream: ByteStream,
    on_progress: Option<ProgressCallback>,
    total: Option<u64>,
) -> ByteStream {
    let Some(on_progress) = on_progress else {
        return stream;
    };
    let mut loaded = 0_u64;
    Box::pin(stream.map(move |item| {
        item.map(|chunk| {
            loaded = loaded.saturating_add(chunk.len() as u64);
            on_progress(FileUploadProgress { loaded, total });
            chunk
        })
    }))
}

/// application/x-www-form-urlencoded serialization used by `URLSearchParams`:
/// space is `+`, alphanumerics plus `*`, `-`, `.`, `_` are literal, and every
/// other UTF-8 byte is uppercase percent-encoded.
pub fn encode_query(entries: &[(String, String)]) -> String {
    fn component(value: &str) -> String {
        let mut encoded = String::new();
        for byte in value.as_bytes() {
            match *byte {
                b' ' => encoded.push('+'),
                b'*' | b'-' | b'.' | b'_' | b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => {
                    encoded.push(char::from(*byte))
                }
                _ => encoded.push_str(&format!("%{byte:02X}")),
            }
        }
        encoded
    }
    entries
        .iter()
        .map(|(name, value)| format!("{}={}", component(name), component(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn parse_upload_result<T>(body: &str) -> Result<RemoteResult<T>, FileUploadClientError>
where
    T: UploadValueParse,
{
    let value: Value = serde_json::from_str(body)
        .map_err(|error| FileUploadClientError::Transport(error.to_string()))?;
    let Some(object) = value.as_object() else {
        return Err(invalid("file upload transport returned an invalid result"));
    };
    let Some(ok) = object.get("ok").and_then(Value::as_bool) else {
        return Err(invalid("file upload transport returned an invalid result"));
    };
    if !ok {
        let error = object
            .get("error")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("file upload transport returned an invalid failure"))?;
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("file upload transport returned an invalid failure"))?;
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("file upload transport returned an invalid failure"))?;
        let details = error
            .get("details")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid("file upload transport returned an invalid failure"))?;
        return Ok(Err(RemoteError::new(code, message, details.clone())));
    }
    let value = object
        .get("value")
        .ok_or_else(|| invalid(T::INVALID_MESSAGE))?;
    T::parse(value).map(Ok)
}

fn invalid(message: &'static str) -> FileUploadClientError {
    FileUploadClientError::InvalidResult(message)
}

trait UploadValueParse: Sized {
    const INVALID_MESSAGE: &'static str;
    fn parse(value: &Value) -> Result<Self, FileUploadClientError>;
}

impl UploadValueParse for FileUploadValue {
    const INVALID_MESSAGE: &'static str = "file upload transport returned an invalid receipt";

    fn parse(value: &Value) -> Result<Self, FileUploadClientError> {
        let object = value
            .as_object()
            .ok_or_else(|| invalid(Self::INVALID_MESSAGE))?;
        let receipt_id = string_field(object, "receiptId", Self::INVALID_MESSAGE)?;
        let file = object
            .get("file")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid(Self::INVALID_MESSAGE))?;
        let attachment_id = string_field(file, "attachmentId", Self::INVALID_MESSAGE)?;
        let name = string_field(file, "name", Self::INVALID_MESSAGE)?;
        let bytes = nonnegative_integer_field(file, "bytes", Self::INVALID_MESSAGE)?;
        Ok(Self {
            receipt_id: FileUploadReceiptId::new(receipt_id),
            file: FileAttachmentRef {
                attachment_id: AttachmentId::new(attachment_id),
                name,
                bytes,
            },
        })
    }
}

impl UploadValueParse for ImageUploadValue {
    const INVALID_MESSAGE: &'static str = "file upload transport returned an invalid image receipt";

    fn parse(value: &Value) -> Result<Self, FileUploadClientError> {
        let object = value
            .as_object()
            .ok_or_else(|| invalid(Self::INVALID_MESSAGE))?;
        let receipt_id = string_field(object, "receiptId", Self::INVALID_MESSAGE)?;
        let image = object
            .get("image")
            .and_then(Value::as_object)
            .ok_or_else(|| invalid(Self::INVALID_MESSAGE))?;
        let attachment_id = string_field(image, "attachmentId", Self::INVALID_MESSAGE)?;
        let media_type = image
            .get("mediaType")
            .and_then(Value::as_str)
            .and_then(ImageMediaType::parse)
            .ok_or_else(|| invalid(Self::INVALID_MESSAGE))?;
        let bytes = nonnegative_integer_field(image, "bytes", Self::INVALID_MESSAGE)?;
        let width = nonnegative_integer_field(image, "width", Self::INVALID_MESSAGE)?;
        let height = nonnegative_integer_field(image, "height", Self::INVALID_MESSAGE)?;
        let name = match image.get("name") {
            None => None,
            Some(Value::String(name)) => Some(name.clone()),
            _ => return Err(invalid(Self::INVALID_MESSAGE)),
        };
        let original_dimensions = match image.get("originalDimensions") {
            None => None,
            Some(Value::Object(dimensions)) => Some(ImageDimensions {
                width: nonnegative_integer_field(dimensions, "width", Self::INVALID_MESSAGE)?,
                height: nonnegative_integer_field(dimensions, "height", Self::INVALID_MESSAGE)?,
            }),
            _ => return Err(invalid(Self::INVALID_MESSAGE)),
        };
        Ok(Self {
            receipt_id: FileUploadReceiptId::new(receipt_id),
            image: ImageAttachmentRef {
                attachment_id: AttachmentId::new(attachment_id),
                media_type,
                bytes,
                width,
                height,
                name,
                original_dimensions,
            },
        })
    }
}

fn string_field(
    object: &serde_json::Map<String, Value>,
    name: &str,
    message: &'static str,
) -> Result<String, FileUploadClientError> {
    object
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| invalid(message))
}

fn nonnegative_integer_field(
    object: &serde_json::Map<String, Value>,
    name: &str,
    message: &'static str,
) -> Result<u64, FileUploadClientError> {
    let value = object.get(name).ok_or_else(|| invalid(message))?;
    let number = value.as_u64().ok_or_else(|| invalid(message))?;
    // The oracle requires a JavaScript safe integer.
    if number > 9_007_199_254_740_991 {
        return Err(invalid(message));
    }
    Ok(number)
}

/// Inherent helper retained for integration tests and adapters that receive a
/// body through the raw transport rather than through `upload`/`uploadImage`.
pub fn parse_file_upload_response(body: &str) -> ClientUploadResult<FileUploadValue> {
    parse_upload_result::<FileUploadValue>(body)
}

/// Image variant of [`parse_file_upload_response`].
pub fn parse_image_upload_response(body: &str) -> ClientUploadResult<ImageUploadValue> {
    parse_upload_result::<ImageUploadValue>(body)
}
