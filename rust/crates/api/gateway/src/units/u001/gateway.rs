//! Dynamic Remote-method validation, authorization, lookup resolution, and dispatch.
//!
//! Cordis service reflection and generated Typert registration are external
//! integration points. This module implements the Gateway-owned behavior that
//! remains after those integrations are narrowed to Rust traits: exact argument
//! shape, codec validation, access-before-resolution, lookup/context provider
//! mismatch detection, unary/stream signature separation, cancellation, and
//! stable failure projection.

use crate::units::u001::access::{AccessRegistry, ResourceReaders, call_resources};
use crate::units::u001::error::{
    RemoteFailure, TypertGatewayError, TypertGatewayErrorCode, remote_cancelled,
};
use crate::units::u001::types::{
    CancelToken, InvocationDescriptor, InvocationParameterSource, InvocationReceiver,
    InvokeRemoteRequest, JsonObject, PeerScope, PrincipalKind, RemoteAccessResource,
    RemoteMethodMode, RemoteUplinkWindow, TypertCodec,
};
use async_trait::async_trait;
use dsh_prelude::serde_json::Value;
use futures::StreamExt;
use futures::stream::{self, BoxStream};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::units::u001::uplink::UplinkInbox;

/// Lookup provider facade owned by the Typert registry migration unit.
#[async_trait]
pub trait LookupProvider: Send + Sync + fmt::Debug {
    /// Provider key.
    fn key(&self) -> &str;
    /// Wire field required by the strict descriptor.
    fn wire(&self) -> &str;
    /// Strict wire type identity when the provider is generated.
    fn wire_type_symbol(&self) -> Option<&str>;
    /// Resolve one validated wire identity.
    async fn resolve(&self, identity: Value) -> Result<Option<Value>, RemoteFailure>;
}

/// Context provider facade owned by the Typert registry migration unit.
#[async_trait]
pub trait ContextProvider: Send + Sync + fmt::Debug {
    /// Provider key.
    fn key(&self) -> &str;
    /// Wire field required by the strict descriptor.
    fn wire(&self) -> &str;
    /// Strict wire type identity when the provider is generated.
    fn wire_type_symbol(&self) -> Option<&str>;
    /// Resource kind the identity names.
    fn resource(&self) -> Option<&str>;
    /// Resolve one validated identity to the opaque scoped-context token used by the service implementation.
    async fn resolve(&self, identity: Value) -> Result<Option<String>, RemoteFailure>;
}

/// Provider registry used by dispatch. Integration agents populate it from the
/// canonical Typert registry rather than duplicating registration behavior here.
#[derive(Default)]
pub struct ProviderRegistry {
    lookups: HashMap<String, Arc<dyn LookupProvider>>,
    contexts: HashMap<String, Arc<dyn ContextProvider>>,
}

