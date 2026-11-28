//! Session vocabulary types ported from `packages/core/session/src/types.ts`.
//!
//! Core payload shapes are typed precisely. Merge-extensible LLM and plugin
//! lanes retain their extension JSON inside the canonical payload types while
//! `surface` and `validation` enforce the fixed envelope invariants.

use dsh_core::events::{EventEnvelope, SESSION_FORMAT_VERSION as CORE_SESSION_FORMAT_VERSION};
pub use dsh_core::ids::{
    MAX_SAFE_INTEGER, SessionId, SessionLogOffset, SessionSeq, SessionSeqCursor,
};
pub use dsh_core::session_header::SessionOrigin;
use dsh_llm_llm::units::u085a::AssistantStreamRecord;
use dsh_llm_llm::units::u085b::{
    ContentBlock, LlmCallConfig, LlmFailure, Message as LlmMessage, MessageSource, TokenUsage,
    ToolSchema,
};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

/// Current logical Session format version.
pub const SESSION_FORMAT_VERSION: u32 = CORE_SESSION_FORMAT_VERSION;

/// Brand a string as a session id.
pub fn session_id(id: impl Into<String>) -> SessionId {
    SessionId::from(id.into())
}

fn non_negative_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value >= 0.0 && value <= MAX_SAFE_INTEGER as f64
}

fn js_number_string(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".into()
        } else {
            "Infinity".into()
        };
    }

    // Rust's lower-exponential formatter supplies the shortest round-trip
    // digits; ECMAScript chooses fixed notation for decimal exponents
    // [-6, 20] and exponent notation outside that range.
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("lower-exponential number");
    let exponent: i32 = exponent.parse().expect("numeric exponent");
    let mut digits: String = mantissa.chars().filter(|ch| *ch != '.').collect();
    while digits.len() > 1 && digits.ends_with('0') {
        digits.pop();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if (-6..21).contains(&exponent) {
        let decimal_pos = exponent + 1;
        let mut out = String::new();
        if decimal_pos <= 0 {
            out.push_str("0.");
            out.push_str(&"0".repeat((-decimal_pos) as usize));
            out.push_str(&digits);
        } else if decimal_pos as usize >= digits.len() {
            out.push_str(&digits);
            out.push_str(&"0".repeat(decimal_pos as usize - digits.len()));
        } else {
            let split = decimal_pos as usize;
            out.push_str(&digits[..split]);
            out.push('.');
            out.push_str(&digits[split..]);
        }
        format!("{sign}{out}")
    } else {
        let first = &digits[..1];
        let rest = &digits[1..];
        let plus = if exponent >= 0 { "+" } else { "" };
        if rest.is_empty() {
            format!("{sign}{first}e{plus}{exponent}")
        } else {
            format!("{sign}{first}.{rest}e{plus}{exponent}")
        }
    }
}

fn js_array_index_key(key: &str) -> Option<u32> {
    if key.is_empty()
        || (key.len() > 1 && key.starts_with('0'))
        || !key.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let index: u32 = key.parse().ok()?;
    // ECMAScript array-index property keys end at 2^32 - 2.
    (index != u32::MAX && index.to_string() == key).then_some(index)
}

fn write_canonical_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Number(number) => out.push_str(&js_number_string(number.as_f64().unwrap_or(0.0))),
        Value::String(value) => out
            .push_str(&dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())),
        Value::Array(values) => {
            out.push('[');
            for (index, item) in values.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        Value::Object(object) => {
            out.push('{');
            let mut indexed: Vec<(u32, &String, &Value)> = object
                .iter()
                .filter_map(|(key, value)| js_array_index_key(key).map(|index| (index, key, value)))
                .collect();
            indexed.sort_by_key(|(index, _, _)| *index);
            let mut first = true;
            let mut write_entry = |key: &str, value: &Value| {
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(
                    &dsh_prelude::serde_json::to_string(key).unwrap_or_else(|_| "\"\"".into()),
                );
                out.push(':');
                write_canonical_json(value, out);
            };
            for (_, key, value) in indexed {
                write_entry(key, value);
            }
            for (key, value) in object {
                if js_array_index_key(key).is_none() {
                    write_entry(key, value);
                }
            }
            out.push('}');
        }
    }
}

