//! Client projection of generated Remote descriptors.
//!
//! Cordis namespace mounting is an integration concern; this module owns the
//! executable invocation behavior behind that seam: exact business-argument
//! preparation, scoped-context identity injection, mount withdrawal, unary
//! result folding, stream-handle lifecycle, uplink validation, and cancellation.

use crate::units::u001::client_events::ClientUnaryRpc;
use crate::units::u001::client_stream::{
    ClientUplinkQueue, LogicalRemoteStream, RemoteStreamMuxClient,
};
use crate::units::u001::error::RemoteFailure;
use crate::units::u001::types::{
    CancelToken, InvocationDescriptor, InvocationParameterSource, InvocationReceiver, JsonObject,
    RemoteMethodMode,
};
use dsh_prelude::serde_json::{Value, json};
use futures::Stream;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll};

/// Shared mount/disposal state of one generated method installation.
#[derive(Clone, Debug)]
pub struct MountToken {
    inner: Arc<MountState>,
}

#[derive(Debug)]
struct MountState {
    active: Mutex<bool>,
    abort: CancelToken,
}

impl MountToken {
    /// Create an active mount.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(MountState {
                active: Mutex::new(true),
                abort: CancelToken::new(),
            }),
        }
    }

    /// Withdraw this mount and cancel in-flight caller-joined signals.
    pub fn withdraw(&self) {
        if let Ok(mut active) = self.inner.active.lock() {
            *active = false;
        }
        self.inner.abort.cancel("Remote method withdrawn");
    }

    /// Whether this installation is still mounted.
    pub fn active(&self) -> bool {
        self.inner
            .active
            .lock()
            .map(|active| *active)
            .unwrap_or(false)
    }

    /// Lifetime joined into every invocation.
    pub fn signal(&self) -> CancelToken {
        self.inner.abort.clone()
    }
}

impl Default for MountToken {
    fn default() -> Self {
        Self::new()
    }
}

/// Client Context adapter facade owned by Typert integration.
pub trait ClientContextAdapter: Send + Sync {
    /// Resolve the identity of the caller's current Context, when it is in scope.
    fn identity(&self) -> Option<Value>;
}

/// Invocation owner backed by Connection unary RPC and the stream mux.
pub struct ClientRemoteInvoker {
    /// Unary Connection facade.
    pub rpc: Arc<dyn ClientUnaryRpc>,
    /// Multiplexed stream carrier.
    pub streams: RemoteStreamMuxClient,
}

/// Scoped projection selected from a strict descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedProjection {
    /// Context provider key.
    pub context: String,
    /// Identity wire field.
    pub wire: String,
    /// Positional parameter omitted for a generated scope call.
    pub parameter_index: Option<usize>,
}

/// Derive a descriptor's scoped projection exactly as the TypeScript client.
pub fn scoped_projection(
    descriptor: &InvocationDescriptor,
) -> Result<Option<ScopedProjection>, RemoteFailure> {
    if let InvocationReceiver::Context { context, wire, .. } = &descriptor.invocation {
        return Ok(Some(ScopedProjection {
            context: context.clone(),
            wire: wire.clone(),
            parameter_index: None,
        }));
    }
    let Some(scope) = &descriptor.scope else {
        return Ok(None);
    };
    let lookups = descriptor
        .parameters
        .iter()
        .enumerate()
        .filter(|(_, parameter)| parameter.source == InvocationParameterSource::Lookup)
        .collect::<Vec<_>>();
    if lookups.len() != 1 {
        return Err(scope_shape_error(descriptor));
    }
    let (index, parameter) = lookups[0];
    if parameter.wire != scope.wire || parameter.lookup.as_deref() != Some(scope.context.as_str()) {
        return Err(scope_shape_error(descriptor));
    }
    Ok(Some(ScopedProjection {
        context: scope.context.clone(),
        wire: scope.wire.clone(),
        parameter_index: Some(index),
    }))
}

fn scope_shape_error(descriptor: &InvocationDescriptor) -> RemoteFailure {
    RemoteFailure::new(
        "gateway/internal",
        format!(
            "client api: generated Remote {} scope must select its only lookup parameter",
            descriptor.endpoint()
        ),
    )
}

fn internal(message: impl Into<String>) -> RemoteFailure {
    RemoteFailure::new("gateway/internal", message)
}

/// Failure for a namespace retired before or during a call.
pub fn withdrawn(endpoint: &str) -> RemoteFailure {
    internal(format!(
        "client api: Remote method {endpoint} is no longer mounted"
    ))
}