impl fmt::Debug for ProviderRegistry {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("ProviderRegistry")
            .field("lookups", &self.lookups.keys().collect::<Vec<_>>())
            .field("contexts", &self.contexts.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl ProviderRegistry {
    /// Register or replace a lookup provider.
    pub fn register_lookup(&mut self, provider: Arc<dyn LookupProvider>) {
        self.lookups.insert(provider.key().to_owned(), provider);
    }

    /// Register or replace a Context provider.
    pub fn register_context(&mut self, provider: Arc<dyn ContextProvider>) {
        self.contexts.insert(provider.key().to_owned(), provider);
    }

    /// Lookup provider by key.
    pub fn lookup(&self, key: &str) -> Option<&Arc<dyn LookupProvider>> {
        self.lookups.get(key)
    }

    /// Context provider by key.
    pub fn context(&self, key: &str) -> Option<&Arc<dyn ContextProvider>> {
        self.contexts.get(key)
    }
}

/// Remote-access decision facade owned by `dsh-api-remote-access`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteAccessDecision {
    /// Admit the invocation or event.
    Allow,
    /// Deny with a stable machine-readable reason.
    Deny { reason: String },
}

/// Access decision service facade.
pub trait RemoteAccessService: Send + Sync + fmt::Debug {
    /// Decide whether a principal may perform an action on complete resources.
    fn decide(
        &self,
        principal: &crate::units::u001::types::Principal,
        action: &str,
        resources: &[RemoteAccessResource],
        args: Option<&JsonObject>,
    ) -> RemoteAccessDecision;
}

/// Invocation context visible to a receiving Rust service method.
pub struct GatewayInvocation {
    /// Original decoded request metadata.
    pub namespace: String,
    /// Original decoded method name.
    pub method: String,
    /// Original wire arguments before lookup/context resolution.
    pub wire_args: JsonObject,
    /// Service key of the receiver.
    pub service: String,
    /// Peer the call speaks for.
    pub peer: PeerScope,
    /// Cancellation joined from carrier, logical stream, and Peer lifetime by the caller.
    pub signal: CancelToken,
    /// Scoped context token when this is a Context method.
    pub context: Option<String>,
    /// Carrier-provided uplink frame capacity, absent on carriers without one.
    pub uplink_window: Option<RemoteUplinkWindow>,
    /// Carrier uplink. `take_uplink` enforces the original once-per-call rule.
    uplink: Mutex<Option<UplinkInbox>>,
    /// Generated uplink item codec, or the SRC JSON boundary when undeclared.
    uplink_codec: TypertCodec,
    uplink_taken: AtomicBool,
}

impl fmt::Debug for GatewayInvocation {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("GatewayInvocation")
            .field("namespace", &self.namespace)
            .field("method", &self.method)
            .field("service", &self.service)
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}

impl GatewayInvocation {
    /// Take the single-consumer decoded uplink. A second call is an error,
    /// exactly as `invocation.uplink()` is in the TypeScript implementation.
    /// Calls without a carrier uplink receive an already-ended uplink.
    pub fn take_uplink(&self) -> Result<InvocationUplink, RemoteFailure> {
        if self.uplink_taken.swap(true, Ordering::SeqCst) {
            return Err(RemoteFailure::new(
                "gateway/internal",
                format!(
                    "typert gateway: {}/{}: invocation.uplink() is available once per call",
                    self.namespace, self.method
                ),
            ));
        }
        let inbox = self
            .uplink
            .lock()
            .ok()
            .and_then(|mut uplink| uplink.take())
            .ok_or_else(|| {
                RemoteFailure::new(
                    "gateway/internal",
                    format!(
                        "typert gateway: {}/{}: invocation.uplink() is available once per call",
                        self.namespace, self.method
                    ),
                )
            })?;
        if !inbox.take() {
            return Err(RemoteFailure::new(
                "gateway/internal",
                format!(
                    "typert gateway: {}/{}: Remote stream uplink inbox already has a consumer",
                    self.namespace, self.method
                ),
            ));
        }
        Ok(InvocationUplink {
            inbox,
            codec: self.uplink_codec.clone(),
            endpoint: format!("{}/{}", self.namespace, self.method),
            closed: false,
        })
    }

    /// Close the carrier uplink when the downlink/method lifetime ends. If the
    /// method took the facade this closes the shared queue underneath it.
    pub fn close(&self) {
        if let Ok(mut uplink) = self.uplink.lock() {
            if let Some(inbox) = uplink.take() {
                inbox.close();
            }
        }
    }
}

/// Decoded single-consumer uplink visible to one business invocation.
pub struct InvocationUplink {
    inbox: UplinkInbox,
    codec: TypertCodec,
    endpoint: String,
    closed: bool,
}

impl InvocationUplink {
    /// Read the next item after boundary validation. A codec rejection fails the
    /// complete logical stream with `gateway/input-invalid` and field `uplink`.
    pub async fn next(&mut self) -> Result<Option<Option<Value>>, RemoteFailure> {
        if self.closed {
            return Ok(None);
        }
        let Some(item) = self.inbox.next().await? else {
            self.closed = true;
            return Ok(None);
        };
        match self.codec.decode_uplink(item) {
            Ok(item) => Ok(Some(item)),
            Err(_) => {
                let error = TypertGatewayError::new(
                    TypertGatewayErrorCode::InputInvalid,
                    &self.endpoint,
                    "wire field \"uplink\" failed boundary validation",
                )
                .field("uplink")
                .remote_failure();
                self.inbox.violate(error.clone());
                Err(error)
            }
        }
    }