/// JSON.stringify over the lossless JSON value domain, including JavaScript's
/// numeric spelling and integer-key property ordering.
pub(crate) fn canonical_json_string(value: &Value) -> String {
    let mut out = String::new();
    write_canonical_json(value, &mut out);
    out
}

/// Admit a numeric value as an existing Session event position.
pub fn session_seq(value: f64) -> Result<SessionSeq, String> {
    // JavaScript's Object.is(-0, -0) rejection is observable at the source
    // boundary. In the JSON/Rust numeric domain zero is canonical, but keep the
    // explicit signbit rejection for direct native callers.
    if !non_negative_safe_integer(value) || (value == 0.0 && value.is_sign_negative()) {
        return Err(format!(
            "SessionSeq must be a non-negative safe integer, got {}",
            js_number_string(value)
        ));
    }
    SessionSeq::try_from(value as u64).map_err(str::to_owned)
}

/// Admit a numeric value as a Session log offset.
pub fn session_log_offset(value: f64) -> Result<SessionLogOffset, String> {
    if !non_negative_safe_integer(value) || (value == 0.0 && value.is_sign_negative()) {
        return Err(format!(
            "SessionLogOffset must be a non-negative safe integer, got {}",
            js_number_string(value)
        ));
    }
    SessionLogOffset::try_from(value as u64).map_err(str::to_owned)
}

/// Inclusive event watermark, or `-1` before any event exists. Reexported from core.
pub type OptionalSessionSeq = Option<SessionSeq>;

/// Immutable validated storage metadata. Unknown keys are retained losslessly:
/// the TypeScript validator validates known fields but intentionally does not
/// strip foreign metadata from the object it freezes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SessionOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
    /// Original ordered JSON object retained by validation. TypeScript freezes
    /// the input header in place, so durable re-serialization observes the
    /// original key order and numeric spelling; this hidden provenance field
    /// preserves that wire behavior without exposing mutation of a validated header.
    #[serde(skip)]
    pub raw: Option<Value>,
}

impl SessionHeader {
    /// Construct the fixed required fields; optional metadata starts absent.
    pub fn new(id: SessionId, created_at: u64, is_seeded: bool) -> Self {
        Self {
            version: SESSION_FORMAT_VERSION,
            id,
            created_at,
            cwd: None,
            parent_session: None,
            is_seeded,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
            extra: Map::new(),
            raw: None,
        }
    }
}

/// Caller-supplied storage fields folded by `build_session_header`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHeaderMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_seeded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SessionOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Options for creating a session through the store.
#[derive(Debug, Clone, PartialEq)]
pub struct CreateSessionOptions {
    pub seed: Option<Vec<SessionEvent>>,
    pub inherited_event_count: Option<SessionLogOffset>,
    pub meta: Option<SessionHeaderMeta>,
}

/// Aliasing state of an adoptable Session seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionSeedEventState {
    #[serde(rename = "detached")]
    Detached,
    #[serde(rename = "shared-frozen")]
    SharedFrozen,
}

/// Adoptable storage values transferred to session preparation.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredSessionOptions {
    pub seed: Vec<SessionEvent>,
    pub meta: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub event_state: SessionSeedEventState,
}

/// Inputs accepted while constructing an unpublished Session.
#[derive(Debug, Clone, PartialEq)]
pub enum PrepareSessionOptions {
    Create(CreateSessionOptions),
    Restored(RestoredSessionOptions),
}

/// Why an active agent driver was cancelled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AgentCancelCause {
    User,
    Parent,
    Hook { reason: String },
    Disposed,
}

/// Durable cancellation cause, including legacy imports with no cause.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TurnEndCancelCause {
    User,
    Parent,
    Hook { reason: String },
    Disposed,
    Legacy,
}