/// Carrier throw folded into the unary error branch.
pub fn carrier_failure(endpoint: &str, error: &RemoteFailure) -> RemoteFailure {
    internal(format!("client api: {endpoint} failed: {}", error.message))
}

/// Caller-aborted unary invocation folded into the cancellation branch.
pub fn cancelled_failure(endpoint: &str) -> RemoteFailure {
    RemoteFailure::new(
        "gateway/cancelled",
        format!("client api: Remote invocation {endpoint:?} was aborted"),
    )
}

/// Arguments and cancellation prepared for one invocation.
pub struct PreparedClientInvocation {
    /// Canonical endpoint.
    pub endpoint: String,
    /// Exact wire arguments; absent optional values omit keys.
    pub args: JsonObject,
    /// Joined mount/caller cancellation.
    pub signal: CancelToken,
}

/// Validate arity, inject scoped identity, omit absent optional inputs, and join cancellation.
pub fn prepare_client_invocation(
    descriptor: &InvocationDescriptor,
    projection: Option<&ScopedProjection>,
    token: &MountToken,
    values: &[Option<Value>],
    caller_signal: Option<CancelToken>,
    adapter: Option<&dyn ClientContextAdapter>,
) -> Result<PreparedClientInvocation, RemoteFailure> {
    let endpoint = descriptor.endpoint();
    let expected = descriptor.parameters.len()
        - usize::from(
            projection
                .and_then(|projection| projection.parameter_index)
                .is_some(),
        );
    if values.len() != expected {
        let contract = if descriptor.cancellation {
            format!("{expected} business argument(s) plus an optional cancellation token")
        } else {
            format!("{expected} argument(s)")
        };
        return Err(internal(format!(
            "client api: {endpoint} expected {contract}, got {}",
            values.len()
        )));
    }
    let mut args = JsonObject::new();
    if let Some(projection) = projection {
        if projection.parameter_index.is_some()
            || matches!(descriptor.invocation, InvocationReceiver::Context { .. })
        {
            let identity = adapter
                .and_then(ClientContextAdapter::identity)
                .ok_or_else(|| {
                    internal(format!(
                        "client api: {endpoint} requires a {:?} Context",
                        projection.context,
                    ))
                })?;
            args.insert(projection.wire.clone(), identity);
        }
    }
    let mut value_index = 0;
    for (parameter_index, parameter) in descriptor.parameters.iter().enumerate() {
        if Some(parameter_index) == projection.and_then(|projection| projection.parameter_index) {
            continue;
        }
        // `None` is the Rust representation of a JavaScript `undefined`
        // business argument: optional fields omit their wire key, while a
        // present JSON null remains a real value.
        if let Some(value) = &values[value_index] {
            args.insert(parameter.wire.clone(), value.clone());
        }
        value_index += 1;
    }
    let signal = match caller_signal {
        Some(caller) => {
            let joined = CancelToken::new();
            let mount = token.signal();
            let joined_wait = joined.clone();
            let joined_cancel = joined.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = mount.wait() => joined_cancel.cancel("Remote method withdrawn"),
                    _ = caller.wait() => joined_cancel.cancel("caller aborted"),
                    _ = joined_wait.wait() => {},
                }
            });
            joined
        }
        None => token.signal(),
    };
    Ok(PreparedClientInvocation {
        endpoint,
        args,
        signal,
    })
}

impl ClientRemoteInvoker {
    /// Invoke one unary generated method and fold carrier/caller cancellation
    /// into result errors exactly as the TypeScript face.
    pub async fn invoke(
        &self,
        descriptor: &InvocationDescriptor,
        prepared: PreparedClientInvocation,
        token: MountToken,
    ) -> Result<Value, RemoteFailure> {
        let endpoint = prepared.endpoint.clone();
        if !token.active() {
            return Err(withdrawn(&endpoint));
        }
        let payload = json!({ "args": prepared.args });
        let signal = prepared.signal.clone();
        let response = self
            .rpc
            .call("/api", &endpoint, payload, signal.clone())
            .await;
        match response {
            Err(error) => Err(if signal.is_cancelled() {
                cancelled_failure(&endpoint)
            } else {
                carrier_failure(&endpoint, &error)
            }),
            Ok(Err(error)) => Err(error),
            Ok(Ok(value)) => {
                if !token.active() {
                    return Err(withdrawn(&endpoint));
                }
                if signal.is_cancelled() {
                    return Err(cancelled_failure(&endpoint));
                }
                descriptor.result.decode_output(value).map_err(|_| {
                    RemoteFailure::with_details(
                        "gateway/result-invalid",
                        format!("typert gateway: {endpoint}: result failed boundary validation"),
                        json!({ "endpoint": endpoint, "field": "result" })
                            .as_object()
                            .expect("object")
                            .clone(),
                    )
                })
            }
        }
    }

