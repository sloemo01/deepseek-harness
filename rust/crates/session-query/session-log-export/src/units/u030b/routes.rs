//! Host route decisions for session-log export.
use crate::units::u030b::archive::{SessionLogZipEntry, session_log_zip_filename, write_zip};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportHttpResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub content_disposition: Option<String>,
    pub body: Vec<u8>,
}
pub fn markdown_route_response(markdown: Option<String>) -> ExportHttpResponse {
    match markdown {
        Some(markdown) => ExportHttpResponse {
            status: 200,
            content_type: "text/markdown; charset=utf-8",
            content_disposition: None,
            body: markdown.into_bytes(),
        },
        None => ExportHttpResponse {
            status: 404,
            content_type: "application/json; charset=utf-8",
            content_disposition: None,
            body: br#"{"error":"session not found"}"#.to_vec(),
        },
    }
}
pub fn zip_route_response(
    session_id: &str,
    entries: Option<Vec<SessionLogZipEntry>>,
) -> ExportHttpResponse {
    let Some(entries) = entries else {
        return ExportHttpResponse {
            status: 404,
            content_type: "application/json; charset=utf-8",
            content_disposition: None,
            body: br#"{"error":"session not found"}"#.to_vec(),
        };
    };
    match write_zip(&entries) {
        Ok(body) => ExportHttpResponse {
            status: 200,
            content_type: "application/zip",
            content_disposition: Some(format!(
                "attachment; filename=\"{}\"",
                session_log_zip_filename(session_id)
            )),
            body,
        },
        Err(error) => ExportHttpResponse {
            status: 500,
            content_type: "application/json; charset=utf-8",
            content_disposition: None,
            body: format!("{{\"error\":{}}}", serde_json::to_string(&error).unwrap()).into_bytes(),
        },
    }
}
pub fn dependencies_unavailable_response() -> ExportHttpResponse {
    ExportHttpResponse {
        status: 500,
        content_type: "application/json; charset=utf-8",
        content_disposition: None,
        body: br#"{"error":"session log export is unavailable"}"#.to_vec(),
    }
}
