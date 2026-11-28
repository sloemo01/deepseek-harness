//! GitHub review writes with commit checks and explicit treatment of
//! uncertain outcomes.

use dsh_experimental_forge::units::u075a::{
    Cancellation, ForgeFailure, ForgeLineComment, ForgeReviewEvent, ForgeReviewRequest,
    ForgeReviewResult, WriteFailureCode,
};
use dsh_prelude::serde_json::{self, Value, json};

use super::common::{GhError, GhOutput, GhRunner};
use super::urls::checked_repository;

fn inline(comment: &ForgeLineComment) -> Value {
    let side = if comment.side == dsh_experimental_forge::units::u075a::DiffSide::L {
        "LEFT"
    } else {
        "RIGHT"
    };
    let mut value = json!({
        "path": &comment.path,
        "side": side,
        "line": comment.end_line,
        "body": &comment.body,
    });
    if comment.start_line != comment.end_line {
        value["start_line"] = json!(comment.start_line);
        value["start_side"] = json!(side);
    }
    value
}

fn known_refusal(stderr: &str) -> bool {
    ["400", "401", "403", "404", "409", "422"]
        .iter()
        .any(|status| stderr.contains(&format!("(HTTP {status})")))
}

fn failed(output: &GhOutput, write: bool) -> ForgeReviewResult {
    let known = known_refusal(&output.stderr);
    ForgeReviewResult::Failed {
        code: if write && !known {
            WriteFailureCode::Unknown
        } else {
            WriteFailureCode::Failed
        },
        message: if !output.stderr.trim().is_empty() {
            output.stderr.trim().to_owned()
        } else if !output.stdout.trim().is_empty() {
            output.stdout.trim().to_owned()
        } else {
            "GitHub request failed".to_owned()
        },
    }
}

fn review_failure(code: WriteFailureCode, message: impl Into<String>) -> ForgeReviewResult {
    ForgeReviewResult::Failed {
        code,
        message: message.into(),
    }
}

fn event_name(event: ForgeReviewEvent) -> &'static str {
    match event {
        ForgeReviewEvent::Comment => "COMMENT",
        ForgeReviewEvent::Approve => "APPROVE",
        ForgeReviewEvent::RequestChanges => "REQUEST_CHANGES",
    }
}

fn valid_receipt_host(raw_url: &str, host: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw_url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(parsed_host) = parsed.host_str() else {
        return false;
    };
    let authority = match parsed.port() {
        Some(port) => format!("{parsed_host}:{port}"),
        None => parsed_host.to_owned(),
    };
    authority == host
}

/// Send one review mutation using JSON on stdin, never shell or argument
/// interpolation. Writes are never retried.
pub async fn submit_github_review(
    gh: &dyn GhRunner,
    reference: &dsh_experimental_forge::units::u075a::ChangeRequestRef,
    request: &ForgeReviewRequest,
    cancellation: Cancellation,
) -> Result<ForgeReviewResult, ForgeFailure> {
    let repository = match checked_repository(reference) {
        Ok(repository) => repository,
        Err(error) => return Ok(review_failure(WriteFailureCode::Failed, error.message)),
    };
    let endpoint = format!(
        "repos/{}/{}/pulls/{}",
        repository.owner, repository.name, reference.number
    );
    let mut writing = false;
    let result = async {
        let read_args = vec![
            "api".to_owned(),
            "--hostname".to_owned(),
            repository.host.clone(),
            endpoint.clone(),
        ];
        let read = gh
            .run(&read_args, cancellation.clone(), None)
            .await
            .map_err(|error| error.to_string())?;
        if read.exit_code != 0 {
            return Ok(failed(&read, false));
        }
        let current: Value = serde_json::from_str(&read.stdout)
            .map_err(|error| format!("unexpected GitHub response: {error}"))?;
        let head = current
            .get("head")
            .and_then(|head| head.get("sha"))
            .and_then(Value::as_str)
            .ok_or_else(|| "unexpected GitHub response".to_owned())?;
        let state = current
            .get("state")
            .and_then(Value::as_str)
            .ok_or_else(|| "unexpected GitHub response".to_owned())?;
        let (head_sha, body, suffix) = match request {
            ForgeReviewRequest::Comment { head_sha, comment } => {
                let mut body = json!({ "commit_id": head_sha });
                if let Value::Object(map) = inline(comment) {
                    if let Value::Object(target) = &mut body {
                        target.extend(map);
                    }
                }
                (head_sha.clone(), body, "comments")
            }
            ForgeReviewRequest::Review {
                head_sha,
                event,
                body,
                comments,
            } => (
                head_sha.clone(),
                json!({
                    "commit_id": head_sha,
                    "event": event_name(*event),
                    "body": body,
                    "comments": comments.iter().map(inline).collect::<Vec<_>>(),
                }),
                "reviews",
            ),
        };
        if head != head_sha.as_str() {
            return Ok(review_failure(
                WriteFailureCode::Stale,
                "The pull request head has changed",
            ));
        }
        if state != "open" {
            return Ok(review_failure(
                WriteFailureCode::Failed,
                "The pull request is not open",
            ));
        }
        cancellation
            .throw_if_cancelled()
            .map_err(|error| error.message)?;
        writing = true;
        let write_args = vec![
            "api".to_owned(),
            "--hostname".to_owned(),
            repository.host.clone(),
            "--method".to_owned(),
            "POST".to_owned(),
            format!("{endpoint}/{suffix}"),
            "--input".to_owned(),
            "-".to_owned(),
        ];
        let output = gh
            .run(&write_args, cancellation.clone(), Some(&body.to_string()))
            .await
            .map_err(|error| match error {
                GhError::Unavailable(message) => format!("unavailable\x00{message}"),
                other => format!("error\x00{other}"),
            })?;
        if output.exit_code != 0 {
            return Ok(failed(&output, true));
        }
        let receipt: Value = serde_json::from_str(&output.stdout)
            .map_err(|error| format!("unexpected GitHub response: {error}"))?;
        let url = receipt
            .get("html_url")
            .and_then(Value::as_str)
            .ok_or_else(|| "unexpected GitHub response".to_owned())?;
        if !valid_receipt_host(url, &repository.host) {
            return Err("GitHub returned an invalid review URL".to_owned());
        }
        Ok(ForgeReviewResult::Ok {
            url: url.to_owned(),
        })
    }
    .await;

    match result {
        Ok(result) => Ok(result),
        Err(message) => {
            if !writing && cancellation.is_cancelled() {
                return Err(ForgeFailure::new(
                    dsh_experimental_forge::units::u075a::ForgeFailureCode::Unavailable,
                    "operation cancelled",
                ));
            }
            let unavailable = message.starts_with("unavailable\x00");
            let clean = message
                .strip_prefix("unavailable\x00")
                .or_else(|| message.strip_prefix("error\x00"))
                .unwrap_or(&message)
                .to_owned();
            Ok(review_failure(
                if writing && !unavailable {
                    WriteFailureCode::Unknown
                } else {
                    WriteFailureCode::Failed
                },
                clean,
            ))
        }
    }
}
