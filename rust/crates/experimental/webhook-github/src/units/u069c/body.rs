//! Bounded raw HTTP body intake for GitHub signature verification.

use std::collections::VecDeque;
use std::fmt;

use dsh_prelude::bytes::Bytes;

/// Highest `Number.MAX_SAFE_INTEGER` accepted by the TypeScript configuration schema.
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const MAX_SAFE_INTEGER_TEXT: &str = "9007199254740991";

/// HTTP statuses the oracle can intentionally return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebhookHttpStatus {
    BadRequest,
    Unauthorized,
    MethodNotAllowed,
    ContentTooLarge,
    UnsupportedMediaType,
    ServiceUnavailable,
}

impl WebhookHttpStatus {
    /// Numeric wire status.
    pub fn code(self) -> u16 {
        match self {
            Self::BadRequest => 400,
            Self::Unauthorized => 401,
            Self::MethodNotAllowed => 405,
            Self::ContentTooLarge => 413,
            Self::UnsupportedMediaType => 415,
            Self::ServiceUnavailable => 503,
        }
    }
}

/// HTTP refusal whose message is safe to return without request data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookHttpError {
    status: WebhookHttpStatus,
    message: String,
}

impl WebhookHttpError {
    /// Error class name exposed by the TypeScript oracle.
    pub const NAME: &'static str = "WebhookHttpError";

    /// Construct one refusal with a response-safe message.
    pub fn new(status: WebhookHttpStatus, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    /// Error class name exposed by the TypeScript oracle.
    pub fn name(&self) -> &'static str {
        Self::NAME
    }

    /// Numeric wire status.
    pub fn status(&self) -> u16 {
        self.status.code()
    }

    /// Response-safe plain-text message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for WebhookHttpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for WebhookHttpError {}

/// One transport-owned body stream failure. Details are intentionally opaque because the oracle
/// normalizes every stream failure to `request body was aborted`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyReadError;

impl fmt::Display for BodyReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("body stream failed")
    }
}

impl std::error::Error for BodyReadError {}

/// Narrow transport abstraction for an incoming request body.
///
/// INTEGRATION POINT (`dsh-host-webserver`, unit `u007c`): implement this over the real HTTP body.
/// `next_chunk` yields exactly the transport chunks; `resume` starts the transport's discard/drain
/// behavior (Node's `request.resume()` equivalent); `complete` reports whether EOF represented a
/// complete framed body. Implementations must not concatenate or decode chunks.
#[dsh_prelude::async_trait]
pub trait WebhookBodyReader: Send {
    /// Read the next raw chunk, a stream failure, or EOF.
    async fn next_chunk(&mut self) -> Option<Result<Bytes, BodyReadError>>;
    /// Discard the remainder of the body so the connection can close or be reused cleanly.
    fn resume(&mut self);
    /// Whether the stream reached complete framed EOF.
    fn complete(&self) -> bool;
}

/// In-memory body reader used by tests and by transports that already expose bounded chunks.
pub struct MemoryBodyReader {
    chunks: VecDeque<Result<Bytes, BodyReadError>>,
    complete: bool,
    resumed: bool,
}

impl MemoryBodyReader {
    /// Construct one complete reader from raw chunks.
    pub fn complete<I, T>(chunks: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<Bytes>,
    {
        Self::new(chunks.into_iter().map(|chunk| Ok(chunk.into())), true)
    }

    /// Construct a reader with explicit chunks and completion state.
    pub fn new(
        chunks: impl IntoIterator<Item = Result<Bytes, BodyReadError>>,
        complete: bool,
    ) -> Self {
        Self {
            chunks: chunks.into_iter().collect(),
            complete,
            resumed: false,
        }
    }

    /// Whether [`WebhookBodyReader::resume`] was requested.
    pub fn resumed(&self) -> bool {
        self.resumed
    }
}

#[dsh_prelude::async_trait]
impl WebhookBodyReader for MemoryBodyReader {
    async fn next_chunk(&mut self) -> Option<Result<Bytes, BodyReadError>> {
        self.chunks.pop_front()
    }

    fn resume(&mut self) {
        self.resumed = true;
        self.chunks.clear();
    }

    fn complete(&self) -> bool {
        self.complete
    }
}

fn too_large() -> WebhookHttpError {
    WebhookHttpError::new(
        WebhookHttpStatus::ContentTooLarge,
        "request body is too large",
    )
}

/// Parse a decimal Content-Length or reject an ambiguous header.
fn content_length(value: Option<&str>) -> Result<Option<u64>, WebhookHttpError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let valid = !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'));
    if !valid {
        return Err(WebhookHttpError::new(
            WebhookHttpStatus::BadRequest,
            "invalid Content-Length",
        ));
    }
    if value.len() > MAX_SAFE_INTEGER_TEXT.len()
        || (value.len() == MAX_SAFE_INTEGER_TEXT.len() && value > MAX_SAFE_INTEGER_TEXT)
    {
        return Err(too_large());
    }
    Ok(Some(value.parse::<u64>().unwrap_or(MAX_SAFE_INTEGER)))
}

