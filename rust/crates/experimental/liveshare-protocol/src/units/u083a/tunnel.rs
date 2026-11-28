//! IPC frames between an owner host and its tunnel worker, plus the Relay wire frames.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub use super::viewer_states::*;

/// Worker-issued identity for one request; never reused across sockets or worker processes.
pub type TunnelRequestToken = String;
/// Supervisor-issued UUID for one logical add; retained on process restart, invalidated by removal.
pub type TunnelRegistrationToken = String;

/// Relay wire version; Host/worker IPC ships together and is not negotiated by this number.
pub const LIVESHARE_PROTOCOL_VERSION: u32 = 1;

/// Optional behaviors this build offers the Relay, beyond the frames themselves.
pub const LIVESHARE_CAPABILITIES: [&str; 10] = [
    "session-mode",
    "fork",
    "acl-subjects",
    "expiry",
    "owner-credential",
    "scoped-rpc-response",
    "unsupported-frame-refusal",
    "share-access-state",
    "actor-credential",
    "direct-connection",
];

/// Operating systems an owner may report at registration.
pub const LIVESHARE_OWNER_PLATFORMS: [&str; 3] = ["macos", "windows", "linux"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LiveshareOwnerPlatform {
    Macos,
    Windows,
    Linux,
}

impl LiveshareOwnerPlatform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Macos => "macos",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "macos" => Some(Self::Macos),
            "windows" => Some(Self::Windows),
            "linux" => Some(Self::Linux),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    Open,
    Selected,
}

impl AccessMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Selected => "selected",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewerSessionMode {
    View,
    Write,
}

impl ViewerSessionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Write => "write",
        }
    }
}

/// How a viewer reaches the owner that published this share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareConnection {
    pub mode: ShareConnectionMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShareConnectionMode {
    Relay,
    Direct,
}

impl Default for ShareConnection {
    fn default() -> Self {
        Self {
            mode: ShareConnectionMode::Relay,
        }
    }
}

/// The permission facts a share publishes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharePermissions {
    pub access_mode: AccessMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_subject_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<ViewerSessionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_fork: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

/// One share the owner host asks its gateway worker to carry to the Relay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelShareSpec {
    #[serde(default = "default_connection")]
    pub connection: ShareConnection,
    pub share_id: String,
    pub session_id: String,
    /// Display-only share title; the host refreshes it when renamed.
    pub session_title: String,
    pub access_mode: AccessMode,
    pub relay: String,
    pub gateway_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_tenant_id: Option<String>,
    pub owner_display_name: String,
    /// Display-only owner DSH version shown on the Relay share picker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_version: Option<String>,
    /// Display-only operating-system class; absent means the owner reports none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<LiveshareOwnerPlatform>,
    /// Stable id of the owner DSH instance publishing this share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_fork: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_mode: Option<ViewerSessionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_credential: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_subject_ids: Vec<String>,
    /// ISO time after which the Relay denies viewers; absent means never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

fn default_connection() -> ShareConnection {
    ShareConnection::default()
}

/// Authenticated viewer identity the Relay asserts for one forwarded request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareRpcActor {
    pub provider_id: String,
    pub tenant_id: String,
    pub subject_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Owner-verifiable credential asserting this identity on a direct data path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

/// One opaque viewer request the Relay routes to the owner gateway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareRpcFrame {
    #[serde(rename = "type")]
    pub kind: ShareRpcKind,
    pub id: u64,
    pub body: Value,
    pub actor: ShareRpcActor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "share-rpc")]
pub struct ShareRpcKind;

impl ShareRpcFrame {
    pub fn new(id: u64, body: Value, actor: ShareRpcActor) -> Self {
        Self {
            kind: ShareRpcKind,
            id,
            body,
            actor,
        }
    }
}

/// The owner gateway's opaque answer to one routed viewer request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareRpcResFrame {
    #[serde(rename = "type")]
    pub kind: ShareRpcResKind,
    pub id: u64,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "share-rpc-res")]
