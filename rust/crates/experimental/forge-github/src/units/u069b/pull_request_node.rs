//! The node id of a pull request that a GraphQL mutation names, read together
//! with the head the write must still find.

use dsh_experimental_forge::units::u075a::{
    ActionFailureCode, ChangeRequestRef, ForgeActionFailure,
};
use dsh_prelude::serde_json::Value;

use super::common::GraphqlReader;
use super::urls::checked_repository;

/// Node id and head commit of one pull request; variables `owner` and `name`
/// are strings, `number` is an integer.
pub const PULL_REQUEST_NODE_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { id headRefOid } }
}"#;

fn action_failure(code: ActionFailureCode, message: impl Into<String>) -> ForgeActionFailure {
    ForgeActionFailure {
        code,
        message: message.into(),
    }
}

/// Read a pull request's node id before a write, refusing once its head is
/// not `head_sha` (`None` means the write does not depend on the head).
pub async fn pull_request_node(
    read: &dyn GraphqlReader,
    reference: &ChangeRequestRef,
    head_sha: Option<&str>,
    cancellation: dsh_experimental_forge::units::u075a::Cancellation,
) -> Result<String, ForgeActionFailure> {
    let repository = checked_repository(reference)
        .map_err(|error| action_failure(ActionFailureCode::Failed, error.message))?;
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        repository.host.clone(),
        "-f".to_owned(),
        format!("query={PULL_REQUEST_NODE_QUERY}"),
        "-f".to_owned(),
        format!("owner={}", repository.owner),
        "-f".to_owned(),
        format!("name={}", repository.name),
        "-F".to_owned(),
        format!("number={}", reference.number),
    ];
    let body = read
        .read_graphql(&args, cancellation)
        .await
        .map_err(|failure| {
            action_failure(
                if failure.code
                    == dsh_experimental_forge::units::u075a::ForgeFailureCode::Unauthenticated
                {
                    ActionFailureCode::Unauthenticated
                } else {
                    ActionFailureCode::Failed
                },
                failure.message,
            )
        })?;
    let unexpected = || {
        action_failure(
            ActionFailureCode::Failed,
            "unexpected GitHub response to the pull request read",
        )
    };
    let Some(data) = body.get("data").and_then(Value::as_object) else {
        return Err(unexpected());
    };
    let Some(repository_value) = data.get("repository") else {
        return Err(unexpected());
    };
    if repository_value.is_null() {
        return Err(action_failure(
            ActionFailureCode::Failed,
            format!("pull request {} was not found", reference.number),
        ));
    }
    let Some(repository) = repository_value.as_object() else {
        return Err(unexpected());
    };
    let Some(pull_value) = repository.get("pullRequest") else {
        return Err(unexpected());
    };
    if pull_value.is_null() {
        return Err(action_failure(
            ActionFailureCode::Failed,
            format!("pull request {} was not found", reference.number),
        ));
    }
    let Some(pull) = pull_value.as_object() else {
        return Err(unexpected());
    };
    let id = pull.get("id").and_then(Value::as_str);
    let head = pull.get("headRefOid").and_then(Value::as_str);
    let (id, head) = match (id, head) {
        (Some(id), Some(head)) => (id, head),
        _ => {
            return Err(action_failure(
                ActionFailureCode::Failed,
                "unexpected GitHub response to the pull request read",
            ));
        }
    };
    if let Some(expected) = head_sha {
        if !head.eq_ignore_ascii_case(expected) {
            return Err(action_failure(
                ActionFailureCode::Stale,
                format!("the pull request head moved from {expected} to {head}"),
            ));
        }
    }
    Ok(id.to_owned())
}