    /// Stop reading and drop unread uplink items.
    pub fn close(&mut self) {
        self.closed = true;
        self.inbox.close();
    }
}

impl Drop for InvocationUplink {
    fn drop(&mut self) {
        self.close();
    }
}

/// Dynamically registered Remote method implementation.
#[async_trait]
pub trait RemoteMethodHandler: Send + Sync {
    /// Invoke a unary method with positional arguments already resolved.
    async fn invoke(
        &self,
        args: Vec<Value>,
        invocation: Arc<GatewayInvocation>,
    ) -> Result<Value, RemoteFailure>;

    /// Open a stream method. Implementations return a stream of either business
    /// values or stable Remote failures. The default is the signature failure
    /// used when a stream-capable transport reaches a unary implementation.
    async fn open_stream(
        &self,
        _args: Vec<Value>,
        _invocation: Arc<GatewayInvocation>,
    ) -> Result<BoxStream<'static, Result<Option<Value>, RemoteFailure>>, RemoteFailure> {
        Err(RemoteFailure::new(
            "gateway/signature-invalid",
            "stream Remote methods must be opened through the stream carrier",
        ))
    }
}

/// One exported endpoint. Multiple registrations are retained so ambiguity is
/// reported at invocation time, matching independently activated Services.
pub struct RegisteredRemoteMethod {
    /// Strict or SRC-derived invocation descriptor.
    pub descriptor: InvocationDescriptor,
    /// Method-declared resource readers.
    pub resources: ResourceReaders,
    /// Business implementation.
    pub handler: Arc<dyn RemoteMethodHandler>,
}

/// Validation and dispatch engine for live Remote methods.
pub struct TypertGatewayDispatcher {
    methods: HashMap<String, Vec<RegisteredRemoteMethod>>,
    withdrawn: HashMap<String, InvocationDescriptor>,
    /// Access resource declarations projected from the Typert registry.
    pub access_registry: AccessRegistry,
    /// Lookup and Context providers.
    pub providers: ProviderRegistry,
    /// Authorization facade. Absence denies every non-owner call.
    pub remote_access: Option<Arc<dyn RemoteAccessService>>,
}

