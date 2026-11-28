//! Failure lines and empty-state recourse for document reads.

use crate::units::u164a::model::RemoteFailure;

pub fn human_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{} MB", (bytes as f64 / (1024.0 * 1024.0)).round() as u64)
    } else if bytes >= 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as u64)
    } else {
        format!("{bytes} B")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmptyFailureRecourse {
    Open,
    Retry,
    None,
}

pub fn empty_failure_recourse(failure: &RemoteFailure) -> EmptyFailureRecourse {
    match failure.code.as_str() {
        "workspace-file/not-text" | "workspace-file/too-large" => EmptyFailureRecourse::Open,
        "workspace-file/not-found" | "workspace-file/not-regular-file" => {
            EmptyFailureRecourse::None
        }
        _ => EmptyFailureRecourse::Retry,
    }
}

/// Stable machine-to-message key decision; interpolation/localization lives in locales.rs.
pub fn failure_key(failure: &RemoteFailure) -> &'static str {
    match failure.code.as_str() {
        "workspace-file/not-found" => "error.notFound",
        "workspace-file/too-large" => "error.tooLarge",
        "workspace-file/not-text" => "error.notText",
        "workspace-file/not-regular-file" => "error.notRegularFile",
        _ => "error.unavailable",
    }
}
