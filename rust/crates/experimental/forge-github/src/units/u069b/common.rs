//! Shared GitHub runner, GraphQL injection points, mutation transport, and
//! small lossless mapping helpers used by the provider implementation.

use std::collections::BTreeMap;
use std::sync::Arc;

use dsh_experimental_forge::units::u075a::{ActionFailureCode, Cancellation, ForgeActionFailure};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{self, Value};

pub use crate::units::u069a::{GhConfig, GhError, GhOutput, run_gh};

/// Bounded, cancellable `gh` execution dependency, equivalent to the
/// TypeScript `GhRunner` function type.
#[async_trait]
pub trait GhRunner: Send + Sync {
    async fn run(
        &self,
        args: &[String],
        cancellation: Cancellation,
        input: Option<&str>,
    ) -> Result<GhOutput, GhError>;
}

/// Production runner backed by the native process implementation in `u069a`.
#[derive(Clone, Debug, Default)]
pub struct NativeGhRunner {
    pub config: GhConfig,
}

impl NativeGhRunner {
    pub fn new(config: GhConfig) -> Self {
        Self { config }
    }
}

#[async_trait]
impl GhRunner for NativeGhRunner {
    async fn run(
        &self,
        args: &[String],
        cancellation: Cancellation,
        input: Option<&str>,
    ) -> Result<GhOutput, GhError> {
        run_gh(&self.config, args, cancellation, input).await
    }
}

/// Runs one `gh api graphql` request and returns either its parsed JSON body
/// or the provider-neutral read failure. This is the Rust object-safe form of
/// the TypeScript `GraphqlReader` callback.
#[async_trait]
pub trait GraphqlReader: Send + Sync {
    async fn read_graphql(
        &self,
        args: &[String],
        cancellation: Cancellation,
    ) -> Result<Value, dsh_experimental_forge::units::u075a::ForgeFailure>;
}

/// One mutation and the payload field that confirms it was applied.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphqlMutation {
    pub query: String,
    pub field: String,
    pub variables: BTreeMap<String, Value>,
}

impl GraphqlMutation {
    pub fn new(
        query: impl Into<String>,
        field: impl Into<String>,
        variables: BTreeMap<String, Value>,
    ) -> Self {
        Self {
            query: query.into(),
            field: field.into(),
            variables,
        }
    }
}

/// A mutation payload, a proven refusal, or an uncertain outcome.
#[derive(Clone, Debug, PartialEq)]
pub enum MutationResult {
    Ok { payload: Value },
    Failed { message: String },
    Unknown { message: String },
}

impl MutationResult {
    pub fn failure(code: ActionFailureCode, message: impl Into<String>) -> ForgeActionFailure {
        ForgeActionFailure {
            code,
            message: message.into(),
        }
    }

    pub fn as_action_failure(&self) -> Option<ForgeActionFailure> {
        match self {
            Self::Ok { .. } => None,
            Self::Failed { message } => {
                Some(Self::failure(ActionFailureCode::Failed, message.clone()))
            }
            Self::Unknown { message } => {
                Some(Self::failure(ActionFailureCode::Unknown, message.clone()))
            }
        }
    }
}

/// Runs one mutation and resolves once GitHub confirms it.
#[async_trait]
pub trait GraphqlWriter: Send + Sync {
    async fn write_graphql(
        &self,
        host: &str,
        mutation: GraphqlMutation,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure>;
}

fn refused_http_status(stderr: &str) -> bool {
    let mut rest = stderr;
    while let Some(index) = rest.find("(HTTP ") {
        let tail = &rest[index + 6..];
        if tail.len() >= 4 {
            let code = &tail[..3];
            if matches!(code, "400" | "401" | "403" | "404" | "409" | "422")
                && tail.as_bytes().get(3) == Some(&b')')
            {
                return true;
            }
        }
        rest = tail.get(1..).unwrap_or("");
    }
    false
}

fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

/// Send one mutation with the query and variables as JSON on stdin. It is
/// never retried; only a payload field or a recognized refusal is conclusive.
pub async fn send_mutation(
    gh: &Arc<dyn GhRunner>,
    host: &str,
    mutation: &GraphqlMutation,
    cancellation: Cancellation,
) -> MutationResult {
    let request = serde_json::json!({
        "query": &mutation.query,
        "variables": &mutation.variables,
    })
    .to_string();
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        host.to_owned(),
        "--input".to_owned(),
        "-".to_owned(),
    ];
    let output = match gh.run(&args, cancellation, Some(&request)).await {
        Ok(output) => output,
        Err(error) => {
            let message = error.to_string();
            return if matches!(error, GhError::Unavailable(_)) {
                MutationResult::Failed { message }
            } else {
                MutationResult::Unknown { message }
            };
        }
    };
    let body = parse_json(&output.stdout);
    if let Some(value) = body
        .as_ref()
        .and_then(|body| body.get("data"))
        .and_then(Value::as_object)
        .and_then(|data| data.get(&mutation.field))
        .filter(|value| !value.is_null())
    {
        return MutationResult::Ok {
            payload: value.clone(),
        };
    }
    if let Some(errors) = body
        .as_ref()
        .and_then(|body| body.get("errors"))
        .and_then(Value::as_array)
        .filter(|errors| !errors.is_empty())
        .filter(|errors| {
            errors
                .iter()
                .all(|error| error.get("message").and_then(Value::as_str).is_some())
        })
    {
        let refusals = [
            "FORBIDDEN",
            "INSUFFICIENT_SCOPES",
            "NOT_FOUND",
            "RATE_LIMITED",
            "UNPROCESSABLE",
        ];
        let refused = errors.iter().all(|error| {
            error
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| refusals.contains(&kind))
        });
        let message = errors
            .iter()
            .filter_map(|error| error.get("message").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("; ");
        return if refused {
            MutationResult::Failed { message }
        } else {
            MutationResult::Unknown { message }
        };
    }
    if output.exit_code != 0 {
        let message = if !output.stderr.trim().is_empty() {
            output.stderr.trim().to_owned()
        } else if !output.stdout.trim().is_empty() {
            output.stdout.trim().to_owned()
        } else {
            format!("gh exited with {}", output.exit_code)
        };
        return if refused_http_status(&output.stderr) {
            MutationResult::Failed { message }
        } else {
            MutationResult::Unknown { message }
        };
    }
    MutationResult::Unknown {
        message: format!("unexpected GitHub response to {}", mutation.field),
    }
}

/// First nonblank line, trimmed at both ends.
pub fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// RFC 3986 unreserved-percent encoding of one path segment. This matches
/// JavaScript `encodeURIComponent` for ASCII and valid UTF-8 input.
pub fn encode_uri_component(segment: &str) -> String {
    let mut encoded = String::new();
    for byte in segment.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Percent-encode every repository path segment while preserving `/`.
pub fn encoded_path(path: &str) -> String {
    path.split('/')
        .map(encode_uri_component)
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn json_text(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_str().map(str::to_owned)
}

pub(crate) fn json_u64(value: &Value, path: &[&str]) -> Option<u64> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_u64()
}

pub(crate) fn json_bool(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}