/// Type-level catalog of core turn-end variants.
///
/// TypeScript exposes this as a merge-extensible interface whose values form
/// `TurnEndReason`. Rust has no declaration merging or mapped-object type
/// operator, so the catalog is represented explicitly here while the durable
/// union below carries the exact wire representation.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnEndReasonMap {
    pub completed: TurnEndReason,
    pub aborted: TurnEndReason,
    pub blocked: TurnEndReason,
    pub error: TurnEndReason,
    pub max_tokens: TurnEndReason,
    pub interrupted: TurnEndReason,
    pub forked: TurnEndReason,
}

/// Why a turn ended. Provider/plugin failure facts remain lossless JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TurnEndReason {
    Completed,
    Aborted { reason: TurnEndCancelCause },
    Blocked,
    Error { error: LlmFailure },
    MaxTokens,
    Interrupted,
    Forked,
}

/// JSON literal `true` for oracle fields typed as optional `true` rather than boolean.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct JsonTrue;

impl Serialize for JsonTrue {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(true)
    }
}

impl<'de> Deserialize<'de> for JsonTrue {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = bool::deserialize(deserializer)?;
        if value {
            Ok(Self)
        } else {
            Err(dsh_prelude::serde::de::Error::custom(
                "expected literal true",
            ))
        }
    }
}

/// Effective config fields materialized from the exact adapter rather than proposed by a caller.
///
/// The oracle type admits only `true` for each marker. Deserialization is
/// deliberately strict at the typed boundary; raw persistence rows are validated
/// before they are read through this representation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmCallConfigAdapterDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<JsonTrue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<JsonTrue>,
}

impl LlmCallConfigAdapterDefaults {
    /// Whether at least one adapter-owned default is effective.
    pub fn is_effective(self) -> bool {
        self.reasoning_effort.is_some() || self.max_tokens.is_some()
    }
}

/// Logged request state outside derived history.
///
/// This is the precise oracle header vocabulary rather than an opaque JSON
/// object: the conversation config, adapter-default markers, tool schemas, and
/// system-prompt retirement rule all have static shape. Optional canonical-empty
/// fields are absent in serialized form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochHeader {
    pub config: LlmCallConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_defaults: Option<LlmCallConfigAdapterDefaults>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolSchema>>,
    // `system` is persistence-reserved retired syntax and has no representable value.
}

/// How a route incorporates updated system instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SystemPromptUpdate {
    #[serde(rename = "in-history")]
    InHistory,
}

/// Registration-bound metadata for one resolved model route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestContext {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<SystemPromptUpdate>,
}

/// Why a `request/header` snapshot was appended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestHeaderReason {
    Initial,
    Resume,
    Change,
    Series,
}

/// One immutable entry in the session log.
pub type SessionEvent = EventEnvelope;

/// A user-role specialization of the shared durable message representation.
#[derive(Debug, Clone, PartialEq)]
pub struct UserMessage(LlmMessage);

/// A rendered system prompt attributed to the system-prompt producer.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemMessage(LlmMessage);

/// Incremental agent session changes in conversation order.
#[derive(Debug, Clone, PartialEq)]
pub struct DeveloperMessage(LlmMessage);

/// A model-produced assistant specialization.
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantMessage(LlmMessage);

/// A first-class tool-role message carrying one tool invocation result.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResultMessage(LlmMessage);

