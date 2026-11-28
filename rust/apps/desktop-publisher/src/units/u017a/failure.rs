use std::fmt;

use dsh_prelude::anyhow::Error;

use crate::units::u017a::types::{
    DesktopPublishError, DesktopPublishFailure, DesktopPurgeExecutionError,
};

const PUBLIC_CODES: &[&str] = &[
    "AccessDenied",
    "InternalError",
    "NoSuchBucket",
    "BadDigest",
    "SignatureDoesNotMatch",
    "RequestTimeout",
    "TimeoutError",
    "AbortError",
    "ECONNRESET",
    "ETIMEDOUT",
    "ENOTFOUND",
    "ENOSPC",
    "EACCES",
    "EPERM",
    "ENOENT",
];

/// Structured invalid-input error equivalent to a Zod validation failure.
#[derive(Debug)]
pub struct InvalidDataError {
    pub issues: Vec<(String, String)>,
    pub detail: Option<String>,
}

impl InvalidDataError {
    pub fn new(path: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            issues: vec![(path.into(), code.into())],
            detail: None,
        }
    }

    pub fn message(detail: impl Into<String>) -> Self {
        Self {
            issues: vec![("".to_string(), "custom".to_string())],
            detail: Some(detail.into()),
        }
    }
}

impl fmt::Display for InvalidDataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(detail) = &self.detail {
            f.write_str(detail)
        } else {
            f.write_str("invalid data")
        }
    }
}

impl std::error::Error for InvalidDataError {}

/// Deadline failure whose public diagnostic code is `TimeoutError`.
#[derive(Debug)]
pub struct CosOperationTimeoutError;

impl fmt::Display for CosOperationTimeoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("installed update: COS operation exceeded its deadline")
    }
}

impl std::error::Error for CosOperationTimeoutError {}

/// Credential-free coded failure crossing a filesystem, network, or provider boundary.
#[derive(Debug)]
pub struct CodedOperationError {
    pub code: String,
    pub status_code: Option<u16>,
    pub path: Option<String>,
    pub request_id: Option<String>,
    message: String,
}

impl CodedOperationError {
    pub fn new(code: impl Into<String>) -> Self {
        let code = code.into();
        Self {
            message: code.clone(),
            code,
            status_code: None,
            path: None,
            request_id: None,
        }
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status_code = Some(status);
        self
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }
}

impl fmt::Display for CodedOperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CodedOperationError {}

/// COS operation failure retaining only safe receipt fields for diagnostics.
#[derive(Debug)]
pub struct DesktopCosOperationError {
    pub operation: &'static str,
    pub failure: DesktopPublishFailure,
}

impl DesktopCosOperationError {
    pub fn new(operation: &'static str, cause: &Error) -> Self {
        let failure = desktop_publication_failure(cause, operation);
        let message = if failure.code == "AccessDenied" {
            format!(
                "AccessDenied. Check name/cos:{operation} permission and explicit deny rules for the selected bucket/object. Publication stopped; reconcile remote state before retrying."
            )
        } else {
            failure.message.clone()
        };
        Self {
            operation,
            failure: DesktopPublishFailure {
                phase: failure.phase,
                code: failure.code,
                message: format!("COS {operation}: {message}"),
                operation: Some(operation.to_string()),
                request_id: failure.request_id,
                http_status: failure.http_status,
            },
        }
    }
}

impl fmt::Display for DesktopCosOperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.failure.message)
    }
}

impl std::error::Error for DesktopCosOperationError {}

fn owned_message(message: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "desktop publish:",
        "desktop rollout:",
        "desktop archival:",
        "desktop release store:",
        "desktop retention:",
        "desktop rollback:",
        "desktop tag:",
        "desktop upload:",
        "desktop auto-update:",
        "desktop macOS signing:",
        "desktop build:",
        "Usage:",
        "website publication:",
        "website installer:",
        "website cache purge:",
    ];
    PREFIXES.iter().any(|prefix| message.starts_with(prefix))
}

fn valid_request_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '/' | '=' | '.' | '-'))
}