/// Read one request body as exact, bounded UTF-8 text.
///
/// This mirrors `readBoundedUtf8Body`: an oversized declared length is refused before consumption,
/// a streamed overrun is detected at the first byte beyond the cap, stream errors and incomplete EOF
/// are indistinguishable aborts, and UTF-8 decoding is fatal.
pub async fn read_bounded_utf8_body(
    reader: &mut dyn WebhookBodyReader,
    declared_content_length: Option<&str>,
    max_body_bytes: u64,
) -> Result<String, WebhookHttpError> {
    if let Some(declared) = content_length(declared_content_length)?
        && declared > max_body_bytes
    {
        reader.resume();
        return Err(too_large());
    }

    let mut chunks = Vec::new();
    let mut size = 0u64;
    while let Some(chunk) = reader.next_chunk().await {
        let chunk = chunk.map_err(|_stream_failure| {
            WebhookHttpError::new(WebhookHttpStatus::BadRequest, "request body was aborted")
        })?;
        size = size.saturating_add(chunk.len() as u64);
        if size > max_body_bytes {
            reader.resume();
            return Err(too_large());
        }
        chunks.push(chunk);
    }
    if !reader.complete() {
        return Err(WebhookHttpError::new(
            WebhookHttpStatus::BadRequest,
            "request body was aborted",
        ));
    }

    let capacity = usize::try_from(size).unwrap_or(usize::MAX);
    let mut bytes = Vec::with_capacity(capacity);
    for chunk in chunks {
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_invalid_utf8| {
        WebhookHttpError::new(
            WebhookHttpStatus::BadRequest,
            "request body is not valid UTF-8",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accepts_absent_length_and_chunks() {
        let mut body =
            MemoryBodyReader::complete([Bytes::from_static(b"{"), Bytes::from_static(b"}")]);
        assert_eq!(
            read_bounded_utf8_body(&mut body, None, 2).await.unwrap(),
            "{}"
        );
    }

    #[tokio::test]
    async fn rejects_malformed_unsafe_and_oversized_lengths() {
        let mut malformed = MemoryBodyReader::complete(Vec::<Bytes>::new());
        assert_eq!(
            read_bounded_utf8_body(&mut malformed, Some("01"), 10)
                .await
                .unwrap_err()
                .status(),
            400
        );

        let mut unsafe_length = MemoryBodyReader::complete(Vec::<Bytes>::new());
        assert_eq!(
            read_bounded_utf8_body(
                &mut unsafe_length,
                Some("999999999999999999999"),
                MAX_SAFE_INTEGER,
            )
            .await
            .unwrap_err()
            .status(),
            413
        );

        let mut oversized = MemoryBodyReader::complete(Vec::<Bytes>::new());
        assert_eq!(
            read_bounded_utf8_body(&mut oversized, Some("3"), 2)
                .await
                .unwrap_err()
                .status(),
            413
        );
        assert!(oversized.resumed());
    }

    #[tokio::test]
    async fn rejects_stream_overrun_abort_incomplete_and_invalid_utf8() {
        let mut overrun =
            MemoryBodyReader::complete([Bytes::from_static(b"ab"), Bytes::from_static(b"c")]);
        assert_eq!(
            read_bounded_utf8_body(&mut overrun, None, 2)
                .await
                .unwrap_err()
                .status(),
            413
        );
        assert!(overrun.resumed());

        let mut failed = MemoryBodyReader::new([Err(BodyReadError)], true);
        assert_eq!(
            read_bounded_utf8_body(&mut failed, None, 10)
                .await
                .unwrap_err()
                .message(),
            "request body was aborted"
        );

        let mut incomplete = MemoryBodyReader::new([Ok(Bytes::new())], false);
        assert_eq!(
            read_bounded_utf8_body(&mut incomplete, None, 10)
                .await
                .unwrap_err()
                .message(),
            "request body was aborted"
        );

        let mut invalid = MemoryBodyReader::complete([Bytes::from_static(&[0xff])]);
        assert_eq!(
            read_bounded_utf8_body(&mut invalid, None, 1)
                .await
                .unwrap_err()
                .message(),
            "request body is not valid UTF-8"
        );
    }
}