macro_rules! implement_role_message {
    ($name:ident, $variant:ident, $role:literal) => {
        impl $name {
            /// Construct the role-specialized canonical LLM message.
            pub fn new(id: String, content: Vec<ContentBlock>, source: MessageSource) -> Self {
                Self(LlmMessage::$variant {
                    id,
                    content,
                    source,
                })
            }

            /// Borrow the canonical LLM message enum value.
            pub fn message(&self) -> &LlmMessage {
                &self.0
            }

            /// Unwrap the canonical LLM message enum value.
            pub fn into_message(self) -> LlmMessage {
                self.0
            }
        }

        impl Serialize for $name {
            fn serialize<S: dsh_prelude::serde::Serializer>(
                &self,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                self.0.serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Self, D::Error> {
                let message = LlmMessage::deserialize(deserializer)?;
                if message.role() == $role {
                    Ok(Self(message))
                } else {
                    Err(dsh_prelude::serde::de::Error::custom(format!(
                        concat!("message must have role \"", $role, "\", got \"{}\""),
                        message.role()
                    )))
                }
            }
        }
    };
}

implement_role_message!(UserMessage, User, "user");
implement_role_message!(SystemMessage, System, "system");
implement_role_message!(DeveloperMessage, Developer, "developer");
implement_role_message!(AssistantMessage, Assistant, "assistant");

impl ToolResultMessage {
    /// Construct a tool result message with its correlated provider call id.
    pub fn new(
        id: String,
        content: Vec<ContentBlock>,
        source: MessageSource,
        tool_call_id: String,
        is_error: Option<bool>,
    ) -> Self {
        Self(LlmMessage::Tool {
            id,
            content,
            source,
            tool_call_id,
            is_error,
        })
    }

    /// Borrow the canonical LLM message enum value.
    pub fn message(&self) -> &LlmMessage {
        &self.0
    }

    /// Unwrap the canonical LLM message enum value.
    pub fn into_message(self) -> LlmMessage {
        self.0
    }
}

impl Serialize for ToolResultMessage {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ToolResultMessage {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let message = LlmMessage::deserialize(deserializer)?;
        if message.role() == "tool" {
            Ok(Self(message))
        } else {
            Err(dsh_prelude::serde::de::Error::custom(format!(
                "message must have role \"tool\", got \"{}\"",
                message.role()
            )))
        }
    }
}

/// One turn-opening ordinal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnStartData {
    pub turn: u64,
}

/// One turn-closing ordinal and exact end reason.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnEndData {
    pub turn: u64,
    pub reason: TurnEndReason,
}

/// One step boundary ordinal pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepBoundaryData {
    pub turn: u64,
    pub step: u64,
}

/// Incremental agent session change admitted at the named turn and step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeveloperMessageData {
    pub turn: u64,
    pub step: u64,
    pub message: DeveloperMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_seq: Option<SessionSeq>,
}

/// System instructions and notices on the model-visible surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemMessageData {
    pub turn: u64,
    pub step: u64,
    pub message: SystemMessage,
}

/// Assembled assistant message for one step, with its exact compact stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantMessageData {
    pub turn: u64,
    pub step: u64,
    pub message: AssistantMessage,
    pub stream: Vec<AssistantStreamRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<JsonTrue>,
}

/// One model attempt that committed no surface message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantAttemptData {
    pub turn: u64,
    pub step: u64,
    pub stream: Vec<AssistantStreamRecord>,
}

/// The model requested one tool invocation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallData {
    pub turn: u64,
    pub step: u64,
    pub call_id: String,
    pub name: String,
    pub arguments: String,
}

/// Optional failure identity and raw user-facing reason for one tool result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolResultError {
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A completed tool call's model-facing result and presentation metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolResultData {
    pub turn: u64,
    pub step: u64,
    pub message: ToolResultMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolResultError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Full header for the next request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestHeaderData {
    pub header: EpochHeader,
    pub reason: RequestHeaderReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_series: Option<JsonTrue>,
}

/// Separator between inherited or restored history and later lifecycle-owned work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionEndSeedData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited: Option<JsonTrue>,
}

/// Precise payload for every core session event, plus the oracle's
/// merge-extensible raw extension slot.
///
/// The extension slot is not an admission of imprecision: plugin-owned event
/// schemas live in their owning crates, exactly as TypeScript declaration
/// merging delegates their types to those packages. Core events deserialize
/// into the precise variants above and serialize back to the same logical JSON.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEventPayload {
    TurnStart(TurnStartData),
    TurnEnd(TurnEndData),
    StepStart(StepBoundaryData),
    StepEnd(StepBoundaryData),
    UserMessage(UserMessage),
    DeveloperMessage(DeveloperMessageData),
    SystemMessage(SystemMessageData),
    AssistantMessage(AssistantMessageData),
    AssistantAttempt(AssistantAttemptData),
    ToolCall(ToolCallData),
    ToolResult(ToolResultData),
    RequestHeader(RequestHeaderData),
    RequestContext(RequestContext),
    SessionEndSeed(SessionEndSeedData),
    Extension { kind: String, data: Value },
}

