//! The shared Remote failure vocabulary and its carrier-safe wire form.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::fmt;

use crate::json::{exact_keys, to_js_json};

/// Owner-side validation refused the request.
pub const BAD_REQUEST: &str = "gateway/bad-request";
/// The carrier signal or the backend cancelled the call.
pub const CANCELLED: &str = "gateway/cancelled";
/// Carrier, dispatch, or unclassified Host failure.
pub const INTERNAL: &str = "gateway/internal";
/// Non-owner access refused by the access policy.
pub const REMOTE_ACCESS_DENIED: &str = "remote-access/denied";

macro_rules! gateway_codes {
    ($($variant:ident => $code:literal),* $(,)?) => {
        /// Stable Gateway infrastructure and boundary failures.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum GatewayErrorCode {
            $(#[doc = $code] $variant,)*
        }

        impl GatewayErrorCode {
            /// Every Gateway code in declaration order.
            pub const ALL: &'static [GatewayErrorCode] = &[$(GatewayErrorCode::$variant,)*];

            /// The wire code.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(GatewayErrorCode::$variant => $code,)*
                }
            }

            /// Recognize a wire code.
            pub fn parse(code: &str) -> Option<Self> {
                match code {
                    $($code => Some(GatewayErrorCode::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

gateway_codes! {
    AmbiguousEndpoint => "gateway/ambiguous-endpoint",
    ArgumentsInvalid => "gateway/arguments-invalid",
    BindingInvalid => "gateway/binding-invalid",
    ContextFailed => "gateway/context-failed",
    ContextNotFound => "gateway/context-not-found",
    ContextUnavailable => "gateway/context-unavailable",
    DefinitionUnavailable => "gateway/definition-unavailable",
    InputInvalid => "gateway/input-invalid",
    InteractionsForbidden => "gateway/interactions-forbidden",
    InvocationUnavailable => "gateway/invocation-unavailable",
    LookupFailed => "gateway/lookup-failed",
    LookupNotFound => "gateway/lookup-not-found",
    LookupUnavailable => "gateway/lookup-unavailable",
    MethodUnavailable => "gateway/method-unavailable",
    PeerDisposed => "gateway/peer-disposed",
    Protocol => "gateway/protocol",
    ProviderMismatch => "gateway/provider-mismatch",
    ResultInvalid => "gateway/result-invalid",
    ServiceUnavailable => "gateway/service-unavailable",
    SignatureInvalid => "gateway/signature-invalid",
    UplinkOverflow => "gateway/uplink-overflow",
}

impl fmt::Display for GatewayErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One Remote call failure with its stable code and code-typed details.
///
/// Owners raise it at the failure point; the Gateway encodes it unchanged
/// through [`RemoteError::to_failure`]. Codes are merge-extensible strings, so
/// owner domains add theirs without changing this crate. `name` preserves the
/// TypeScript class name (`RemoteError` or `TypertGatewayError`) for logs.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteError {
    pub name: String,
    pub code: String,
    pub message: String,
    pub details: Map<String, Value>,
}

impl RemoteError {
    /// A failure with an owner-declared code.
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        details: Map<String, Value>,
    ) -> Self {
        Self {
            name: "RemoteError".to_owned(),
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    /// A `TypertGatewayError`: message prefixed with the endpoint and details
    /// `{ endpoint, field? }`, never embedding boundary values.
    pub fn gateway(
        code: GatewayErrorCode,
        endpoint: &str,
        message: &str,
        field: Option<&str>,
    ) -> Self {
        let mut details = Map::new();
        details.insert("endpoint".to_owned(), Value::String(endpoint.to_owned()));
        if let Some(field) = field {
            details.insert("field".to_owned(), Value::String(field.to_owned()));
        }
        Self {
            name: "TypertGatewayError".to_owned(),
            code: code.as_str().to_owned(),
            message: format!("typert gateway: {endpoint}: {message}"),
            details,
        }
    }

    /// A carrier-raised Gateway failure (`gateway/protocol`, `gateway/uplink-overflow`)
    /// whose message is already complete and whose details carry only the endpoint.
    pub fn carrier(code: GatewayErrorCode, endpoint: &str, message: impl Into<String>) -> Self {
        let mut details = Map::new();
        details.insert("endpoint".to_owned(), Value::String(endpoint.to_owned()));
        Self::new(code.as_str(), message, details)
    }

    /// `gateway/bad-request` with optional codec issues.
    pub fn bad_request(message: impl Into<String>, issues: Option<Vec<Value>>) -> Self {
        let mut details = Map::new();
        if let Some(issues) = issues {
            details.insert("issues".to_owned(), Value::Array(issues));
        }
        Self::new(BAD_REQUEST, message, details)
    }

    /// `gateway/cancelled` for an aborted invocation.
    pub fn cancelled(endpoint: &str) -> Self {
        Self::new(
            CANCELLED,
            format!("Remote invocation \"{endpoint}\" was aborted"),
            Map::new(),
        )
    }

    /// `gateway/internal` carrying an unclassified failure message.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL, message, Map::new())
    }

    /// `remote-access/denied` for a refused non-owner call or event.
    pub fn access_denied(endpoint: &str, reason: &str) -> Self {
        let details = json!({ "action": endpoint, "reason": reason });
        Self::new(
            REMOTE_ACCESS_DENIED,
            format!("remote access: {endpoint}: access denied ({reason})"),
            details.as_object().cloned().unwrap_or_default(),
        )
    }

    /// The Gateway code when this is one of the infrastructure failures.
    pub fn gateway_code(&self) -> Option<GatewayErrorCode> {
        GatewayErrorCode::parse(&self.code)
    }

    /// The carrier-safe wire fields.
    pub fn to_failure(&self) -> RemoteFailure {
        RemoteFailure {
            code: self.code.clone(),
            message: self.message.clone(),
            details: self.details.clone(),
        }
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RemoteError {}

impl From<RemoteFailure> for RemoteError {
    fn from(failure: RemoteFailure) -> Self {
        Self::new(failure.code, failure.message, failure.details)
    }
}

/// Carrier-safe failure fields: `{ code, message, details }`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    pub details: Map<String, Value>,
}

impl RemoteFailure {
    /// Map any failure to wire fields: a [`RemoteError`] keeps its code, anything else folds to `gateway/internal`.
    pub fn of(error: &(dyn std::error::Error + 'static)) -> Self {
        match error.downcast_ref::<RemoteError>() {
            Some(remote) => remote.to_failure(),
            None => RemoteError::internal(error.to_string()).to_failure(),
        }
    }

    /// [`RemoteFailure::of`] for an `anyhow` chain.
    pub fn of_anyhow(error: &dsh_prelude::anyhow::Error) -> Self {
        match error.downcast_ref::<RemoteError>() {
            Some(remote) => remote.to_failure(),
            None => RemoteError::internal(error.to_string()).to_failure(),
        }
    }

    /// The JSON value in TypeScript field order.
    pub fn to_value(&self) -> Value {
        let mut fields = Map::new();
        fields.insert("code".to_owned(), Value::String(self.code.clone()));
        fields.insert("message".to_owned(), Value::String(self.message.clone()));
        fields.insert("details".to_owned(), Value::Object(self.details.clone()));
        Value::Object(fields)
    }

    /// Strict wire parse: exactly `code`, `message`, and an object `details`.
    pub fn parse_strict(value: &Value) -> Option<Self> {
        let fields = value.as_object()?;
        if !exact_keys(fields, &["code", "message", "details"]) {
            return None;
        }
        Some(Self {
            code: fields.get("code")?.as_str()?.to_owned(),
            message: fields.get("message")?.as_str()?.to_owned(),
            details: fields.get("details")?.as_object()?.clone(),
        })
    }

    /// Lenient parse matching the unary `rpcErrorSchema`: extra keys are ignored.
    pub fn parse_lenient(value: &Value) -> Option<Self> {
        let fields = value.as_object()?;
        Some(Self {
            code: fields.get("code")?.as_str()?.to_owned(),
            message: fields.get("message")?.as_str()?.to_owned(),
            details: fields.get("details")?.as_object()?.clone(),
        })
    }
}

impl fmt::Display for RemoteFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&to_js_json(&self.to_value()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_error_matches_typescript_fields() {
        let error = RemoteError::gateway(
            GatewayErrorCode::LookupNotFound,
            "session/get",
            "lookup provider \"session\" did not resolve the requested identity",
            Some("sessionId"),
        );
        assert_eq!(error.name, "TypertGatewayError");
        assert_eq!(
            to_js_json(&error.to_failure().to_value()),
            r#"{"code":"gateway/lookup-not-found","message":"typert gateway: session/get: lookup provider \"session\" did not resolve the requested identity","details":{"endpoint":"session/get","field":"sessionId"}}"#
        );
        assert_eq!(GatewayErrorCode::ALL.len(), 21);
    }

    #[test]
    fn foreign_failures_fold_to_internal() {
        let io = std::io::Error::other("disk gone");
        let failure = RemoteFailure::of(&io);
        assert_eq!(failure.code, INTERNAL);
        assert_eq!(failure.message, "disk gone");
        let remote = RemoteError::cancelled("a/b");
        assert_eq!(
            RemoteFailure::of(&remote).message,
            "Remote invocation \"a/b\" was aborted"
        );
    }
}
