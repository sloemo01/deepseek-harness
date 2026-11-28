//! Environment-independent Inspector models and bridge protocol facades.
//!
//! Wire vocabulary already landed in `u046a` and lifecycle codecs in `u046b` are
//! re-exported rather than duplicated. This module adds the small source-side contracts
//! owned by the part-4 oracle files.

use std::future::Future;
use std::pin::Pin;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use url::Url;

pub use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION;
pub use crate::units::u046a::cordis::CordisRuntimeTree;
pub use crate::units::u046a::ids::{
    ClientRemoteObjectHandle, ClientRuntimeRequestId, ClientRuntimeSessionId,
    ClientSourceRequestId, ClientSourceSessionId, InspectorQueryRequestId,
    InspectorSourceGeneration, InspectorSourceId, validate_inspector_id,
};
pub use crate::units::u046a::json::{decode_json, encode_json, json_byte_length};
pub use crate::units::u046a::protocol::{
    InspectorQuery, InspectorQueryError, InspectorQueryErrorCode, InspectorQueryOutcome,
    InspectorQueryRequestFrame, InspectorQueryResponseFrame, InspectorQueryResult,
    InspectorSourceCapability, InspectorSourceDescriptor,
};
pub use crate::units::u046a::validation::{
    ProtocolResult, boolean_field, exact_keys, exact_object, finite_number_field, natural_field,
    natural_value, optional_non_negative_number, optional_string_field, positive_natural,
    string_field, validate_topic,
};
pub use crate::units::u046b::control::{
    InspectorClientBootstrap, InspectorHostControl, InspectorWorkerConfig, InspectorWorkerControl,
};

/// Observation topic carrying the latest complete Cordis tree.
pub const CORDIS_TREE_TOPIC: &str = "cordis/tree";

/// Complete set of fetch observation topics.
pub const FETCH_TOPICS: [&str; 7] = [
    "fetch/start",
    "fetch/request-body-chunk",
    "fetch/request-body-end",
    "fetch/response",
    "fetch/response-body-chunk",
    "fetch/end",
    "fetch/error",
];

/// Observation topics published by the Client network adapter.
pub const CLIENT_NETWORK_TOPICS: [&str; 0] = [];

/// Browser bootstrap path; the debugging URL stays on the Host.
pub const INSPECTOR_BOOTSTRAP_PATH: &str = "/api/experimental-inspector/bootstrap";
/// Document-relative browser route for the authenticated source bootstrap.
pub const INSPECTOR_BOOTSTRAP_ROUTE: &str = "api/experimental-inspector/bootstrap";
/// Query parameter selecting the Client visible beside Host in one DevTools connection.
pub const INSPECTOR_CLIENT_QUERY: &str = "clientSourceId";

/// Validate and brand a non-empty identifier received from or sent across a boundary.
pub fn inspector_id<T>(
    value: impl Into<String>,
    label: &str,
    construct: impl FnOnce(String) -> Result<T, String>,
) -> Result<T, String> {
    let value = value.into();
    validate_inspector_id(&value, label)?;
    construct(value)
}

/// Read an optional Client selection from a DevTools WebSocket URL.
pub fn read_inspector_client_selection(url: &Url) -> Result<Option<InspectorSourceId>, String> {
    let values: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| key == INSPECTOR_CLIENT_QUERY)
        .map(|(_, value)| value.into_owned())
        .collect();
    let Some(selected) = values.first() else {
        return Ok(None);
    };
    if values.len() != 1 {
        return Err("Inspector Client selection must occur once".to_owned());
    }
    InspectorSourceId::new(selected.clone()).map(Some)
}

