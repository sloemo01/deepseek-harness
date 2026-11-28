//! Carrier-independent Gateway request, descriptor, and access contracts.
//!
//! Cordis and generated Typert reflection are owned by other migration units.
//! The types in this module are deliberately narrow, executable facades: they
//! carry the same wire fields and decision points while allowing this crate's
//! dispatcher and transport to be implemented and tested before those units land.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

/// JSON object alias used at every wire boundary.
pub type JsonObject = Map<String, Value>;

/// Cancellation token with the lifecycle role of a JavaScript `AbortSignal`.
/// Cancellation is monotonic, clonable, and wakes asynchronous readers.
#[derive(Clone, Debug)]
pub struct CancelToken {
    inner: Arc<CancelState>,
}

#[derive(Debug)]
struct CancelState {
    aborted: AtomicBool,
    reason: Mutex<Option<String>>,
    notify: Notify,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    /// Create a live token.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(CancelState {
                aborted: AtomicBool::new(false),
                reason: Mutex::new(None),
                notify: Notify::new(),
            }),
        }
    }

    /// Create an already-cancelled token.
    pub fn cancelled(reason: impl Into<String>) -> Self {
        let token = Self::new();
        token.cancel(reason);
        token
    }

    /// Cancel the token. The first reason wins, matching abort-signal monotonicity.
    /// The reason is published before the aborted bit so a woken reader never
    /// observes cancellation without its reason.
    pub fn cancel(&self, reason: impl Into<String>) {
        if let Ok(mut slot) = self.inner.reason.lock() {
            if self.inner.aborted.load(Ordering::SeqCst) {
                return;
            }
            if slot.is_none() {
                *slot = Some(reason.into());
            }
            self.inner.aborted.store(true, Ordering::SeqCst);
        } else {
            self.inner.aborted.store(true, Ordering::SeqCst);
        }
        self.inner.notify.notify_waiters();
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.inner.aborted.load(Ordering::SeqCst)
    }

    /// Cancellation reason text when known.
    pub fn reason(&self) -> Option<String> {
        self.inner.reason.lock().ok().and_then(|slot| slot.clone())
    }

    /// Resolve once cancellation occurs. If already cancelled this is ready.
    /// The notified future is created before the cancellation check so a
    /// concurrent `notify_waiters` cannot be missed.
    pub async fn wait(&self) {
        loop {
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            if self.is_cancelled() {
                return;
            }
            notified.await;
            if self.is_cancelled() {
                return;
            }
        }
    }

    /// Return `GatewayCancelled` when cancelled.
    pub fn check(&self) -> Result<(), GatewayCancelled> {
        if self.is_cancelled() {
            Err(GatewayCancelled {
                reason: self.reason(),
            })
        } else {
            Ok(())
        }
    }
}

/// Cancellation escape used by asynchronous boundary operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayCancelled {
    /// Optional cancellation reason projection.
    pub reason: Option<String>,
}

impl fmt::Display for GatewayCancelled {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(self.reason.as_deref().unwrap_or("operation cancelled"))
    }
}

impl std::error::Error for GatewayCancelled {}

/// Peer principal kind. Owner bypasses resource authorization; all other kinds
/// are admitted only through the remote-access decision contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrincipalKind {
    /// Local owning user.
    Owner,
    /// Non-owner remote principal.
    Guest,
    /// Automation or integration principal.
    Agent,
}

/// Principal identity used by access decisions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    /// Principal category.
    pub kind: PrincipalKind,
    /// Optional stable principal identity meaningful to the access service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Whether this Peer may answer Host-to-Client scoped interactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Interactions {
    /// May answer scoped waterfalls and receive all admitted broadcasts.
    Answer,
    /// May not answer scoped waterfalls.
    None,
}

/// Peer a call or stream speaks for. Every carrier names it explicitly.
#[derive(Clone, Debug)]
pub struct PeerScope {
    /// Native object-identity equivalent of the TypeScript Peer reference.
    /// Clones retain the same identity; independently admitted Peers never do.
    pub id: String,
    /// Access-control identity.
    pub principal: Principal,
    /// Interaction admission selected during authentication.
    pub interactions: Interactions,
    /// Peer disposal lifetime.
    pub signal: CancelToken,
}

