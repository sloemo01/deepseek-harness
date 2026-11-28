//! Stable Remote and Gateway failure values.
//!
//! The TypeScript implementation carries failures as `RemoteError` objects. Rust
//! cannot rely on object identity across tasks or process boundaries, so this
//! module represents the same observable contract as structured data: code,
//! message, details, endpoint, field, and optional cause text.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use std::error::Error;
use std::fmt::{Display, Formatter};

/// Details included with every Gateway-originated boundary fault.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypertGatewayFaultDetails {
    /// Canonical `<namespace>/<method>` endpoint.
    pub endpoint: String,
    /// Affected wire field when the failure is field-specific.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// Stable infrastructure and boundary failure codes emitted before or after
/// business execution. The string representation is the wire representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TypertGatewayErrorCode {
    #[serde(rename = "gateway/ambiguous-endpoint")]
    AmbiguousEndpoint,
    #[serde(rename = "gateway/arguments-invalid")]
    ArgumentsInvalid,
    #[serde(rename = "gateway/binding-invalid")]
    BindingInvalid,
    #[serde(rename = "gateway/context-failed")]
    ContextFailed,
    #[serde(rename = "gateway/context-not-found")]
    ContextNotFound,
    #[serde(rename = "gateway/context-unavailable")]
    ContextUnavailable,
    #[serde(rename = "gateway/definition-unavailable")]
    DefinitionUnavailable,
    #[serde(rename = "gateway/input-invalid")]
    InputInvalid,
    #[serde(rename = "gateway/interactions-forbidden")]
    InteractionsForbidden,
    #[serde(rename = "gateway/invocation-unavailable")]
    InvocationUnavailable,
    #[serde(rename = "gateway/lookup-failed")]
    LookupFailed,
    #[serde(rename = "gateway/lookup-not-found")]
    LookupNotFound,
    #[serde(rename = "gateway/lookup-unavailable")]
    LookupUnavailable,
    #[serde(rename = "gateway/method-unavailable")]
    MethodUnavailable,
    #[serde(rename = "gateway/peer-disposed")]
    PeerDisposed,
    #[serde(rename = "gateway/protocol")]
    Protocol,
    #[serde(rename = "gateway/provider-mismatch")]
    ProviderMismatch,
    #[serde(rename = "gateway/result-invalid")]
    ResultInvalid,
    #[serde(rename = "gateway/service-unavailable")]
    ServiceUnavailable,
    #[serde(rename = "gateway/signature-invalid")]
    SignatureInvalid,
    #[serde(rename = "gateway/uplink-overflow")]
    UplinkOverflow,
}

impl TypertGatewayErrorCode {
    /// Wire-stable code string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AmbiguousEndpoint => "gateway/ambiguous-endpoint",
            Self::ArgumentsInvalid => "gateway/arguments-invalid",
            Self::BindingInvalid => "gateway/binding-invalid",
            Self::ContextFailed => "gateway/context-failed",
            Self::ContextNotFound => "gateway/context-not-found",
            Self::ContextUnavailable => "gateway/context-unavailable",
            Self::DefinitionUnavailable => "gateway/definition-unavailable",
            Self::InputInvalid => "gateway/input-invalid",
            Self::InteractionsForbidden => "gateway/interactions-forbidden",
            Self::InvocationUnavailable => "gateway/invocation-unavailable",
            Self::LookupFailed => "gateway/lookup-failed",
            Self::LookupNotFound => "gateway/lookup-not-found",
            Self::LookupUnavailable => "gateway/lookup-unavailable",
            Self::MethodUnavailable => "gateway/method-unavailable",
            Self::PeerDisposed => "gateway/peer-disposed",
            Self::Protocol => "gateway/protocol",
            Self::ProviderMismatch => "gateway/provider-mismatch",
            Self::ResultInvalid => "gateway/result-invalid",
            Self::ServiceUnavailable => "gateway/service-unavailable",
            Self::SignatureInvalid => "gateway/signature-invalid",
            Self::UplinkOverflow => "gateway/uplink-overflow",
        }
    }
}

impl Display for TypertGatewayErrorCode {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(self.as_str())
    }
}

/// Wire-safe failure representation shared by unary RPC and stream frames.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteFailure {
    /// Stable machine-readable failure code.
    pub code: String,
    /// Correction-oriented diagnostic. It must not embed sensitive boundary values.
    pub message: String,
    /// Stable JSON details. An absent details object on input is normalized to empty.
    #[serde(default)]
    pub details: Map<String, Value>,
}

impl RemoteFailure {
    /// Construct a failure with empty details.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: Map::new(),
        }
    }

    /// Construct a failure with explicit details.
    pub fn with_details(
        code: impl Into<String>,
        message: impl Into<String>,
        details: Map<String, Value>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }
}

impl Display for RemoteFailure {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.message)
    }
}

impl Error for RemoteFailure {}

/// Whether a failure already carries the Remote wire vocabulary.
pub fn remote_error_of<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a RemoteFailure> {
    error.downcast_ref::<RemoteFailure>()
}

/// Structured Gateway dispatch failure produced outside business logic.
#[derive(Debug)]
pub struct TypertGatewayError {
    /// Stable failure category.
    pub code: TypertGatewayErrorCode,
    /// Canonical Remote endpoint.
    pub endpoint: String,
    /// Correction-oriented diagnostic without sensitive values.
    pub message: String,
    /// Affected wire field when the failure is field-specific.
    pub field: Option<String>,
    /// Text projection of a contained cause.
    pub cause: Option<String>,
}

impl TypertGatewayError {
    /// Construct a Gateway failure. The externally visible message receives the
    /// same `typert gateway: <endpoint>: <message>` shape as the TypeScript error.
    pub fn new(
        code: TypertGatewayErrorCode,
        endpoint: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            endpoint: endpoint.into(),
            message: message.into(),
            field: None,
            cause: None,
        }
    }

    /// Attach the affected wire field.
    pub fn field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// Attach a cause projection without exposing the cause object across the wire.
    pub fn cause(mut self, cause: impl Display) -> Self {
        self.cause = Some(cause.to_string());
        self
    }

    /// Project this failure to its carrier-safe wire value.
    pub fn remote_failure(&self) -> RemoteFailure {
        let mut details = Map::new();
        details.insert("endpoint".to_owned(), Value::String(self.endpoint.clone()));
        if let Some(field) = &self.field {
            details.insert("field".to_owned(), Value::String(field.clone()));
        }
        RemoteFailure::with_details(
            self.code.as_str(),
            format!("typert gateway: {}: {}", self.endpoint, self.message),
            details,
        )
    }
}

impl Display for TypertGatewayError {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            output,
            "typert gateway: {}: {}",
            self.endpoint, self.message
        )
    }
}

impl Error for TypertGatewayError {}

/// Convert any displayable failure to the exact unary/stream failure shape. A
/// structured Remote failure retains its identity; every other error is the
/// Gateway-internal escape hatch.
pub fn failure_to_remote(error: &(dyn Error + 'static)) -> RemoteFailure {
    if let Some(remote) = error.downcast_ref::<RemoteFailure>() {
        return remote.clone();
    }
    if let Some(gateway) = error.downcast_ref::<TypertGatewayError>() {
        return gateway.remote_failure();
    }
    RemoteFailure::new("gateway/internal", error.to_string())
}

/// Cancellation as the shared failure vocabulary expresses it.
pub fn remote_cancelled(endpoint: &str, cause: Option<&str>) -> RemoteFailure {
    let message = format!("Remote invocation {endpoint:?} was aborted");
    let failure = RemoteFailure::new("gateway/cancelled", message);
    let _ = cause;
    failure
}