impl SessionEventPayload {
    /// Exact event-type discriminator paired with this payload variant.
    pub fn kind(&self) -> &str {
        match self {
            Self::TurnStart(_) => "turn/start",
            Self::TurnEnd(_) => "turn/end",
            Self::StepStart(_) => "step/start",
            Self::StepEnd(_) => "step/end",
            Self::UserMessage(_) => "user/message",
            Self::DeveloperMessage(_) => "developer/message",
            Self::SystemMessage(_) => "system/message",
            Self::AssistantMessage(_) => "assistant/message",
            Self::AssistantAttempt(_) => "assistant/attempt",
            Self::ToolCall(_) => "tool/call",
            Self::ToolResult(_) => "tool/result",
            Self::RequestHeader(_) => "request/header",
            Self::RequestContext(_) => "request/context",
            Self::SessionEndSeed(_) => "session/end-seed",
            Self::Extension { kind, .. } => kind,
        }
    }

    /// Serialize the payload into its exact logical JSON shape.
    pub fn to_value(&self) -> Result<Value, String> {
        macro_rules! encode {
            ($value:expr) => {
                dsh_prelude::serde_json::to_value($value).map_err(|error| error.to_string())
            };
        }
        match self {
            Self::TurnStart(value) => encode!(value),
            Self::TurnEnd(value) => encode!(value),
            Self::StepStart(value) => encode!(value),
            Self::StepEnd(value) => encode!(value),
            Self::UserMessage(value) => encode!(value),
            Self::DeveloperMessage(value) => encode!(value),
            Self::SystemMessage(value) => encode!(value),
            Self::AssistantMessage(value) => encode!(value),
            Self::AssistantAttempt(value) => encode!(value),
            Self::ToolCall(value) => encode!(value),
            Self::ToolResult(value) => encode!(value),
            Self::RequestHeader(value) => encode!(value),
            Self::RequestContext(value) => encode!(value),
            Self::SessionEndSeed(value) => encode!(value),
            Self::Extension { data, .. } => Ok(data.clone()),
        }
    }

    /// Parse one payload under its event-type discriminator.
    pub fn from_value(kind: &str, value: Value) -> Result<Self, String> {
        macro_rules! decode {
            ($ty:ty, $variant:expr) => {{
                let decoded: $ty = dsh_prelude::serde_json::from_value(value)
                    .map_err(|error| format!("invalid {kind} payload: {error}"))?;
                Ok($variant(decoded))
            }};
        }
        match kind {
            "turn/start" => decode!(TurnStartData, Self::TurnStart),
            "turn/end" => decode!(TurnEndData, Self::TurnEnd),
            "step/start" => decode!(StepBoundaryData, Self::StepStart),
            "step/end" => decode!(StepBoundaryData, Self::StepEnd),
            "user/message" => decode!(UserMessage, Self::UserMessage),
            "developer/message" => decode!(DeveloperMessageData, Self::DeveloperMessage),
            "system/message" => decode!(SystemMessageData, Self::SystemMessage),
            "assistant/message" => decode!(AssistantMessageData, Self::AssistantMessage),
            "assistant/attempt" => decode!(AssistantAttemptData, Self::AssistantAttempt),
            "tool/call" => decode!(ToolCallData, Self::ToolCall),
            "tool/result" => decode!(ToolResultData, Self::ToolResult),
            "request/header" => decode!(RequestHeaderData, Self::RequestHeader),
            "request/context" => decode!(RequestContext, Self::RequestContext),
            "session/end-seed" => decode!(SessionEndSeedData, Self::SessionEndSeed),
            _ => Ok(Self::Extension {
                kind: kind.to_owned(),
                data: value,
            }),
        }
    }
}