pub struct ShareRpcResKind;

impl ShareRpcResFrame {
    pub fn new(id: u64, status: u16, body: Option<Value>) -> Self {
        Self {
            kind: ShareRpcResKind,
            id,
            status,
            body,
        }
    }
}

/// Cancel one in-flight viewer request after its viewer went away.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareRpcCancelFrame {
    #[serde(rename = "type")]
    pub kind: ShareRpcCancelKind,
    pub id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "share-rpc-cancel")]
pub struct ShareRpcCancelKind;

impl ShareRpcCancelFrame {
    pub fn new(id: u64) -> Self {
        Self {
            kind: ShareRpcCancelKind,
            id,
        }
    }
}

/// Committed Relay authority for one share, scoped to the socket carrying it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareAccessStateFrame {
    #[serde(rename = "type")]
    pub kind: String,
    /// Monotonic durable Relay store revision.
    pub version: u64,
    pub access_mode: AccessMode,
    pub allowed_subject_ids: Vec<String>,
    pub session_mode: ViewerSessionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allows_fork: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl ShareAccessStateFrame {
    pub fn new(
        version: u64,
        access_mode: AccessMode,
        allowed_subject_ids: Vec<String>,
        session_mode: ViewerSessionMode,
    ) -> Self {
        Self {
            kind: "share-access-state".to_owned(),
            version,
            access_mode,
            allowed_subject_ids,
            session_mode,
            allows_fork: None,
            expires_at: None,
        }
    }
}

/// Every frame exchanged between the Relay and one owner gateway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Frame {
    Rpc(ShareRpcFrame),
    RpcRes(ShareRpcResFrame),
    RpcCancel(ShareRpcCancelFrame),
    AccessState(ShareAccessStateFrame),
}

/// Every frame the Relay can send.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RelayFrame {
    Rpc(ShareRpcFrame),
    RpcCancel(ShareRpcCancelFrame),
    AccessState(ShareAccessStateFrame),
}

/// Commands sent from the owner host plugin to its tunnel worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TunnelWorkerCommand {
    #[serde(rename = "add-share", rename_all = "camelCase")]
    AddShare {
        registration_token: TunnelRegistrationToken,
        share: TunnelShareSpec,
    },
    #[serde(rename = "remove-share", rename_all = "camelCase")]
    RemoveShare { share_id: String },
    #[serde(rename = "share-rpc-response", rename_all = "camelCase")]
    ShareRpcResponse {
        registration_token: TunnelRegistrationToken,
        token: TunnelRequestToken,
        id: u64,
        share_id: String,
        status: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<Value>,
    },
    #[serde(rename = "shutdown")]
    Shutdown,
}

/// Lifecycle and request events echo their add's registration token.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TunnelWorkerEvent {
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "share-rpc-request", rename_all = "camelCase")]
    ShareRpcRequest {
        registration_token: TunnelRegistrationToken,
        token: TunnelRequestToken,
        id: u64,
        share_id: String,
        body: Value,
        actor: ShareRpcActor,
    },
    #[serde(rename = "share-rpc-cancel", rename_all = "camelCase")]
    ShareRpcCancel {
        registration_token: TunnelRegistrationToken,
        token: TunnelRequestToken,
        id: u64,
        share_id: String,
    },
    #[serde(rename = "share-access-state", rename_all = "camelCase")]
    ShareAccessState {
        registration_token: TunnelRegistrationToken,
        share_id: String,
        version: u64,
        access_mode: AccessMode,
        allowed_subject_ids: Vec<String>,
        session_mode: ViewerSessionMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allows_fork: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires_at: Option<String>,
    },
    #[serde(rename = "share-connected", rename_all = "camelCase")]
    ShareConnected {
        registration_token: TunnelRegistrationToken,
        share_id: String,
    },
    #[serde(rename = "share-error", rename_all = "camelCase")]
    ShareError {
        registration_token: TunnelRegistrationToken,
        share_id: String,
        message: String,
    },
    #[serde(rename = "share-closed", rename_all = "camelCase")]
    ShareClosed {
        registration_token: TunnelRegistrationToken,
        share_id: String,
    },
}