impl PeerScope {
    /// Construct an owner Peer. This helper does not authenticate anything; it
    /// merely makes tests and in-process integration explicit.
    pub fn owner() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            principal: Principal {
                kind: PrincipalKind::Owner,
                id: None,
            },
            interactions: Interactions::Answer,
            signal: CancelToken::new(),
        }
    }

    /// Construct a Peer with an identity assigned by its authentication owner.
    pub fn with_id(
        id: impl Into<String>,
        principal: Principal,
        interactions: Interactions,
        signal: CancelToken,
    ) -> Self {
        Self {
            id: id.into(),
            principal,
            interactions,
            signal,
        }
    }
}

/// Remote invocation uplink frame capacity supplied by a carrier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteUplinkWindow {
    /// Maximum buffered complete-frame bytes.
    pub max_bytes: usize,
    /// Encoded frame overhead excluded from application payload accounting.
    pub frame_overhead_bytes: usize,
}

/// One decoded carrier-independent Remote method request.
#[derive(Clone, Debug)]
pub struct InvokeRemoteRequest {
    /// Remote namespace selected by the descriptor.
    pub namespace: String,
    /// Exported Service method name.
    pub method: String,
    /// Named wire values; fields must exactly match the descriptor.
    pub args: JsonObject,
    /// Carrier-provided frame capacity.
    pub uplink_window: Option<RemoteUplinkWindow>,
    /// Peer the call speaks for.
    pub peer: PeerScope,
    /// Carrier or direct-caller cancellation.
    pub signal: Option<CancelToken>,
}

impl InvokeRemoteRequest {
    /// Canonical `<namespace>/<method>` endpoint.
    pub fn endpoint(&self) -> String {
        endpoint_of(&self.namespace, &self.method)
    }
}

/// Canonical endpoint formatting shared by dispatch and errors.
pub fn endpoint_of(namespace: &str, method: &str) -> String {
    format!("{namespace}/{method}")
}

/// Resource touched by a call or forwarded event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAccessResource {
    /// Merged Typert resource kind.
    pub kind: String,
    /// Optional resource identity. Absent only on the global resource.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl RemoteAccessResource {
    /// The global resource.
    pub fn global() -> Self {
        Self {
            kind: "global".to_owned(),
            id: None,
        }
    }
}

/// Codec operations supplied by generated Typert bindings. `parse` may project
/// or reject a JSON value; implementations must preserve lossless JSON output.
pub trait StrictCodec: Send + Sync + fmt::Debug {
    /// Validate and project one input value.
    fn parse(&self, value: Value) -> Result<Value, String>;
    /// Encode one output value. The default hook is implemented by generated owners.
    fn encode(&self, value: Value) -> Result<Value, String>;
    /// Decode one output value returned by the carrier. Generated strict codecs override this;
    /// the conservative default is input projection because both directions share JSON validation.
    fn decode_output(&self, value: Value) -> Result<Value, String> {
        self.parse(value)
    }

    /// Decode one top-level uplink item. `None` is the wire representation of
    /// JavaScript `undefined`; codecs whose generated input admits undefined
    /// override this hook, while ordinary strict codecs reject it.
    fn parse_uplink(&self, value: Option<Value>) -> Result<Option<Value>, String> {
        match value {
            Some(value) => self.parse(value).map(Some),
            None => Err("undefined uplink item is not valid for this strict input".to_owned()),
        }
    }

    /// Generated type identity used to detect provider/definition mismatch.
    fn type_symbol(&self) -> &str;
}

/// Boundary codec. `SrcJson` is the conservative source-reflection fallback;
/// `Strict` is generated Typert validation.
#[derive(Clone, Debug)]
pub enum TypertCodec {
    /// Validate only that the value is lossless JSON.
    SrcJson,
    /// Generated strict codec.
    Strict(Arc<dyn StrictCodec>),
}

impl TypertCodec {
    /// Decode one input using the codec contract.
    pub fn decode(&self, value: Value) -> Result<Value, String> {
        match self {
            Self::SrcJson => Ok(value),
            Self::Strict(codec) => codec.parse(value),
        }
    }

    /// Decode one top-level uplink item using the codec contract. The SRC
    /// fallback admits top-level undefined exactly as the wire protocol does.
    pub fn decode_uplink(&self, value: Option<Value>) -> Result<Option<Value>, String> {
        match self {
            Self::SrcJson => Ok(value),
            Self::Strict(codec) => codec.parse_uplink(value),
        }
    }