/// One immutable core-typed session event paired with precise surface metadata.
///
/// `EventEnvelope` remains the raw persistence row representation so unknown
/// required records and plugin extension rows round-trip byte-for-byte through
/// storage. This view is the precise oracle interpretation constructed at the
/// session boundary; conversion validates discriminant/payload agreement and
/// canonicalizes only the typed logical representation, never the stored row.
#[derive(Debug, Clone, PartialEq)]
pub struct PreciseSessionEvent {
    pub payload: SessionEventPayload,
    pub seq: SessionSeq,
    pub time: i64,
    pub surface_op: Option<SurfaceOp>,
    pub source_event_seqs: Option<Vec<SessionSeq>>,
    pub ignorable: Option<bool>,
}

impl PreciseSessionEvent {
    /// Interpret one raw persistence/event envelope through the precise core contracts.
    pub fn from_envelope(event: &EventEnvelope) -> Result<Self, String> {
        let payload = SessionEventPayload::from_value(&event.kind, event.data.clone())?;
        let surface_op = event
            .surface_op
            .clone()
            .map(|value| {
                dsh_prelude::serde_json::from_value(value).map_err(|error| error.to_string())
            })
            .transpose()?;
        let source_event_seqs = event
            .source_event_seqs
            .clone()
            .map(|value| {
                let raw: Vec<u64> = dsh_prelude::serde_json::from_value(value)
                    .map_err(|error| error.to_string())?;
                raw.into_iter()
                    .map(|seq| SessionSeq::try_from(seq).map_err(str::to_owned))
                    .collect()
            })
            .transpose()?;
        Ok(Self {
            payload,
            seq: event.seq,
            time: event.time,
            surface_op,
            source_event_seqs,
            ignorable: event.ignorable,
        })
    }

    /// Convert the precise logical event to the raw envelope used at persistence boundaries.
    pub fn to_envelope(&self) -> Result<EventEnvelope, String> {
        Ok(EventEnvelope {
            kind: self.payload.kind().to_owned(),
            seq: self.seq,
            time: self.time,
            data: self.payload.to_value()?,
            surface_op: self
                .surface_op
                .map(|op| dsh_prelude::serde_json::to_value(op).map_err(|error| error.to_string()))
                .transpose()?,
            source_event_seqs: self
                .source_event_seqs
                .as_ref()
                .map(|seqs| {
                    let raw: Vec<u64> = seqs.iter().map(|seq| seq.get()).collect();
                    dsh_prelude::serde_json::to_value(raw).map_err(|error| error.to_string())
                })
                .transpose()?,
            ignorable: self.ignorable,
        })
    }
}

impl Serialize for PreciseSessionEvent {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        self.to_envelope()
            .map_err(dsh_prelude::serde::ser::Error::custom)?
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PreciseSessionEvent {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let envelope = EventEnvelope::deserialize(deserializer)?;
        Self::from_envelope(&envelope).map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// Core entries of the merge-extensible session event map.
///
/// TypeScript narrows `data` through declaration merging and mapped unions.
/// Rust cannot express plugin declaration merging; this catalog keeps the core
/// keys explicit with their precise payload contracts; plugin declarations merge through
/// `SessionEventPayload::Extension` at runtime.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEventMap {
    pub turn_start: TurnStartData,
    pub turn_end: TurnEndData,
    pub step_start: StepBoundaryData,
    pub step_end: StepBoundaryData,
    pub user_message: UserMessage,
    pub developer_message: DeveloperMessageData,
    pub system_message: SystemMessageData,
    pub assistant_message: AssistantMessageData,
    pub assistant_attempt: AssistantAttemptData,
    pub tool_call: ToolCallData,
    pub tool_result: ToolResultData,
    pub request_header: RequestHeaderData,
    pub request_context: RequestContext,
    pub session_end_seed: SessionEndSeedData,
}

/// Event-type keys are merge-extensible in TypeScript. In the native port the
/// envelope carries the exact string and validators own admission.
pub type SessionEventType = String;

/// A message-producing event carrying its required surface operation.
pub type SurfaceEvent = SessionEvent;

/// The subset of event types whose events produce LLM messages.
pub const SURFACE_EVENT_TYPES: &[&str] = &[
    "system/message",
    "developer/message",
    "user/message",
    "assistant/message",
    "tool/result",
];

/// How a session event entered the ordered surface.
///
/// The serde representation is the exact Session wire shape: the string
/// `"append"` or `{ "op": "replace", "startSeq": ..., "endSeq": ... }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceOp {
    Append,
    Replace {
        start_seq: SessionSeq,
        end_seq: SessionSeq,
    },
}

