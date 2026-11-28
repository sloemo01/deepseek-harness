//! Migration unit `u089b`: Typert compiler-independent RPC protocol contracts.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type TypertServiceKey = String;
pub type TypertPackageKey = String;
pub type TypertEndpointKey = String;
pub type TypertLookupKey = String;
pub type TypertContextKey = String;
pub type TypertResourceKey = String;
pub type TypertReaderKey = String;

pub const TYPERT_PROTOCOL_VERSION: u32 = 1;
pub const TYPERT_REMOTE_MUX_PATH: &str = "/api/remote.mux";
pub const DEFAULT_REMOTE_STREAM_HEARTBEAT_MS: u64 = 2_000;
pub const DEFAULT_REMOTE_STREAM_MAX_MISSED_HEARTBEATS: u32 = 2;
pub const DEFAULT_REMOTE_STREAM_UPLINK_INBOX_BYTES: usize = 262_144;
pub const DEFAULT_REMOTE_STREAM_DOWNLINK_OUTBOX_BYTES: usize = 1_048_576;
pub const DEFAULT_REMOTE_STREAM_COMPRESSION_THRESHOLD_CHARS: usize = 1_024;
pub const DEFAULT_MAX_REQUEST_BODY_BYTES: usize = 300 * 1024 * 1024;