impl fmt::Debug for TypertGatewayDispatcher {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("TypertGatewayDispatcher")
            .field("methods", &self.methods.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl Default for TypertGatewayDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl TypertGatewayDispatcher {
    /// Construct an empty dispatcher.
    pub fn new() -> Self {
        Self {
            methods: HashMap::new(),
            withdrawn: HashMap::new(),
            access_registry: AccessRegistry::default(),
            providers: ProviderRegistry::default(),
            remote_access: None,
        }
    }

    /// Register one active method export.
    pub fn register(&mut self, method: RegisteredRemoteMethod) {
        self.methods
            .entry(method.descriptor.endpoint())
            .or_default()
            .push(method);
    }

    /// Record that a strict definition was withdrawn. SRC fallback is then forbidden.
    pub fn withdraw(&mut self, descriptor: InvocationDescriptor) {
        let endpoint = descriptor.endpoint();
        self.methods.remove(&endpoint);
        self.withdrawn.insert(endpoint, descriptor);
    }

    /// Whether this endpoint is claimed by an active or previously seen definition.
    pub fn claims_endpoint(&self, endpoint: &str) -> bool {
        endpoint == "$events/result"
            || self.methods.contains_key(endpoint)
            || self.withdrawn.contains_key(endpoint)
    }

    /// Invoke one unary method and return its business result before output encoding.
    pub async fn invoke(&self, request: InvokeRemoteRequest) -> Result<Value, RemoteFailure> {
        let (value, _) = self.invoke_with_result_codec(request).await?;
        Ok(value)
    }

    /// Invoke one unary method and retain its result codec for a carrier. The
    /// public direct invocation returns business values unchanged; only wire
    /// carriers apply output encoding.
    pub async fn invoke_with_result_codec(
        &self,
        request: InvokeRemoteRequest,
    ) -> Result<(Value, crate::units::u001::types::TypertCodec), RemoteFailure> {
        let prepared = self.prepare(request, None).await?;
        if prepared.descriptor.mode.is_some() {
            return Err(gateway_error(
                TypertGatewayErrorCode::SignatureInvalid,
                &prepared.endpoint,
                "stream Remote methods must be opened through the stream carrier",
            ));
        }
        let codec = prepared.descriptor.result.clone();
        let invocation = Arc::clone(&prepared.invocation);
        let result = prepared
            .method
            .handler
            .invoke(prepared.args, Arc::clone(&invocation))
            .await;
        invocation.close();
        match result {
            Ok(value) => Ok((value, codec)),
            Err(_error) if invocation.signal.is_cancelled() => Err(remote_cancelled(
                &prepared.endpoint,
                invocation.signal.reason().as_deref(),
            )),
            Err(error) => Err(error),
        }
    }

    /// Open one stream method.
    pub async fn stream(
        &self,
        request: InvokeRemoteRequest,
        uplink: Option<UplinkInbox>,
    ) -> Result<BoxStream<'static, Result<Option<Value>, RemoteFailure>>, RemoteFailure> {
        let prepared = self.prepare(request, uplink).await?;
        if prepared.descriptor.mode != Some(RemoteMethodMode::Stream) {
            return Err(gateway_error(
                TypertGatewayErrorCode::SignatureInvalid,
                &prepared.endpoint,
                "unary Remote methods cannot be opened through the stream carrier",
            ));
        }
        let invocation = Arc::clone(&prepared.invocation);
        let opened = prepared
            .method
            .handler
            .open_stream(prepared.args, Arc::clone(&invocation))
            .await;
        let source = match opened {
            Ok(source) => source,
            Err(error) => {
                invocation.close();
                if invocation.signal.is_cancelled() {
                    return Err(remote_cancelled(
                        &prepared.endpoint,
                        invocation.signal.reason().as_deref(),
                    ));
                }
                return Err(error);
            }
        };
        Ok(cancellable_stream(source, prepared.endpoint, invocation))
    }

    async fn prepare(
        &self,
        request: InvokeRemoteRequest,
        uplink: Option<UplinkInbox>,
    ) -> Result<PreparedInvocation, RemoteFailure> {
        let endpoint = request.endpoint();
        assert_peer_live(&request.peer, &endpoint)?;
        let method = self.resolve_method(&endpoint)?;
        let descriptor = &method.descriptor;
        assert_exact_arguments(&request.args, descriptor, &endpoint)?;
        let validated = validate_arguments(descriptor, &request.args, &endpoint)?;

        if request.peer.principal.kind != PrincipalKind::Owner {
            let access_signal = request.signal.clone().unwrap_or_default();
            let resources = call_resources(
                &self.access_registry,
                Some(&method.resources),
                descriptor,
                &validated,
                &access_signal,
            );
            let decision = match resources {
                None => RemoteAccessDecision::Deny {
                    reason: "resource-invalid".to_owned(),
                },
                Some(resources) => match &self.remote_access {
                    None => RemoteAccessDecision::Deny {
                        reason: "access-unavailable".to_owned(),
                    },
                    Some(access) => access.decide(
                        &request.peer.principal,
                        &endpoint,
                        &resources,
                        Some(&validated),
                    ),
                },
            };
            if let RemoteAccessDecision::Deny { reason } = decision {
                let mut details = dsh_prelude::serde_json::Map::new();
                details.insert("action".to_owned(), Value::String(endpoint.clone()));
                details.insert("reason".to_owned(), Value::String(reason.clone()));
                return Err(RemoteFailure::with_details(
                    "remote-access/denied",
                    format!("remote access: {endpoint}: access denied ({reason})"),
                    details,
                ));
            }
        }

        let context = self
            .resolve_receiver_context(descriptor, &validated, &endpoint)
            .await?;
        let mut args = Vec::with_capacity(descriptor.parameters.len());
        for parameter in &descriptor.parameters {
            args.push(
                self.resolve_parameter(parameter, &validated, &endpoint)
                    .await?,
            );
        }

        let signal = request.signal.clone().unwrap_or_default();
        if request.peer.signal.is_cancelled() {
            signal.cancel("calling Peer disposed");
        }
        let uplink_window = request.uplink_window;
        let uplink_codec = descriptor
            .uplink
            .as_ref()
            .map(|uplink| uplink.codec.clone())
            .unwrap_or(TypertCodec::SrcJson);
        let uplink = uplink.or_else(|| {
            // Unary calls and in-process callers without a carrier uplink still
            // receive the once-only uplink facade; it is already half-closed.
            let inbox = UplinkInbox::new(0, endpoint.clone(), signal.clone(), |_| {});
            inbox.end();
            Some(inbox)
        });
        let invocation = Arc::new(GatewayInvocation {
            namespace: request.namespace,
            method: request.method,
            wire_args: request.args,
            service: descriptor.service.clone(),
            peer: request.peer,
            signal,
            context,
            uplink_window,
            uplink: Mutex::new(uplink),
            uplink_codec,
            uplink_taken: AtomicBool::new(false),
        });
        Ok(PreparedInvocation {
            endpoint,
            descriptor: descriptor.clone(),
            method: method.into(),
            args,
            invocation,
        })
    }

    fn resolve_method(&self, endpoint: &str) -> Result<&RegisteredRemoteMethod, RemoteFailure> {
        if self.withdrawn.contains_key(endpoint) {
            return Err(gateway_error(
                TypertGatewayErrorCode::DefinitionUnavailable,
                endpoint,
                "its strict definition was withdrawn and SRC fallback is forbidden",
            ));
        }
        let candidates = self.methods.get(endpoint).map(Vec::as_slice).unwrap_or(&[]);
        match candidates {
            [] => Err(gateway_error(
                TypertGatewayErrorCode::InvocationUnavailable,
                endpoint,
                "no active Remote method exports this endpoint",
            )),
            [one] => Ok(one),
            many => {
                let mut services = many
                    .iter()
                    .map(|candidate| candidate.descriptor.service.clone())
                    .collect::<Vec<_>>();
                services.sort();
                Err(gateway_error(
                    TypertGatewayErrorCode::AmbiguousEndpoint,
                    endpoint,
                    format!(
                        "multiple active Services export this endpoint: {}",
                        services.join(", ")
                    ),
                ))
            }
        }
    }

    async fn resolve_receiver_context(
        &self,
        descriptor: &InvocationDescriptor,
        args: &JsonObject,
        endpoint: &str,
    ) -> Result<Option<String>, RemoteFailure> {
        let InvocationReceiver::Context {
            context,
            wire,
            codec,
        } = &descriptor.invocation
        else {
            return Ok(None);
        };
        let provider = self.providers.context(context).ok_or_else(|| {
            TypertGatewayError::new(
                TypertGatewayErrorCode::ContextUnavailable,
                endpoint,
                format!("Context provider {context:?} is unavailable"),
            )
            .field(wire.clone())
            .remote_failure()
        })?;
        if provider.wire() != wire
            || (codec.type_symbol().is_some() && provider.wire_type_symbol() != codec.type_symbol())
        {
            return Err(TypertGatewayError::new(
                TypertGatewayErrorCode::ProviderMismatch,
                endpoint,
                format!("Context provider {context:?} does not match its strict definition"),
            )
            .field(wire.clone())
            .remote_failure());
        }
        let identity = codec
            .decode(args.get(wire).cloned().unwrap_or(Value::Null))
            .map_err(|_| input_invalid(endpoint, wire))?;
        let resolved = provider.resolve(identity).await.map_err(|cause| {
            if cause.code.starts_with("gateway/") || cause.code.starts_with("remote-access/") {
                return cause;
            }
            TypertGatewayError::new(
                TypertGatewayErrorCode::ContextFailed,
                endpoint,
                format!("Context provider {context:?} failed"),
            )
            .field(wire.clone())
            .remote_failure()
        })?;
        resolved.map(Some).ok_or_else(|| {
            TypertGatewayError::new(
                TypertGatewayErrorCode::ContextNotFound,
                endpoint,
                format!("Context provider {context:?} did not resolve the requested identity"),
            )
            .field(wire.clone())
            .remote_failure()
        })
    }

    async fn resolve_parameter(
        &self,
        parameter: &crate::units::u001::types::InvocationParameterDescriptor,
        args: &JsonObject,
        endpoint: &str,
    ) -> Result<Value, RemoteFailure> {
        let Some(wire_value) = args.get(&parameter.wire) else {
            return Ok(Value::Null);
        };
        if parameter.source == InvocationParameterSource::Json {
            return Ok(wire_value.clone());
        }
        let decoded = parameter
            .codec
            .decode(wire_value.clone())
            .map_err(|_| input_invalid(endpoint, &parameter.wire))?;
        let field_error = |code, message: String| {
            TypertGatewayError::new(code, endpoint, message)
                .field(parameter.wire.clone())
                .remote_failure()
        };
        let key = parameter.lookup.clone().ok_or_else(|| {
            field_error(
                TypertGatewayErrorCode::LookupUnavailable,
                format!("lookup parameter {:?} has no provider key", parameter.name),
            )
        })?;
        let provider = self.providers.lookup(&key).ok_or_else(|| {
            field_error(
                TypertGatewayErrorCode::LookupUnavailable,
                format!("lookup provider {key:?} is unavailable"),
            )
        })?;
        if provider.wire() != parameter.wire
            || (parameter.codec.type_symbol().is_some()
                && provider.wire_type_symbol() != parameter.codec.type_symbol())
        {
            return Err(field_error(
                TypertGatewayErrorCode::ProviderMismatch,
                format!("lookup provider {key:?} does not match its strict definition"),
            ));
        }
        let resolved = provider.resolve(decoded).await.map_err(|cause| {
            if cause.code.starts_with("gateway/") || cause.code.starts_with("remote-access/") {
                return cause;
            }
            field_error(
                TypertGatewayErrorCode::LookupFailed,
                format!("lookup provider {key:?} failed"),
            )
        })?;
        resolved.ok_or_else(|| {
            field_error(
                TypertGatewayErrorCode::LookupNotFound,
                format!("lookup provider {key:?} did not resolve the requested identity"),
            )
        })
    }
}

struct StreamCloseGuard(Arc<GatewayInvocation>);

impl Drop for StreamCloseGuard {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct CancellableStreamState {
    source: BoxStream<'static, Result<Option<Value>, RemoteFailure>>,
    invocation: Arc<GatewayInvocation>,
    endpoint: String,
    finished: bool,
    _close_guard: StreamCloseGuard,
}

/// Attach invocation lifetime semantics to a business stream. Cancellation wins
/// even while the source is pending; natural completion, a terminal failure, or
/// consumer drop closes the uplink before the iterator is released.
fn cancellable_stream(
    source: BoxStream<'static, Result<Option<Value>, RemoteFailure>>,
    endpoint: String,
    invocation: Arc<GatewayInvocation>,
) -> BoxStream<'static, Result<Option<Value>, RemoteFailure>> {
    let state = CancellableStreamState {
        source,
        invocation: Arc::clone(&invocation),
        endpoint,
        finished: false,
        _close_guard: StreamCloseGuard(invocation),
    };
    stream::unfold(state, |mut state| async move {
        if state.finished {
            return None;
        }
        if state.invocation.signal.is_cancelled() {
            state.invocation.close();
            state.finished = true;
            let error = remote_cancelled(&state.endpoint, state.invocation.signal.reason().as_deref());
            return Some((Err(error), state));
        }
        tokio::select! {
            _ = state.invocation.signal.wait() => {
                state.invocation.close();
                state.finished = true;
                let error = remote_cancelled(&state.endpoint, state.invocation.signal.reason().as_deref());
                Some((Err(error), state))
            }
            item = state.source.next() => {
                match item {
                    Some(Ok(value)) => Some((Ok(value), state)),
                    Some(Err(error)) => {
                        state.invocation.close();
                        state.finished = true;
                        Some((Err(error), state))
                    }
                    None => {
                        state.invocation.close();
                        None
                    }
                }
            }
        }
    }).boxed()
}

struct PreparedInvocation {
    endpoint: String,
    descriptor: InvocationDescriptor,
    method: RegisteredRemoteMethodReference,
    args: Vec<Value>,
    invocation: Arc<GatewayInvocation>,
}

// A reference clone is required because the handler is shared while descriptor
// data is cloned into the prepared invocation.
struct RegisteredRemoteMethodReference {
    descriptor: InvocationDescriptor,
    handler: Arc<dyn RemoteMethodHandler>,
}

impl Clone for RegisteredRemoteMethodReference {
    fn clone(&self) -> Self {
        Self {
            descriptor: self.descriptor.clone(),
            handler: Arc::clone(&self.handler),
        }
    }
}

impl From<&RegisteredRemoteMethod> for RegisteredRemoteMethodReference {
    fn from(value: &RegisteredRemoteMethod) -> Self {
        Self {
            descriptor: value.descriptor.clone(),
            handler: Arc::clone(&value.handler),
        }
    }
}

fn assert_peer_live(peer: &PeerScope, endpoint: &str) -> Result<(), RemoteFailure> {
    if peer.signal.is_cancelled() {
        Err(gateway_error(
            TypertGatewayErrorCode::PeerDisposed,
            endpoint,
            "the calling Peer has been disposed",
        ))
    } else {
        Ok(())
    }
}

fn assert_exact_arguments(
    args: &JsonObject,
    descriptor: &InvocationDescriptor,
    endpoint: &str,
) -> Result<(), RemoteFailure> {
    let mut expected = descriptor
        .parameters
        .iter()
        .map(|parameter| parameter.wire.clone())
        .collect::<Vec<_>>();
    if let InvocationReceiver::Context { wire, .. } = &descriptor.invocation {
        expected.push(wire.clone());
    }
    let extra = args
        .keys()
        .filter(|key| !expected.iter().any(|candidate| candidate == *key))
        .cloned()
        .collect::<Vec<_>>();
    let missing = expected
        .iter()
        .filter(|key| {
            if args.contains_key(*key) {
                return false;
            }
            descriptor.parameters.iter().any(|parameter| {
                parameter.wire == **key
                    && parameter.source == InvocationParameterSource::Json
                    && (parameter.accepts_undefined || parameter.codec.is_src_json())
            }) == false
        })
        .cloned()
        .collect::<Vec<_>>();
    if extra.is_empty() && missing.is_empty() {
        return Ok(());
    }
    let mut clauses = Vec::new();
    if !missing.is_empty() {
        clauses.push(format!(
            "missing {}",
            missing
                .iter()
                .map(|key| format!("{key:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !extra.is_empty() {
        clauses.push(format!(
            "unexpected {}",
            extra
                .iter()
                .map(|key| format!("{key:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Err(gateway_error(
        TypertGatewayErrorCode::ArgumentsInvalid,
        endpoint,
        format!(
            "args fields do not match the descriptor: {}",
            clauses.join("; ")
        ),
    ))
}

/// Decode every present JSON argument once through its parameter codec. Lookup
/// and Context identities remain wire values until after the access decision.
fn validate_arguments(
    descriptor: &InvocationDescriptor,
    args: &JsonObject,
    endpoint: &str,
) -> Result<JsonObject, RemoteFailure> {
    let mut entries = JsonObject::new();
    if let InvocationReceiver::Context { wire, .. } = &descriptor.invocation {
        if let Some(value) = args.get(wire) {
            entries.insert(wire.clone(), value.clone());
        }
    }
    for parameter in &descriptor.parameters {
        let Some(value) = args.get(&parameter.wire) else {
            continue;
        };
        let decoded = if parameter.source == InvocationParameterSource::Json {
            parameter
                .codec
                .decode(value.clone())
                .map_err(|_| input_invalid(endpoint, &parameter.wire))?
        } else {
            value.clone()
        };
        entries.insert(parameter.wire.clone(), decoded);
    }
    Ok(entries)
}

fn input_invalid(endpoint: &str, field: &str) -> RemoteFailure {
    let mut error = TypertGatewayError::new(
        TypertGatewayErrorCode::InputInvalid,
        endpoint,
        format!("wire field {field:?} failed boundary validation"),
    );
    error.field = Some(field.to_owned());
    error.remote_failure()
}

fn gateway_error(
    code: TypertGatewayErrorCode,
    endpoint: &str,
    message: impl Into<String>,
) -> RemoteFailure {
    TypertGatewayError::new(code, endpoint, message).remote_failure()
}
