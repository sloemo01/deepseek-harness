//! Carrier-facing composition of dynamic dispatch and Gateway-owned streams.
//!
//! `TypertGatewayRuntime` is the native equivalent of the public `TypertGateway`
//! surface: unary invocation, logical stream opening, `$events` routing, and
//! carrier-safe failure projection. HTTP envelope emission and upgrade admission
//! remain owned by the connection/webserver migration units.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::gateway::TypertGatewayDispatcher;
use crate::units::u001::host_events::RemoteEventBroker;
use crate::units::u001::protocol::{REMOTE_EVENT_RESULT_ENDPOINT, REMOTE_EVENT_STREAM_ENDPOINT};
use crate::units::u001::types::{
    CancelToken, InvokeRemoteRequest, JsonObject, PeerScope, PendingRemoteEventInfo,
    RemoteUplinkWindow,
};
use crate::units::u001::uplink::UplinkInbox;
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use futures::StreamExt;
use futures::stream::BoxStream;

/// Result of a carrier unary call before the Connection envelope is emitted.
#[derive(Clone, Debug, PartialEq)]
pub enum CarrierUnaryResult {
    /// A present JSON value.
    Value(Value),
    /// The business method returned the native equivalent of `undefined`; the
    /// Connection envelope omits the optional `value` field for this case.
    Absent,
}

/// Combined Host dispatcher consumed by WebSocket and in-process carriers.
pub struct TypertGatewayRuntime {
    /// Dynamic Remote-method dispatcher.
    pub dispatcher: TypertGatewayDispatcher,
    /// Forwarded-event broker.
    pub events: RemoteEventBroker,
}

impl TypertGatewayRuntime {
    /// Construct a runtime from its two behavior owners.
    pub fn new(dispatcher: TypertGatewayDispatcher, events: RemoteEventBroker) -> Self {
        Self { dispatcher, events }
    }

    /// Whether this endpoint is claimed by a live/withdrawn definition or the Gateway itself.
    pub fn claims_endpoint(&self, endpoint: &str) -> bool {
        self.dispatcher.claims_endpoint(endpoint)
    }

    /// Whether an answering owner event stream is live.
    pub fn has_live_client(&self) -> bool {
        self.events.has_live_client()
    }

    /// Detached metadata for unsettled forwarded events.
    pub fn pending_remote_events(&self) -> Vec<PendingRemoteEventInfo> {
        self.events.pending_remote_events()
    }

    /// Invoke one unary carrier request. `$events/result` is Gateway-internal and
    /// returns an absent value exactly like the TypeScript `undefined` result.
    pub async fn invoke_carrier(
        &self,
        endpoint: &str,
        payload: &Value,
        peer: PeerScope,
        signal: CancelToken,
    ) -> Result<CarrierUnaryResult, RemoteFailure> {
        if endpoint == REMOTE_EVENT_RESULT_ENDPOINT {
            self.events.dispatch_event_result(payload, &peer)?;
            return Ok(CarrierUnaryResult::Absent);
        }
        let request = remote_request(endpoint, payload, peer, Some(signal), None)?;
        let (value, codec) = self.dispatcher.invoke_with_result_codec(request).await?;
        let encoded = codec
            .encode(value)
            .map_err(|message| RemoteFailure::new("gateway/internal", message))?;
        Ok(CarrierUnaryResult::Value(encoded))
    }

    /// Open one logical stream. `$events` is broker-owned; every other endpoint
    /// is dispatched as a Remote stream method.
    pub async fn open_wire_stream(
        &self,
        endpoint: &str,
        payload: &Value,
        uplink: UplinkInbox,
        peer: PeerScope,
        signal: CancelToken,
        uplink_window: Option<RemoteUplinkWindow>,
    ) -> Result<BoxStream<'static, Result<Option<Value>, RemoteFailure>>, RemoteFailure> {
        if endpoint == REMOTE_EVENT_STREAM_ENDPOINT {
            // Gateway-owned event streams read no uplink. Closing it immediately
            // mirrors `releaseUplink`: later client items are dropped rather than buffered.
            uplink.close();
            let stream = self.events.open_remote_events(payload, peer, signal)?;
            return Ok(stream.map(|value| Ok(Some(value))).boxed());
        }
        let request = remote_request(endpoint, payload, peer, Some(signal), uplink_window)?;
        self.dispatcher.stream(request, Some(uplink)).await
    }

    /// Convert any stream/open failure to the stable carrier shape. Structured
    /// failures already use that shape in native Rust and pass through unchanged.
    pub fn failure(error: &RemoteFailure) -> RemoteFailure {
        error.clone()
    }
}

#[async_trait]
impl crate::units::u001::stream_server::RemoteStreamOpener for TypertGatewayRuntime {
    async fn open(
        &self,
        endpoint: String,
        payload: Value,
        uplink: UplinkInbox,
        peer: PeerScope,
        control: CancelToken,
        window: RemoteUplinkWindow,
    ) -> Result<BoxStream<'static, Result<Option<Value>, RemoteFailure>>, RemoteFailure> {
        self.open_wire_stream(&endpoint, &payload, uplink, peer, control, Some(window))
            .await
    }
}

/// Decode the universal `{ "args": { ... } }` Remote payload and endpoint.
pub fn remote_request(
    endpoint: &str,
    payload: &Value,
    peer: PeerScope,
    signal: Option<CancelToken>,
    uplink_window: Option<RemoteUplinkWindow>,
) -> Result<InvokeRemoteRequest, RemoteFailure> {
    if peer.signal.is_cancelled() {
        let mut details = dsh_prelude::serde_json::Map::new();
        details.insert("endpoint".to_owned(), Value::String(endpoint.to_owned()));
        return Err(RemoteFailure::with_details(
            "gateway/peer-disposed",
            format!("typert gateway: {endpoint}: the calling Peer has been disposed"),
            details,
        ));
    }
    let segments = endpoint.split('/').collect::<Vec<_>>();
    if segments.len() != 2 || segments[0].is_empty() || segments[1].is_empty() {
        return Err(RemoteFailure::new(
            "gateway/internal",
            format!("invalid Remote endpoint {endpoint:?}"),
        ));
    }
    let args = payload
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("args"))
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| {
            RemoteFailure::new(
                "gateway/internal",
                "Remote payload must contain exactly one plain-object args field",
            )
        })?;
    Ok(InvokeRemoteRequest {
        namespace: segments[0].to_owned(),
        method: segments[1].to_owned(),
        args: args as JsonObject,
        uplink_window,
        peer,
        signal,
    })
}