/// Strict serializable invocation codec family.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TypertCodec {
    Strict,
    #[serde(rename = "src-json")]
    SrcJson,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InvocationSourceLocation {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

/// Strict invocation parameter declaration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InvocationParameterDescriptor {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub wire: String,
    pub source: InvocationParameterSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lookup: Option<String>,
    pub codec: TypertCodec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepts_undefined: Option<bool>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InvocationParameterSource {
    Json,
    Lookup,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum InvocationReceiver {
    #[serde(rename = "direct")]
    Direct,
    #[serde(rename = "context")]
    Context {
        context: String,
        wire: String,
        codec: TypertCodec,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct InvocationScopeDescriptor {
    pub context: String,
    pub wire: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct InvocationUplinkDescriptor {
    pub codec: TypertCodec,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct InvocationCancellationDescriptor {
    pub parameter: String,
}

/// Exact compiler-independent invocation descriptor exchanged with a host registry.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InvocationDescriptor {
    pub id: String,
    pub service: String,
    pub namespace: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub implementation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub invocation: InvocationReceiver,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<InvocationScopeDescriptor>,
    pub parameters: Vec<InvocationParameterDescriptor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uplink: Option<InvocationUplinkDescriptor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancellation: Option<InvocationCancellationDescriptor>,
    pub result: TypertCodec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_location: Option<InvocationSourceLocation>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LookupDeclaration {
    pub name: String,
    pub wire: String,
    pub codec: TypertCodec,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContextDeclaration {
    pub name: String,
    pub lookup: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ResourceDeclaration {
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readers: Option<Vec<String>>,
}

/// Batch face contribution emitted by one package artifact.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypertManifest {
    pub version: u32,
    pub package: String,
    pub face: String,
    #[serde(default)]
    pub schemas: Vec<Value>,
    #[serde(default)]
    pub services: Vec<Value>,
    #[serde(default)]
    pub events: Vec<Value>,
    #[serde(default)]
    pub objects: Vec<Value>,
    #[serde(default)]
    pub lookups: Vec<LookupDeclaration>,
    #[serde(default)]
    pub contexts: Vec<ContextDeclaration>,
    #[serde(default)]
    pub resources: Vec<ResourceDeclaration>,
    #[serde(default)]
    pub invocations: Vec<InvocationDescriptor>,
}

/// Exact gateway failure facts.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct GatewayErrorDetails {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: Map<String, Value>,
}

pub const GATEWAY_ERROR_CODES: &[&str] = &[
    "gateway/ambiguous-endpoint",
    "gateway/arguments-invalid",
    "gateway/binding-invalid",
    "gateway/context-failed",
    "gateway/context-not-found",
    "gateway/context-unavailable",
    "gateway/definition-unavailable",
    "gateway/input-invalid",
    "gateway/interactions-forbidden",
    "gateway/invocation-unavailable",
    "gateway/lookup-failed",
    "gateway/lookup-not-found",
    "gateway/lookup-unavailable",
    "gateway/method-unavailable",
    "gateway/peer-disposed",
    "gateway/protocol",
    "gateway/provider-mismatch",
    "gateway/result-invalid",
    "gateway/service-unavailable",
    "gateway/signature-invalid",
    "gateway/uplink-overflow",
    "gateway/bad-request",
    "gateway/internal",
];

/// Unary RPC request envelope.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ClientRequest {
    #[serde(rename = "type")]
    pub kind: ClientRequestKind,
    pub rpc_id: String,
    pub method: String,
    pub payload: Value,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ClientRequestKind {
    #[serde(rename = "client-request")]
    ClientRequest,
}

/// Unary RPC response envelope.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerResponse {
    #[serde(rename = "type")]
    pub kind: ServerResponseKind,
    pub rpc_id: String,
    pub result: ServerResult,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ServerResponseKind {
    #[serde(rename = "server-response")]
    ServerResponse,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ServerResult {
    Ok {
        ok: bool,
        value: Value,
    },
    Err {
        ok: bool,
        error: GatewayErrorDetails,
    },
}

pub fn server_ok(rpc_id: impl Into<String>, value: Value) -> ServerResponse {
    ServerResponse {
        kind: ServerResponseKind::ServerResponse,
        rpc_id: rpc_id.into(),
        result: ServerResult::Ok { ok: true, value },
    }
}
pub fn server_error(rpc_id: impl Into<String>, error: GatewayErrorDetails) -> ServerResponse {
    ServerResponse {
        kind: ServerResponseKind::ServerResponse,
        rpc_id: rpc_id.into(),
        result: ServerResult::Err { ok: false, error },
    }
}

/// Remote-stream client text-frame protocol.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RemoteStreamClientMessage {
    #[serde(rename = "open")]
    Open {
        #[serde(rename = "streamId")]
        stream_id: String,
        endpoint: String,
        payload: Value,
    },
    #[serde(rename = "item")]
    Item {
        #[serde(rename = "streamId")]
        stream_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    #[serde(rename = "end")]
    End {
        #[serde(rename = "streamId")]
        stream_id: String,
    },
    #[serde(rename = "cancel")]
    Cancel {
        #[serde(rename = "streamId")]
        stream_id: String,
    },
}

/// Remote-stream server text-frame protocol.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RemoteStreamServerMessage {
    #[serde(rename = "item")]
    Item {
        #[serde(rename = "streamId")]
        stream_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<Value>,
    },
    #[serde(rename = "error")]
    Error {
        #[serde(rename = "streamId")]
        stream_id: String,
        error: GatewayErrorDetails,
    },
    #[serde(rename = "end")]
    End {
        #[serde(rename = "streamId")]
        stream_id: String,
    },
}

/// A principal at one RPC boundary.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TypertPeerDescriptor {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
}

pub fn typert_key(package_name: &str, name: &str) -> TypertServiceKey {
    format!("{package_name}#{name}")
}
pub fn typert_package_key(package_name: &str, face: &str) -> TypertPackageKey {
    format!("{package_name}#{face}")
}
pub fn typert_endpoint(descriptor: &InvocationDescriptor) -> TypertEndpointKey {
    format!("{}/{}", descriptor.namespace, descriptor.method)
}

pub fn is_typert_remote_segment(value: &str) -> bool {
    if value == "." || value == ".." || value.is_empty() {
        return false;
    }
    value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.' | '-'))
}

pub fn validate_wire_name(subject: &str, value: &str) -> Result<(), String> {
    if is_typert_remote_segment(value) {
        Ok(())
    } else {
        Err(format!(
            "typert: invalid {subject} \"{value}\" — must contain only RPC endpoint segment characters"
        ))
    }
}

pub fn validate_segment(subject: &str, value: &str) -> Result<(), String> {
    if value.is_empty() || value.contains('#') {
        Err(format!(
            "typert: invalid {subject} \"{value}\" — must be nonempty and must not contain \"#\""
        ))
    } else {
        Ok(())
    }
}

fn plain_object(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.keys().all(|key| !key.is_empty() || key.is_empty()))
}

/// Lossless remote JSON validation: finite numbers, no nested undefined-equivalent holes,
/// no sparse/extra/cyclic host representations. Serde values are already acyclic.
pub fn is_remote_json_value(value: &Value) -> bool {
    match value {
        Value::Number(number) => number
            .as_f64()
            .is_none_or(|n| n.is_finite() && !(n == 0.0 && n.is_sign_negative())),
        Value::Array(items) => items.iter().all(is_remote_json_value),
        Value::Object(object) => object.values().all(is_remote_json_value),
        _ => true,
    }
}

/// Uplink permits omitted/undefined items but every represented value remains strict JSON.
pub fn is_remote_uplink_item(value: Option<&Value>) -> bool {
    value.is_none_or(is_remote_json_value)
}

fn validate_codec(codec: TypertCodec) -> bool {
    matches!(codec, TypertCodec::Strict | TypertCodec::SrcJson)
}

/// Validate invocation grammar exactly as accepted by the runtime registry.
pub fn validate_invocation_descriptor(descriptor: &InvocationDescriptor) -> Result<(), String> {
    validate_segment("invocation id", &descriptor.id)?;
    validate_segment("service name", &descriptor.service)?;
    validate_wire_name("namespace", &descriptor.namespace)?;
    validate_wire_name("method", &descriptor.method)?;
    if let Some(mode) = &descriptor.mode {
        if mode != "stream" {
            return Err(format!(
                "typert: invocation \"{}\" has invalid mode \"{mode}\"",
                descriptor.id
            ));
        }
    }
    if let Some(implementation) = &descriptor.implementation {
        validate_wire_name("implementation", implementation)?
    }
    if let Some(cancellation) = &descriptor.cancellation {
        if cancellation.parameter != "signal" {
            return Err(format!(
                "typert: invocation \"{}\" cancellation parameter must be exactly \"signal\"",
                descriptor.id
            ));
        }
    }
    let mut wires = HashSet::new();
    let mut lookup_count = 0usize;
    for parameter in &descriptor.parameters {
        validate_wire_name("parameter wire field", &parameter.wire)?;
        if !wires.insert(parameter.wire.clone()) {
            return Err(format!(
                "typert: invocation \"{}\" has duplicate wire field \"{}\"",
                descriptor.id, parameter.wire
            ));
        }
        if !validate_codec(parameter.codec) {
            return Err(format!(
                "typert: invocation \"{}\" parameter \"{}\" has invalid codec",
                descriptor.id, parameter.name
            ));
        }
        match parameter.source {
            InvocationParameterSource::Lookup => {
                lookup_count += 1;
                let Some(lookup) = &parameter.lookup else {
                    return Err(format!(
                        "typert: invocation \"{}\" lookup parameter \"{}\" omits lookup",
                        descriptor.id, parameter.name
                    ));
                };
                validate_segment("lookup name", lookup)?;
            }
            InvocationParameterSource::Json => {
                if parameter.lookup.is_some() {
                    return Err(format!(
                        "typert: invocation \"{}\" JSON parameter \"{}\" declares lookup",
                        descriptor.id, parameter.name
                    ));
                }
            }
        }
    }
    match &descriptor.invocation {
        InvocationReceiver::Direct => {
            if descriptor.scope.is_some() && lookup_count != 1 {
                return Err(format!(
                    "typert: direct scoped invocation \"{}\" must select exactly one lookup parameter",
                    descriptor.id
                ));
            }
        }
        InvocationReceiver::Context {
            context,
            wire,
            codec,
        } => {
            validate_segment("context name", context)?;
            validate_wire_name("context wire field", wire)?;
            if !validate_codec(*codec) {
                return Err(format!(
                    "typert: invocation \"{}\" context receiver has invalid codec",
                    descriptor.id
                ));
            }
        }
    }
    if let Some(scope) = &descriptor.scope {
        validate_segment("scope context", &scope.context)?;
        validate_wire_name("scope wire", &scope.wire)?;
    }
    if let Some(location) = &descriptor.source_location {
        if location.line == 0 || location.column == 0 {
            return Err(format!(
                "typert: invocation \"{}\" sourceLocation line/column must be positive integers",
                descriptor.id
            ));
        }
    }
    Ok(())
}

/// Validate a complete compiler-independent manifest before registry registration.
pub fn validate_manifest(manifest: &TypertManifest) -> Result<(), String> {
    validate_segment("package name", &manifest.package)?;
    if manifest.version != TYPERT_PROTOCOL_VERSION {
        return Err(format!(
            "typert: unsupported protocol version {}",
            manifest.version
        ));
    }
    if manifest.face != "host" {
        return Err(format!(
            "typert: package \"{}\" face \"{}\" is invalid; only host artifacts may register services",
            manifest.package, manifest.face
        ));
    }
    let mut lookups = HashSet::new();
    for lookup in &manifest.lookups {
        validate_segment("lookup name", &lookup.name)?;
        validate_wire_name("lookup wire field", &lookup.wire)?;
        if !lookups.insert(lookup.name.clone()) {
            return Err(format!("typert: duplicate lookup \"{}\"", lookup.name));
        }
    }
    let mut contexts = HashSet::new();
    for context in &manifest.contexts {
        validate_segment("context name", &context.name)?;
        if !lookups.contains(&context.lookup) {
            return Err(format!(
                "typert: context \"{}\" refers to missing lookup \"{}\"",
                context.name, context.lookup
            ));
        }
        if !contexts.insert(context.name.clone()) {
            return Err(format!("typert: duplicate context \"{}\"", context.name));
        }
    }
    for resource in &manifest.resources {
        validate_segment("resource name", &resource.name)?;
        validate_segment("resource kind", &resource.kind)?;
        if resource.kind == "global" {
            return Err("typert: resource kind \"global\" is reserved".into());
        }
        if let Some(readers) = &resource.readers {
            for reader in readers {
                validate_wire_name("resource reader", reader)?
            }
        }
    }
    let mut invocation_ids = HashSet::new();
    let mut endpoints = HashSet::new();
    for invocation in &manifest.invocations {
        validate_invocation_descriptor(invocation)?;
        if !invocation_ids.insert(invocation.id.clone()) {
            return Err(format!(
                "typert: duplicate invocation id \"{}\"",
                invocation.id
            ));
        }
        if !endpoints.insert(typert_endpoint(invocation)) {
            return Err(format!(
                "typert: duplicate endpoint \"{}\"",
                typert_endpoint(invocation)
            ));
        }
    }
    Ok(())
}

/// Convert a text frame into the exact client protocol or a gateway/protocol error.
pub fn parse_remote_stream_client_frame(
    text: &str,
) -> Result<RemoteStreamClientMessage, GatewayErrorDetails> {
    let value: Value = serde_json::from_str(text).map_err(|error| GatewayErrorDetails {
        code: "gateway/protocol".into(),
        message: format!("invalid Remote stream request: {error}"),
        details: Map::new(),
    })?;
    if !is_remote_json_value(&value) {
        return Err(GatewayErrorDetails {
            code: "gateway/protocol".into(),
            message: "invalid Remote stream request: non-lossless JSON value".into(),
            details: Map::new(),
        });
    }
    serde_json::from_value(value).map_err(|error| GatewayErrorDetails {
        code: "gateway/protocol".into(),
        message: format!("invalid Remote stream request: {error}"),
        details: Map::new(),
    })
}

pub fn encode_remote_stream_server_frame(message: &RemoteStreamServerMessage) -> String {
    serde_json::to_string(message).expect("remote stream server frames are serializable")
}

pub fn remote_close_reason_binary() -> (u16, &'static str) {
    (1003, "text messages required")
}
pub fn remote_close_reason_invalid() -> (u16, &'static str) {
    (1008, "invalid Remote stream request")
}
pub fn remote_close_reason_peer_left() -> (u16, &'static str) {
    (1001, "peer left")
}

/// Endpoint URLs share the immutable `/api` channel prefix.
pub fn unary_endpoint_path(namespace: &str, method: &str) -> Result<String, String> {
    validate_wire_name("namespace", namespace)?;
    validate_wire_name("method", method)?;
    Ok(format!("/api/{namespace}/{method}"))
}

/// Validate strict request payload keys: unknown keys are protocol violations.
pub fn validate_strict_keys(value: &Value, allowed: &[&str]) -> Result<(), String> {
    let Some(object) = value.as_object() else {
        return Err("payload must be an object".into());
    };
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unexpected key \"{key}\""));
        }
    }
    Ok(())
}