/// Ordered release of Inspector registrations before their source transport closes.
///
/// Actions are awaited in reverse acquisition order, followed by `close`. All actions run
/// even after failures; the returned error concatenates the failure messages in release
/// order because stable Rust has no `AggregateError` object.
pub async fn dispose_inspector_resources<C, F>(
    disposers: Vec<C>,
    close: C,
    message: &str,
) -> Result<(), String>
where
    C: FnOnce() -> F,
    F: Future<Output = Result<(), String>>,
{
    let mut failures = Vec::new();
    let mut actions: Vec<C> = disposers.into_iter().rev().collect();
    actions.push(close);
    for action in actions {
        if let Err(error) = action().await {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!("{message}: {}", failures.join("; ")))
    }
}

/// Transport-independent observation publisher.
pub trait InspectorPublisher {
    fn publish(&self, topic: &str, payload: Value, monotonic_ms: f64) -> Result<(), String>;
}

/// Publisher that also retains the latest value of stateful observation topics.
pub trait InspectorStatePublisher: InspectorPublisher {
    fn set_state(&self, topic: &str, payload: Value, monotonic_ms: f64) -> Result<(), String>;
}

/// Host/Client interface implemented by the shared correlated-query owner.
#[async_trait]
pub trait InspectorQueryRequester: Send + Sync {
    async fn request(
        &self,
        query: InspectorQuery,
    ) -> Result<InspectorQueryResult, InspectorQueryFailure>;
}

/// Query failure preserving the Worker-owned stable error code when one exists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorQueryFailure {
    pub code: Option<InspectorQueryErrorCode>,
    pub message: String,
}

impl InspectorQueryFailure {
    pub fn transport(message: impl Into<String>) -> Self {
        Self {
            code: None,
            message: message.into(),
        }
    }

    pub fn remote(error: InspectorQueryError) -> Self {
        Self {
            code: Some(error.code),
            message: error.message,
        }
    }
}

/// Shared capabilities exposed above a Host MessagePort or Client WebSocket carrier.
pub trait InspectorConnection: InspectorStatePublisher + InspectorQueryRequester {}

/// Read-only Cordis topology queries independent of CDP sessions.
#[async_trait]
pub trait CordisRuntimeTreeReader: Send + Sync {
    async fn get_tree(&self) -> Result<CordisRuntimeTree, String>;
}

/// Create a reader that obtains the tree through the typed Inspector query protocol.
pub struct QueryCordisRuntimeTreeReader<Q> {
    requester: Q,
}

impl<Q> QueryCordisRuntimeTreeReader<Q> {
    pub fn new(requester: Q) -> Self {
        Self { requester }
    }
}

#[async_trait]
impl<Q> CordisRuntimeTreeReader for QueryCordisRuntimeTreeReader<Q>
where
    Q: InspectorQueryRequester,
{
    async fn get_tree(&self) -> Result<CordisRuntimeTree, String> {
        match self.requester.request(InspectorQuery::CordisTreeGet).await {
            Ok(InspectorQueryResult::CordisTreeGet { tree }) => Ok(tree),
            Err(error) => Err(error.message),
        }
    }
}

/// Shared Host/Client service facade over the realm's source publisher.
#[async_trait]
pub trait InspectorService: Send + Sync {
    /// Publish one JSON observation without waiting for Worker delivery.
    fn publish(&self, topic: &str, payload: Value, monotonic_ms: Option<f64>)
    -> Result<(), String>;
    /// Read-only Cordis topology queries independent of CDP sessions.
    fn cordis_reader(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<CordisRuntimeTree, String>> + Send + '_>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_selection_must_occur_once() {
        let none = Url::parse("ws://127.0.0.1/cdp").unwrap();
        assert_eq!(read_inspector_client_selection(&none).unwrap(), None);
        let one = Url::parse("ws://127.0.0.1/cdp?clientSourceId=client-1").unwrap();
        assert_eq!(
            read_inspector_client_selection(&one)
                .unwrap()
                .unwrap()
                .as_str(),
            "client-1"
        );
        let repeated = Url::parse("ws://127.0.0.1/cdp?clientSourceId=a&clientSourceId=b").unwrap();
        assert_eq!(
            read_inspector_client_selection(&repeated).unwrap_err(),
            "Inspector Client selection must occur once"
        );
    }
}