impl Serialize for SurfaceOp {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match self {
            Self::Append => serializer.serialize_str("append"),
            Self::Replace { start_seq, end_seq } => {
                use dsh_prelude::serde::ser::SerializeMap;
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("op", "replace")?;
                map.serialize_entry("startSeq", &start_seq.get())?;
                map.serialize_entry("endSeq", &end_seq.get())?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for SurfaceOp {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.as_str() == Some("append") {
            return Ok(Self::Append);
        }
        let Some(object) = value.as_object() else {
            return Err(dsh_prelude::serde::de::Error::custom("invalid surfaceOp"));
        };
        let op = object.get("op").and_then(Value::as_str);
        let start = object.get("startSeq").and_then(|value| {
            value.as_u64().or_else(|| {
                value.as_f64().and_then(|number| {
                    (number.is_finite() && number.fract() == 0.0 && number >= 0.0)
                        .then_some(number as u64)
                })
            })
        });
        let end = object.get("endSeq").and_then(|value| {
            value.as_u64().or_else(|| {
                value.as_f64().and_then(|number| {
                    (number.is_finite() && number.fract() == 0.0 && number >= 0.0)
                        .then_some(number as u64)
                })
            })
        });
        if op == Some("replace") && object.len() == 3 {
            if let (Some(start), Some(end)) = (start, end) {
                let start_seq =
                    SessionSeq::try_from(start).map_err(dsh_prelude::serde::de::Error::custom)?;
                let end_seq =
                    SessionSeq::try_from(end).map_err(dsh_prelude::serde::de::Error::custom)?;
                return Ok(Self::Replace { start_seq, end_seq });
            }
        }
        Err(dsh_prelude::serde::de::Error::custom("invalid surfaceOp"))
    }
}

/// Surface placement and cited source-event seqs proposed for append.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceIntent {
    pub surface_op: SurfaceOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Vec<SessionSeq>>,
}

/// One positional event proposed for append, before sequence/time assignment.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEventInput {
    pub kind: String,
    pub data: SessionEventPayload,
    pub surface_op: Option<SurfaceOp>,
    pub source_event_seqs: Option<Vec<SessionSeq>>,
}

/// Event type of an experimental plugin record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PluginRecordType(pub String);

/// Merge-extensible catalog of plugin record payloads.
///
/// The TypeScript interface starts empty and plugins merge entries into it.
/// Rust plugin lanes own their concrete payload types; this unit struct marks
/// the extension point without inventing a closed payload set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PluginRecordMap;

/// One committed experimental plugin record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginRecord {
    #[serde(rename = "type")]
    pub kind: PluginRecordType,
    pub seq: SessionSeq,
    pub time: i64,
    pub data: Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn canonical_json_string_matches_javascript_number_and_key_ordering() {
        let value = json!({
            "2": "two",
            "0": "zero",
            "a": 1.0,
            "small": 1e-7,
            "large": 1e21,
            "fraction": 1e-6,
            "negativeZero": -0.0,
        });
        assert_eq!(
            canonical_json_string(&value),
            "{\"0\":\"zero\",\"2\":\"two\",\"a\":1,\"small\":1e-7,\"large\":1e+21,\"fraction\":0.000001,\"negativeZero\":0}"
        );
    }
    #[test]
    fn precise_event_roundtrips_core_payload_and_surface_metadata() {
        let envelope = EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 7,
            data: json!({"turn": 1}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        };
        let precise = PreciseSessionEvent::from_envelope(&envelope).unwrap();
        assert!(matches!(precise.payload, SessionEventPayload::TurnStart(_)));
        let encoded = dsh_prelude::serde_json::to_value(&precise).unwrap();
        assert_eq!(encoded["data"], json!({"turn": 1}));
        let decoded: PreciseSessionEvent = dsh_prelude::serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, precise);
    }
}