    /// Open one generation of a generated stream method. `send` calls before the
    /// first read queue behind the `open` frame through the uplink queue.
    pub fn invoke_stream(
        &self,
        descriptor: &InvocationDescriptor,
        prepared: PreparedClientInvocation,
        token: MountToken,
    ) -> Result<ClientStreamHandle, RemoteFailure> {
        if descriptor.mode != Some(RemoteMethodMode::Stream) {
            return Err(RemoteFailure::with_details(
                "gateway/signature-invalid",
                format!(
                    "typert gateway: {}: unary Remote methods cannot be opened through the stream carrier",
                    prepared.endpoint
                ),
                json!({ "endpoint": prepared.endpoint })
                    .as_object()
                    .expect("object")
                    .clone(),
            ));
        }
        if !token.active() {
            return Err(withdrawn(&prepared.endpoint));
        }
        let generation = CancelToken::new();
        let combined = CancelToken::new();
        spawn_join(
            combined.clone(),
            vec![prepared.signal.clone(), generation.clone()],
        );
        let uplink = ClientUplinkQueue::new(prepared.endpoint.clone());
        let downlink = self.streams.open(
            prepared.endpoint.clone(),
            json!({ "args": prepared.args }),
            combined,
            Some(uplink.clone()),
        );
        Ok(ClientStreamHandle {
            endpoint: prepared.endpoint,
            downlink: Some(downlink),
            uplink,
            generation,
            token,
            consumed: false,
            disposed: false,
        })
    }
}

fn spawn_join(target: CancelToken, sources: Vec<CancelToken>) {
    tokio::spawn(async move {
        let mut waits = sources
            .into_iter()
            .map(|source| async move { source.wait().await }.boxed())
            .collect::<Vec<_>>();
        async fn wait_target(token: CancelToken) {
            token.wait().await
        }
        use futures::FutureExt;
        waits.push(wait_target(target.clone()).boxed());
        let _ = futures::future::select_all(waits).await;
        if !target.is_cancelled() {
            target.cancel("client stream generation ended");
        }
    });
}

/// One generation of one logical stream. The downlink is single-consumer;
/// `dispose` aborts the generation, closes the uplink, and sends cancellation
/// through the carrier unless a terminal frame already arrived.
pub struct ClientStreamHandle {
    endpoint: String,
    downlink: Option<LogicalRemoteStream>,
    uplink: ClientUplinkQueue,
    generation: CancelToken,
    token: MountToken,
    consumed: bool,
    disposed: bool,
}

impl ClientStreamHandle {
    /// Queue one uplink item. serde JSON values are already lossless JSON.
    pub fn send(&self, item: Value) -> Result<(), RemoteFailure> {
        self.uplink
            .push(Some(item))
            .map_err(|error| internal(error.to_string()))
    }

    /// Queue one top-level undefined uplink item, represented on the wire by an
    /// item frame with no `value` key.
    pub fn send_undefined(&self) -> Result<(), RemoteFailure> {
        self.uplink
            .push(None)
            .map_err(|error| internal(error.to_string()))
    }

    /// Half-close the uplink after queued items.
    pub fn end(&self) {
        self.uplink.end();
    }

    /// Dispose this generation. Idempotent.
    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        self.uplink.close();
        self.generation
            .cancel(format!("client api: {} stream disposed", self.endpoint));
        if let Some(downlink) = self.downlink.take() {
            drop(downlink);
        }
    }

    /// Canonical endpoint.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

impl Stream for ClientStreamHandle {
    type Item = Result<Option<Value>, RemoteFailure>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
    ) -> Poll<Option<Self::Item>> {
        if self.disposed {
            return Poll::Ready(None);
        }
        if self.consumed && self.downlink.is_none() {
            return Poll::Ready(None);
        }
        self.consumed = true;
        let Some(downlink) = self.downlink.as_mut() else {
            return Poll::Ready(None);
        };
        match Pin::new(downlink).poll_next(context) {
            Poll::Ready(Some(Ok(value))) => {
                if !self.token.active() {
                    self.dispose();
                    return Poll::Ready(Some(Err(withdrawn(&self.endpoint))));
                }
                Poll::Ready(Some(Ok(value)))
            }
            Poll::Ready(Some(Err(error))) => {
                self.dispose();
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(None) => {
                self.dispose();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for ClientStreamHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}