    /// Encode one output using the codec contract.
    pub fn encode(&self, value: Value) -> Result<Value, String> {
        match self {
            Self::SrcJson => Ok(value),
            Self::Strict(codec) => codec.encode(value),
        }
    }

    /// Decode one carrier output using the codec contract.
    pub fn decode_output(&self, value: Value) -> Result<Value, String> {
        match self {
            Self::SrcJson => Ok(value),
            Self::Strict(codec) => codec.decode_output(value),
        }
    }

    /// Strict generated type identity, when present.
    pub fn type_symbol(&self) -> Option<&str> {
        match self {
            Self::SrcJson => None,
            Self::Strict(codec) => Some(codec.type_symbol()),
        }
    }

    /// Whether this descriptor came from conservative source reflection.
    pub fn is_src_json(&self) -> bool {
        matches!(self, Self::SrcJson)
    }
}

/// Method invocation receiver selection.
#[derive(Clone, Debug)]
pub enum InvocationReceiver {
    /// Resolve the Service on the root Context.
    Direct,
    /// Resolve a scoped Context through a Host provider identity.
    Context {
        /// Context provider key.
        context: String,
        /// Wire field carrying its identity.
        wire: String,
        /// Identity codec. SRC descriptors use [`TypertCodec::SrcJson`]; strict
        /// generated descriptors carry the type identity used for provider matching.
        codec: TypertCodec,
    },
}

/// Stream mode declared by a Remote method.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteMethodMode {
    /// Finite or infinite item stream.
    Stream,
}

/// One positional business parameter and its wire projection.
#[derive(Clone, Debug)]
pub struct InvocationParameterDescriptor {
    /// Method parameter name.
    pub name: String,
    /// Named field on the wire.
    pub wire: String,
    /// Whether this value is direct JSON or a lookup identity.
    pub source: InvocationParameterSource,
    /// Lookup provider key when `source` is lookup.
    pub lookup: Option<String>,
    /// Input codec.
    pub codec: TypertCodec,
    /// Whether strict input may omit the field as an explicit optional input.
    pub accepts_undefined: bool,
}

/// Parameter data source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvocationParameterSource {
    /// JSON value passed to the method.
    Json,
    /// Wire identity resolved through a lookup provider before invocation.
    Lookup,
}

/// Client-to-Host item validation declared by a stream method.
#[derive(Clone, Debug)]
pub struct UplinkDescriptor {
    /// Codec validating every uplink item before the business method receives it.
    pub codec: TypertCodec,
}

/// Strict or SRC-derived method descriptor used by dispatch.
#[derive(Clone, Debug)]
pub struct InvocationDescriptor {
    /// Stable descriptor identity.
    pub id: String,
    /// Cordis service key.
    pub service: String,
    /// Remote namespace.
    pub namespace: String,
    /// Exported method name.
    pub method: String,
    /// Implementing Rust method key when different from the export name.
    pub implementation: Option<String>,
    /// Stream mode; absent for unary methods.
    pub mode: Option<RemoteMethodMode>,
    /// Receiver resolution behavior.
    pub invocation: InvocationReceiver,
    /// Ordered parameters.
    pub parameters: Vec<InvocationParameterDescriptor>,
    /// Optional typed uplink consumed through the invocation facade.
    pub uplink: Option<UplinkDescriptor>,
    /// Whether the final implementation parameter receives the cancellation token.
    pub cancellation: bool,
    /// Result codec.
    pub result: TypertCodec,
    /// Optional generated scope projection selecting one lookup parameter.
    pub scope: Option<ScopeDescriptor>,
}

/// Generated scope projection of a Context method through one lookup parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeDescriptor {
    /// Context/lookup provider key.
    pub context: String,
    /// Wire identity field.
    pub wire: String,
}

impl InvocationDescriptor {
    /// Canonical endpoint.
    pub fn endpoint(&self) -> String {
        endpoint_of(&self.namespace, &self.method)
    }
}

/// Unsettled forwarded event summary exposed for diagnostics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRemoteEventInfo {
    /// Event name.
    pub event: String,
    /// Agent identity.
    pub agent_id: String,
}