/// The part of a socket [`send_frame`] needs.
pub trait FrameSocket {
    fn ready_state(&self) -> u8;
    fn send(&mut self, data: &str);
}

/// `WebSocket.OPEN`.
pub const SOCKET_OPEN: u8 = 1;

/// Send one frame when the socket is open.
pub fn send_frame<S: FrameSocket>(socket: &mut S, frame: &Frame) {
    if socket.ready_state() == SOCKET_OPEN {
        if let Ok(text) = dsh_prelude::serde_json::to_string(frame) {
            socket.send(&text);
        }
    }
}

/// Decode one complete WebSocket binary payload as UTF-8 text.
pub fn raw_text(data: &[u8]) -> String {
    String::from_utf8_lossy(data).into_owned()
}

/// Decode one fragmented WebSocket payload as UTF-8 text.
pub fn raw_text_chunks(chunks: &[&[u8]]) -> String {
    let len = chunks.iter().map(|chunk| chunk.len()).sum();
    let mut bytes = Vec::with_capacity(len);
    for chunk in chunks {
        bytes.extend_from_slice(chunk);
    }
    raw_text(&bytes)
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

fn positive_safe_integer(value: &Value) -> Option<u64> {
    let number = value.as_u64()?;
    (number > 0 && number <= 9_007_199_254_740_991).then_some(number)
}

fn envelope(value: &Value) -> Option<(&Map<String, Value>, u64)> {
    let object = value.as_object()?;
    let id = positive_safe_integer(object.get("id")?)?;
    Some((object, id))
}

fn decode_envelope(text: &str) -> Option<(Map<String, Value>, u64)> {
    let value: Value = dsh_prelude::serde_json::from_str(text).ok()?;
    let (_, id) = envelope(&value)?;
    Some((value.as_object()?.clone(), id))
}

/// Parse one gateway-to-Relay frame; unknown or malformed frames are dropped.
pub fn parse_gateway_frame(text: &str) -> Option<Frame> {
    let (object, id) = decode_envelope(text)?;
    if object.get("type")?.as_str()? != "share-rpc-res" {
        return None;
    }
    let status = object.get("status")?.as_u64()?;
    if !(100..=599).contains(&status) {
        return None;
    }
    Some(Frame::RpcRes(ShareRpcResFrame::new(
        id,
        status as u16,
        object.get("body").cloned(),
    )))
}

fn parse_relay_value(value: &Value) -> Option<RelayFrame> {
    if let Some(state) = parse_share_access_state(value) {
        return Some(RelayFrame::AccessState(state));
    }
    let (object, id) = envelope(value)?;
    match object.get("type")?.as_str()? {
        "share-rpc" => {
            let body = object.get("body")?.clone();
            let actor_value = object.get("actor")?;
            if !is_share_rpc_actor(actor_value) {
                return None;
            }
            let actor: ShareRpcActor =
                dsh_prelude::serde_json::from_value(actor_value.clone()).ok()?;
            Some(RelayFrame::Rpc(ShareRpcFrame::new(id, body, actor)))
        }
        "share-rpc-cancel" => Some(RelayFrame::RpcCancel(ShareRpcCancelFrame::new(id))),
        _ => None,
    }
}

/// Parse one Relay-to-gateway frame; unknown or malformed frames are dropped.
pub fn parse_relay_frame(text: &str) -> Option<RelayFrame> {
    let value: Value = dsh_prelude::serde_json::from_str(text).ok()?;
    parse_relay_value(&value)
}

/// The refusal this build answers with when it reads a frame it cannot serve.
pub fn unsupported_frame_refusal(text: &str) -> Option<ShareRpcResFrame> {
    let value: Value = dsh_prelude::serde_json::from_str(text).ok()?;
    if parse_relay_value(&value).is_some() {
        return None;
    }
    let (object, id) = envelope(&value)?;
    let frame_type = object.get("type")?.as_str()?;
    if frame_type == "share-rpc" {
        return Some(ShareRpcResFrame::new(
            id,
            400,
            Some(json!({ "error": "invalid-request" })),
        ));
    }
    if frame_type == "share-rpc-res" || frame_type == "share-rpc-cancel" || frame_type.is_empty() {
        return None;
    }
    Some(ShareRpcResFrame::new(
        id,
        501,
        Some(json!({ "error": "unsupported-frame" })),
    ))
}

/// The share one rejected IPC command names, so its host learns the command was refused.
pub fn rejected_command_share_id(value: &Value) -> Option<String> {
    if let Some(share_id) = value
        .get("shareId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        return Some(share_id.to_owned());
    }
    value
        .get("share")
        .and_then(|share| share.get("shareId"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn is_iso_time(value: &str) -> bool {
    dsh_prelude::chrono::DateTime::parse_from_rfc3339(value).is_ok()
}

fn is_registration_token(value: &Value) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    let bytes = text.as_bytes();
    if bytes.len() != 36
        || bytes[8] != b'-'
        || bytes[13] != b'-'
        || bytes[18] != b'-'
        || bytes[23] != b'-'
    {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 8 | 13 | 18 | 23) {
            continue;
        }
        if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    bytes[14] == b'4' && matches!(bytes[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b')
}

fn non_empty_strings(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        items
            .iter()
            .all(|item| item.as_str().is_some_and(|s| !s.is_empty()))
    })
}

fn is_share_rpc_actor(value: &Value) -> bool {
    let Some(actor) = value.as_object() else {
        return false;
    };
    let required_nonempty = |key| {
        actor
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    required_nonempty("providerId")
        && required_nonempty("tenantId")
        && required_nonempty("subjectId")
        && actor
            .get("displayName")
            .is_none_or(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        && actor.get("credential").is_none_or(|v| v.is_string())
}

fn is_tunnel_share_spec(value: &Value) -> bool {
    let Some(spec) = value.as_object() else {
        return false;
    };
    let nonempty = |key| {
        spec.get(key)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    };
    let optional_string = |key| spec.get(key).is_none_or(|v| v.is_string());
    let mode = spec.get("sessionMode").and_then(Value::as_str);
    nonempty("shareId")
        && spec.get("sessionId").is_some_and(Value::is_string)
        && spec.get("sessionTitle").is_some_and(Value::is_string)
        && spec
            .get("accessMode")
            .and_then(Value::as_str)
            .is_some_and(|m| m == "open" || m == "selected")
        && spec.get("relay").is_some_and(Value::is_string)
        && spec.get("gatewayToken").is_some_and(Value::is_string)
        && spec.get("ownerDisplayName").is_some_and(Value::is_string)
        && optional_string("ownerProviderId")
        && optional_string("ownerTenantId")
        && optional_string("dshVersion")
        && spec.get("platform").is_none_or(|v| {
            v.as_str()
                .is_some_and(|p| LIVESHARE_OWNER_PLATFORMS.contains(&p))
        })
        && optional_string("ownerInstanceId")
        && spec.get("allowsFork").is_none_or(Value::is_boolean)
        && mode.is_none_or(|m| m == "view" || m == "write")
        && spec.get("connection").is_none_or(|v| {
            v.get("mode")
                .and_then(Value::as_str)
                .is_some_and(|m| m == "relay" || m == "direct")
        })
        && optional_string("ownerCredential")
        && spec.get("allowedSubjectIds").is_some_and(non_empty_strings)
        && spec
            .get("expiresAt")
            .is_none_or(|v| v.as_str().is_some_and(is_iso_time))
}

fn tunnel_registration_identity(value: &Value) -> bool {
    value
        .get("registrationToken")
        .is_some_and(is_registration_token)
        && value
            .get("shareId")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
}

fn tunnel_request_identity(value: &Value) -> bool {
    tunnel_registration_identity(value)
        && value
            .get("token")
            .and_then(Value::as_str)
            .is_some_and(|token| !token.is_empty())
        && value
            .get("id")
            .is_some_and(|id| positive_safe_integer(id).is_some())
}

fn required_string(object: &Map<String, Value>, key: &str) -> Option<String> {
    Some(object.get(key)?.as_str()?.to_owned())
}

fn optional_string(object: &Map<String, Value>, key: &str) -> Option<Option<String>> {
    match object.get(key) {
        None => Some(None),
        Some(value) => value.as_str().map(|s| Some(s.to_owned())),
    }
}

fn parse_spec(value: &Value) -> Option<TunnelShareSpec> {
    if !is_tunnel_share_spec(value) {
        return None;
    }
    let object = value.as_object()?;
    let access_mode = match object.get("accessMode")?.as_str()? {
        "open" => AccessMode::Open,
        "selected" => AccessMode::Selected,
        _ => return None,
    };
    let session_mode = match object.get("sessionMode").and_then(Value::as_str) {
        None => None,
        Some("view") => Some(ViewerSessionMode::View),
        Some("write") => Some(ViewerSessionMode::Write),
        Some(_) => return None,
    };
    let platform = object
        .get("platform")
        .and_then(Value::as_str)
        .and_then(LiveshareOwnerPlatform::parse);
    let connection = object
        .get("connection")
        .and_then(|connection| connection.get("mode"))
        .and_then(Value::as_str)
        .map(|mode| ShareConnection {
            mode: if mode == "direct" {
                ShareConnectionMode::Direct
            } else {
                ShareConnectionMode::Relay
            },
        })
        .unwrap_or_default();
    let allowed_subject_ids = object
        .get("allowedSubjectIds")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    Some(TunnelShareSpec {
        connection,
        share_id: required_string(object, "shareId")?,
        session_id: required_string(object, "sessionId")?,
        session_title: required_string(object, "sessionTitle")?,
        access_mode,
        relay: required_string(object, "relay")?,
        gateway_token: required_string(object, "gatewayToken")?,
        owner_provider_id: optional_string(object, "ownerProviderId")?,
        owner_tenant_id: optional_string(object, "ownerTenantId")?,
        owner_display_name: required_string(object, "ownerDisplayName")?,
        dsh_version: optional_string(object, "dshVersion")?,
        platform,
        owner_instance_id: optional_string(object, "ownerInstanceId")?,
        allows_fork: object.get("allowsFork").and_then(Value::as_bool),
        session_mode,
        owner_credential: optional_string(object, "ownerCredential")?,
        allowed_subject_ids,
        expires_at: optional_string(object, "expiresAt")?,
    })
}

/// Parse one host-to-worker IPC command; unknown or malformed commands are dropped.
pub fn parse_tunnel_worker_command(value: &Value) -> Option<TunnelWorkerCommand> {
    if !is_record(value) {
        return None;
    }
    match value.get("type")?.as_str()? {
        "shutdown" => Some(TunnelWorkerCommand::Shutdown),
        "remove-share" => {
            let share_id = value.get("shareId")?.as_str()?.to_owned();
            (!share_id.is_empty()).then_some(TunnelWorkerCommand::RemoveShare { share_id })
        }
        "add-share" => {
            if !value
                .get("registrationToken")
                .is_some_and(is_registration_token)
            {
                return None;
            }
            let share = parse_spec(value.get("share")?)?;
            Some(TunnelWorkerCommand::AddShare {
                registration_token: value.get("registrationToken")?.as_str()?.to_owned(),
                share,
            })
        }
        "share-rpc-response" => {
            if !tunnel_request_identity(value) {
                return None;
            }
            let status = value.get("status")?.as_u64()?;
            if !(100..=599).contains(&status) {
                return None;
            }
            Some(TunnelWorkerCommand::ShareRpcResponse {
                registration_token: value.get("registrationToken")?.as_str()?.to_owned(),
                token: value.get("token")?.as_str()?.to_owned(),
                id: positive_safe_integer(value.get("id")?)?,
                share_id: value.get("shareId")?.as_str()?.to_owned(),
                status: status as u16,
                body: value.get("body").cloned(),
            })
        }
        _ => None,
    }
}

/// Parse one worker-to-host IPC event; unknown or malformed events are dropped.
pub fn parse_tunnel_worker_event(value: &Value) -> Option<TunnelWorkerEvent> {
    if !is_record(value) {
        return None;
    }
    match value.get("type")?.as_str()? {
        "ready" => Some(TunnelWorkerEvent::Ready),
        "share-connected" | "share-closed" => {
            if !tunnel_registration_identity(value) {
                return None;
            }
            let registration_token = value.get("registrationToken")?.as_str()?.to_owned();
            let share_id = value.get("shareId")?.as_str()?.to_owned();
            if value.get("type")?.as_str()? == "share-connected" {
                Some(TunnelWorkerEvent::ShareConnected {
                    registration_token,
                    share_id,
                })
            } else {
                Some(TunnelWorkerEvent::ShareClosed {
                    registration_token,
                    share_id,
                })
            }
        }
        "share-access-state" => {
            let state = parse_share_access_state(value)?;
            if !tunnel_registration_identity(value) {
                return None;
            }
            Some(TunnelWorkerEvent::ShareAccessState {
                registration_token: value.get("registrationToken")?.as_str()?.to_owned(),
                share_id: value.get("shareId")?.as_str()?.to_owned(),
                version: state.version,
                access_mode: state.access_mode,
                allowed_subject_ids: state.allowed_subject_ids,
                session_mode: state.session_mode,
                allows_fork: state.allows_fork,
                expires_at: state.expires_at,
            })
        }
        "share-error" => {
            if !tunnel_registration_identity(value)
                || !value.get("message").is_some_and(Value::is_string)
            {
                return None;
            }
            Some(TunnelWorkerEvent::ShareError {
                registration_token: value.get("registrationToken")?.as_str()?.to_owned(),
                share_id: value.get("shareId")?.as_str()?.to_owned(),
                message: value.get("message")?.as_str()?.to_owned(),
            })
        }
        "share-rpc-cancel" => {
            if !tunnel_request_identity(value) {
                return None;
            }
            Some(TunnelWorkerEvent::ShareRpcCancel {
                registration_token: value.get("registrationToken")?.as_str()?.to_owned(),
                token: value.get("token")?.as_str()?.to_owned(),
                id: positive_safe_integer(value.get("id")?)?,
                share_id: value.get("shareId")?.as_str()?.to_owned(),
            })
        }
        "share-rpc-request" => {
            if !tunnel_request_identity(value)
                || value.get("body").is_none()
                || !value.get("actor").is_some_and(is_share_rpc_actor)
            {
                return None;
            }
            let actor: ShareRpcActor =
                dsh_prelude::serde_json::from_value(value.get("actor")?.clone()).ok()?;
            Some(TunnelWorkerEvent::ShareRpcRequest {
                registration_token: value.get("registrationToken")?.as_str()?.to_owned(),
                token: value.get("token")?.as_str()?.to_owned(),
                id: positive_safe_integer(value.get("id")?)?,
                share_id: value.get("shareId")?.as_str()?.to_owned(),
                body: value.get("body")?.clone(),
                actor,
            })
        }
        _ => None,
    }
}

/// Validate a committed Relay authority snapshot at wire, IPC, or authenticated HTTP ingress.
pub fn parse_share_access_state(value: &Value) -> Option<ShareAccessStateFrame> {
    let object = value.as_object()?;
    if object.get("type")?.as_str()? != "share-access-state" {
        return None;
    }
    let version = object.get("version")?.as_u64()?;
    if version > 9_007_199_254_740_991 {
        return None;
    }
    let access_mode = match object.get("accessMode")?.as_str()? {
        "open" => AccessMode::Open,
        "selected" => AccessMode::Selected,
        _ => return None,
    };
    if !object
        .get("allowedSubjectIds")
        .is_some_and(non_empty_strings)
    {
        return None;
    }
    let session_mode = match object.get("sessionMode")?.as_str()? {
        "view" => ViewerSessionMode::View,
        "write" => ViewerSessionMode::Write,
        _ => return None,
    };
    if object.get("allowsFork").is_some_and(|v| !v.is_boolean()) {
        return None;
    }
    if object
        .get("expiresAt")
        .is_some_and(|v| !v.as_str().is_some_and(is_iso_time))
    {
        return None;
    }
    Some(ShareAccessStateFrame {
        kind: "share-access-state".to_owned(),
        version,
        access_mode,
        allowed_subject_ids: object
            .get("allowedSubjectIds")?
            .as_array()?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        session_mode,
        allows_fork: object.get("allowsFork").and_then(Value::as_bool),
        expires_at: object
            .get("expiresAt")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// Routing fields an opaque viewer request carries, for logging only.
pub fn viewer_request_fields(body: &Value) -> (String, String) {
    let Some(object) = body.as_object() else {
        return ("unknown".to_owned(), "-".to_owned());
    };
    let op = object
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let stream_id = object
        .get("id")
        .and_then(Value::as_u64)
        .map(|id| id.to_string())
        .unwrap_or_else(|| "-".to_owned());
    (op, stream_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn relay_rpc_requires_actor_and_positive_id() {
        let actor = json!({"providerId":"p","tenantId":"t","subjectId":"s"});
        let valid =
            json!({"type":"share-rpc","id":1,"body":{"op":"call"},"actor":actor}).to_string();
        assert!(matches!(
            parse_relay_frame(&valid),
            Some(RelayFrame::Rpc(_))
        ));
        let bad = valid.replace("\"id\":1", "\"id\":0");
        assert_eq!(parse_relay_frame(&bad), None);
    }

    #[test]
    fn access_state_needs_no_rpc_id_and_is_complete() {
        let text = json!({
            "type":"share-access-state","version":2,"accessMode":"open",
            "allowedSubjectIds":[],"sessionMode":"view"
        })
        .to_string();
        assert!(matches!(
            parse_relay_frame(&text),
            Some(RelayFrame::AccessState(_))
        ));
        let invalid = text.replace(
            "\"sessionMode\":\"view\"",
            "\"sessionMode\":\"fork-readonly\"",
        );
        assert_eq!(parse_relay_frame(&invalid), None);
    }

    #[test]
    fn unsupported_frames_get_scoped_refusals() {
        let refusal = unsupported_frame_refusal("{\"type\":\"future\",\"id\":7}").unwrap();
        assert_eq!(refusal.status, 501);
        let invalid = unsupported_frame_refusal("{\"type\":\"share-rpc\",\"id\":7}").unwrap();
        assert_eq!(invalid.status, 400);
        assert!(unsupported_frame_refusal("{\"type\":\"share-rpc-cancel\",\"id\":7}").is_none());
    }

    #[test]
    fn ipc_commands_validate_registration_uuid_v4() {
        let token = "123e4567-e89b-42d3-a456-426614174000";
        let spec = json!({
            "type":"add-share","registrationToken":token,
            "share":{"shareId":"sh","sessionId":"se","sessionTitle":"t","accessMode":"open",
            "relay":"https://relay","gatewayToken":"g","ownerDisplayName":"o","allowedSubjectIds":[]}
        });
        assert!(matches!(
            parse_tunnel_worker_command(&spec),
            Some(TunnelWorkerCommand::AddShare { .. })
        ));
        let bad = spec.to_string().replace("42d3", "12d3");
        let bad_value: Value = dsh_prelude::serde_json::from_str(&bad).unwrap();
        assert_eq!(parse_tunnel_worker_command(&bad_value), None);
    }
}
