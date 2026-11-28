//! Authenticated raw-byte upload route registered on the Connection fetch registry.
//!
//! This module is transport-neutral Rust: the Connection owner adapts its HTTP
//! request/response types to these narrow structs, while all oracle-visible
//! validation, streaming order, error classification, headers, and JSON shapes
//! are implemented here.

use std::collections::BTreeMap;

use serde_json::json;

use crate::units::u167a::error::CancellationToken;
use crate::units::u167a::host::{
    FileUploadIntake, HostUploadError, UploadImageStreamRequest, UploadStreamRequest,
};
use crate::units::u167a::stream::ByteStream;
use crate::units::u167a::types::SessionId;

/// Transport-neutral streaming HTTP request consumed by the route.
pub struct UploadHttpRequest {
    pub method: String,
    /// Absolute request URL.  Connection adapters must perform URL parsing at
    /// their boundary, just as the TypeScript `Request` constructor does.
    pub url: reqwest::Url,
    /// Header names are normalized to lowercase when inserted.
    pub headers: BTreeMap<String, String>,
    pub body: ByteStream,
    pub signal: Option<CancellationToken>,
}

impl UploadHttpRequest {
    pub fn new(method: impl Into<String>, url: reqwest::Url, body: ByteStream) -> Self {
        Self {
            method: method.into(),
            url,
            headers: BTreeMap::new(),
            body,
            signal: None,
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.insert(name.to_ascii_lowercase(), value.into());
        self
    }

    pub fn with_signal(mut self, signal: CancellationToken) -> Self {
        self.signal = Some(signal);
        self
    }
}

/// Transport-neutral HTTP response produced by the route.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl UploadHttpResponse {
    fn text(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: BTreeMap::new(),
            body: body.to_owned(),
        }
    }
}

/// Handle one authenticated raw-byte upload.  A `mediaType` query parameter
/// stages the body as a prompt image; without it the body is stored verbatim.
pub async fn handle_file_upload_http<S>(
    service: &S,
    request: UploadHttpRequest,
) -> UploadHttpResponse
where
    S: FileUploadIntake + ?Sized,
{
    if request.method != "POST" {
        let mut response = UploadHttpResponse::text(405, "");
        response
            .headers
            .insert("allow".to_owned(), "POST".to_owned());
        return response;
    }
    let media_type = request
        .headers
        .get("content-type")
        .and_then(|value| value.split(';').next())
        .map(str::trim)
        .map(str::to_ascii_lowercase);
    if media_type.as_deref() != Some("application/octet-stream") {
        return UploadHttpResponse::text(415, "content type must be application/octet-stream");
    }

    let query_value = |name: &str| {
        request
            .url
            .query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let Some(session_id) = query_value("sessionId").filter(|value| !value.is_empty()) else {
        return UploadHttpResponse::text(400, "sessionId is required");
    };
    let name = query_value("name");
    let image_media_type = query_value("mediaType");
    let session_id = SessionId::new(session_id);

    let result = if let Some(media_type) = image_media_type {
        service
            .upload_image_stream(UploadImageStreamRequest {
                session_id,
                data: request.body,
                media_type,
                signal: request.signal,
                name,
            })
            .await
            .map(|value| {
                serde_json::to_value(value).expect("file upload receipt serialization cannot fail")
            })
    } else {
        service
            .upload_stream(UploadStreamRequest {
                session_id,
                data: request.body,
                signal: request.signal,
                name,
            })
            .await
            .map(|value| {
                serde_json::to_value(value).expect("file upload receipt serialization cannot fail")
            })
    };

    let body = match result {
        Ok(value) => json!({ "ok": true, "value": value }),
        Err(error) => {
            let (code, message, details) = match &error {
                HostUploadError::Remote(remote) => (
                    remote.code.clone(),
                    remote.message.clone(),
                    serde_json::Value::Object(remote.details.clone()),
                ),
                HostUploadError::Exception(message) => {
                    ("gateway/internal".to_owned(), message.clone(), json!({}))
                }
            };
            json!({
                "ok": false,
                "error": {
                    "code": code,
                    "message": message,
                    "details": details,
                }
            })
        }
    };

    let mut headers = BTreeMap::new();
    headers.insert(
        "content-type".to_owned(),
        "application/json; charset=utf-8".to_owned(),
    );
    headers.insert("cache-control".to_owned(), "no-store".to_owned());
    UploadHttpResponse {
        status: 200,
        headers,
        body: body.to_string(),
    }
}