fn failure_from_coded(coded: &CodedOperationError, phase: &str) -> DesktopPublishFailure {
    let code = if PUBLIC_CODES.contains(&coded.code.as_str()) {
        coded.code.clone()
    } else {
        "operation-failed".to_string()
    };
    let status = coded
        .status_code
        .map(|status| format!(" (HTTP {status})"))
        .unwrap_or_default();
    let path = if ["ENOENT", "EACCES", "EPERM", "ENOSPC"].contains(&code.as_str()) {
        coded
            .path
            .as_ref()
            .map(|path| format!(": {path}"))
            .unwrap_or_default()
    } else {
        String::new()
    };
    let message = format!(
        "{code}{status}{path}. Check this stage's local files, signature verification or service permissions; raw provider output is omitted."
    );
    DesktopPublishFailure {
        phase: phase.to_string(),
        code,
        message,
        operation: None,
        request_id: coded
            .request_id
            .as_deref()
            .filter(|id| valid_request_id(id))
            .map(str::to_string),
        http_status: coded
            .status_code
            .filter(|status| (100..=599).contains(status)),
    }
}

/// Keep actionable local validation details without recording provider response bodies or credentials.
pub fn desktop_publication_failure(error: &Error, phase: &str) -> DesktopPublishFailure {
    if let Some(cos) = error.downcast_ref::<DesktopCosOperationError>() {
        let mut failure = cos.failure.clone();
        failure.phase = phase.to_string();
        return failure;
    }
    if let Some(purge) = error.downcast_ref::<DesktopPurgeExecutionError>() {
        let status = match purge.status {
            crate::units::u017a::types::DesktopPurgeStatus::Failed => "failed",
            crate::units::u017a::types::DesktopPurgeStatus::Timeout => "timeout",
            crate::units::u017a::types::DesktopPurgeStatus::Canceled => "canceled",
            _ => "unknown",
        };
        return DesktopPublishFailure {
            phase: phase.to_string(),
            code: format!("purge-{status}"),
            message: purge.to_string(),
            operation: None,
            request_id: None,
            http_status: None,
        };
    }
    if let Some(publish) = error.downcast_ref::<DesktopPublishError>() {
        return DesktopPublishFailure {
            phase: phase.to_string(),
            code: publish.code.as_str().to_string(),
            message: publish.message.clone(),
            operation: None,
            request_id: None,
            http_status: None,
        };
    }
    if let Some(invalid) = error.downcast_ref::<InvalidDataError>() {
        let fields = invalid
            .issues
            .iter()
            .map(|(path, code)| {
                format!(
                    "{} ({code})",
                    if path.is_empty() {
                        "(root)"
                    } else {
                        path.as_str()
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        return DesktopPublishFailure {
            phase: phase.to_string(),
            code: "invalid-data".to_string(),
            message: format!("Invalid fields: {fields}"),
            operation: None,
            request_id: None,
            http_status: None,
        };
    }
    if error
        .downcast_ref::<dsh_prelude::serde_json::Error>()
        .is_some()
    {
        return DesktopPublishFailure {
            phase: phase.to_string(),
            code: "invalid-json".to_string(),
            message: "Invalid JSON; check the configuration or retained record for this stage."
                .to_string(),
            operation: None,
            request_id: None,
            http_status: None,
        };
    }
    if error.downcast_ref::<CosOperationTimeoutError>().is_some() {
        return failure_from_coded(&CodedOperationError::new("TimeoutError"), phase);
    }
    if let Some(coded) = error.downcast_ref::<CodedOperationError>() {
        return failure_from_coded(coded, phase);
    }
    let message = error.to_string();
    if owned_message(&message) {
        return DesktopPublishFailure {
            phase: phase.to_string(),
            code: "validation".to_string(),
            message,
            operation: None,
            request_id: None,
            http_status: None,
        };
    }
    DesktopPublishFailure {
        phase: phase.to_string(),
        code: "operation-failed".to_string(),
        message: "operation-failed. Check this stage's local files, signature verification or service permissions; raw provider output is omitted.".to_string(),
        operation: None,
        request_id: None,
        http_status: None,
    }
}
