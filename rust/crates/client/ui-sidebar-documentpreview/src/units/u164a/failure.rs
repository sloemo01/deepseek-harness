//! User-facing failure classification, ported from `client/failure-line.ts`.

use dsh_prelude::serde_json::Value;
#[cfg(test)]
use dsh_prelude::serde_json::json;

use dsh_ui_prelude::Locale;

use crate::units::u164a::locales;
use crate::units::u164a::store::RemoteFailure;

fn lookup(locale: Locale, key: &str) -> String {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or(key)
        .to_owned()
}

fn substitute(template: String, values: &[(&str, String)]) -> String {
    let mut output = template;
    for (name, value) in values {
        output = output.replace(&format!("{{{name}}}"), value);
    }
    output
}

/// Render a byte count the way a person reads one.
pub fn human_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{} MB", (bytes as f64 / (1024.0 * 1024.0)).round() as u64)
    } else if bytes >= 1024 {
        format!("{} KB", (bytes as f64 / 1024.0).round() as u64)
    } else {
        format!("{bytes} B")
    }
}

/// Say what went wrong, in terms of the file rather than the transport.
pub fn failure_line(locale: Locale, failure: &RemoteFailure) -> String {
    match failure.code.as_str() {
        "workspace-file/not-found" => lookup(locale, "error.notFound"),
        "workspace-file/too-large" => {
            let limit = failure
                .details
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            substitute(
                lookup(locale, "error.tooLarge"),
                &[("limit", human_bytes(limit))],
            )
        }
        "workspace-file/not-text" => lookup(locale, "error.notText"),
        "workspace-file/not-regular-file" => lookup(locale, "error.notRegularFile"),
        _ => substitute(
            lookup(locale, "error.unavailable"),
            &[("message", failure.message.clone())],
        ),
    }
}

/// The action an empty preview offers beside its failure line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmptyFailureRecourse {
    Open,
    Retry,
    None,
}

/// Choose the empty state's action for one settled read failure.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(code: &str, details: Value) -> RemoteFailure {
        RemoteFailure {
            code: code.into(),
            message: "boom".into(),
            details,
        }
    }

    #[test]
    fn byte_caps_are_humanized_like_the_typescript_reader() {
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(4096), "4 KB");
        assert_eq!(human_bytes(3 * 1024 * 1024), "3 MB");
    }

    #[test]
    fn workspace_failures_map_to_their_lines() {
        assert_eq!(
            failure_line(
                Locale::En,
                &failure("workspace-file/not-found", Value::Null)
            ),
            "File not found. It may have been moved or deleted."
        );
        assert_eq!(
            failure_line(
                Locale::En,
                &failure("workspace-file/too-large", json!({"limit":4096})),
            ),
            "This page exceeds the 4 KB limit and cannot be read."
        );
    }

    #[test]
    fn recourse_classification_matches_the_empty_state_contract() {
        assert_eq!(
            empty_failure_recourse(&failure("workspace-file/not-text", Value::Null)),
            EmptyFailureRecourse::Open
        );
        assert_eq!(
            empty_failure_recourse(&failure("workspace-file/not-found", Value::Null)),
            EmptyFailureRecourse::None
        );
        assert_eq!(
            empty_failure_recourse(&failure("gateway/internal", Value::Null)),
            EmptyFailureRecourse::Retry
        );
    }
}
