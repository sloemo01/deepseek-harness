//! Versioned source, query, and extension frames exchanged by Inspector realms and the Worker.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

use super::cdp::{ClientRuntimeFrame, INSPECTOR_PROTOCOL_VERSION};
use super::cordis::{CordisRuntimeSourceKind, CordisRuntimeTree};
use super::ids::{InspectorQueryRequestId, InspectorSourceGeneration, InspectorSourceId};
use super::validation::{
    ProtocolResult, exact_keys, exact_object, finite_number_field, natural_value, string_field,
    validate_topic,
};

/// Realm producing observations.
pub type InspectorSourceKind = CordisRuntimeSourceKind;

/// Optional protocols implemented by one source generation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum InspectorSourceCapability {
    #[serde(rename = "client-runtime")]
    ClientRuntime { origin: String },
    #[serde(rename = "client-console")]
    ClientConsole,
    #[serde(rename = "client-sources")]
    ClientSources,
}

impl InspectorSourceCapability {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::ClientRuntime { .. } => "client-runtime",
            Self::ClientConsole => "client-console",
            Self::ClientSources => "client-sources",
        }
    }
}

/// One logical source and connection generation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorSourceDescriptor {
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub kind: InspectorSourceKind,
    pub label: String,
    pub time_origin_ms: f64,
    pub capabilities: Vec<InspectorSourceCapability>,
}

impl super::cordis::CordisTreeSource for InspectorSourceDescriptor {
    fn source_id(&self) -> &str {
        self.source_id.as_str()
    }

    fn kind(&self) -> CordisRuntimeSourceKind {
        self.kind
    }

    fn label(&self) -> &str {
        &self.label
    }
}

/// One domain-owned observation before its sequence is assigned.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorRecordInput {
    pub monotonic_ms: f64,
    pub topic: String,
    pub payload: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceOpenFrame {
    pub v: u64,
    pub t: String,
    pub source: InspectorSourceDescriptor,
    pub topics: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceReplaceFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub next_sequence: u64,
    pub records: Vec<InspectorRecordInput>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceAppendFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub first_sequence: u64,
    pub dropped_before: u64,
    pub records: Vec<InspectorRecordInput>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceCloseFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
}

/// Every source-to-Worker frame understood by the registry.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceToWorkerFrame {
    Open(SourceOpenFrame),
    Replace(SourceReplaceFrame),
    Append(SourceAppendFrame),
    Close(SourceCloseFrame),
    ClientRuntimeResponse(ClientRuntimeFrame),
    ClientConsoleEvent(Value),
    ClientSourceResponse(Value),
}

/// Every Worker-to-source control frame. Extension frames retain their exact typed representation
/// where one exists; frame construction is centralized so byte limits are enforced before send.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "t")]
pub enum WorkerToSourceFrame {
    #[serde(rename = "source/accepted")]
    SourceAccepted {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
    },
    #[serde(rename = "source/append-acknowledged")]
    SourceAppendAcknowledged {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        #[serde(rename = "nextSequence")]
        next_sequence: u64,
    },
    #[serde(rename = "source/resnapshot")]
    SourceResnapshot {
        v: u64,
        #[serde(rename = "sourceId")]
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        #[serde(rename = "expectedSequence")]
        expected_sequence: u64,
        reason: String,
    },
    #[serde(rename = "source/rejected")]
    SourceRejected {
        v: u64,
        code: SourceRejectionCode,
        message: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceRejectionCode {
    InvalidFrame,
    VersionMismatch,
    Unauthorized,
}

/// Validate and parse one source frame received at a process or network boundary.
pub fn parse_source_frame(
    value: &Value,
    max_records: usize,
) -> ProtocolResult<SourceToWorkerFrame> {
    let object = value.as_object().ok_or_else(|| {
        "inspector protocol: source frame must be a lossless JSON object".to_owned()
    })?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION) {
        return Err(format!(
            "inspector protocol: unsupported version {}",
            object.get("v").unwrap_or(&Value::Null)
        ));
    }
    let frame_type = object
        .get("t")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: invalid source frame".to_owned())?;
    match frame_type {
        "source/open" => parse_open(value).map(SourceToWorkerFrame::Open),
        "source/replace" => {
            parse_records_frame(value, max_records, true).map(|frame| match frame {
                RecordsFrame::Replace(frame) => SourceToWorkerFrame::Replace(frame),
                RecordsFrame::Append(_) => unreachable!(),
            })
        }
        "source/append" => {
            parse_records_frame(value, max_records, false).map(|frame| match frame {
                RecordsFrame::Append(frame) => SourceToWorkerFrame::Append(frame),
                RecordsFrame::Replace(_) => unreachable!(),
            })
        }
        "source/close" => {
            exact_keys(
                object,
                &["v", "t", "sourceId", "generation"],
                "source/close frame",
            )?;
            Ok(SourceToWorkerFrame::Close(SourceCloseFrame {
                v: INSPECTOR_PROTOCOL_VERSION,
                t: frame_type.to_owned(),
                source_id: parse_source_id(object)?,
                generation: parse_generation(object)?,
            }))
        }
        "client-runtime/response" => serde_json::from_value::<ClientRuntimeFrame>(value.clone())
            .map(SourceToWorkerFrame::ClientRuntimeResponse)
            .map_err(|error| {
                format!("inspector protocol: invalid Client Runtime response: {error}")
            }),
        "client-console/event" => validate_extension_envelope(
            object,
            &["v", "t", "sourceId", "generation", "sessionId", "event"],
            "Client Console event frame",
        )
        .map(|()| SourceToWorkerFrame::ClientConsoleEvent(value.clone())),
        "client-sources/response" => validate_extension_envelope(
            object,
            &[
                "v",
                "t",
                "sourceId",
                "generation",
                "sessionId",
                "requestId",
                "outcome",
            ],
            "Client source response",
        )
        .map(|()| SourceToWorkerFrame::ClientSourceResponse(value.clone())),
        other => Err(format!(
            "inspector protocol: unknown source frame {}",
            Value::String(other.to_owned())
        )),
    }
}

fn validate_extension_envelope(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    keys: &[&str],
    label: &str,
) -> ProtocolResult<()> {
    exact_keys(object, keys, label)?;
    parse_source_id(object)?;
    parse_generation(object)?;
    let session = object
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {label} has an invalid sessionId"))?;
    if session.is_empty() || session.len() > 256 {
        return Err(format!(
            "inspector protocol: {label} has an invalid sessionId"
        ));
    }
    Ok(())
}

fn parse_open(value: &Value) -> ProtocolResult<SourceOpenFrame> {
    let object = exact_object(value, &["v", "t", "source", "topics"], "source/open frame")?;
    let source_value = object
        .get("source")
        .ok_or_else(|| "inspector protocol: source/open needs source and topics".to_owned())?;
    let source_object = exact_object(
        source_value,
        &[
            "sourceId",
            "generation",
            "kind",
            "label",
            "timeOriginMs",
            "capabilities",
        ],
        "source descriptor",
    )?;
    let kind_text = source_object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: invalid source kind".to_owned())?;
    let kind = match kind_text {
        "host" => InspectorSourceKind::Host,
        "client" => InspectorSourceKind::Client,
        _ => return Err("inspector protocol: invalid source kind".to_owned()),
    };
    let label = string_field(source_object, "label")?;
    if label.is_empty() || label.len() > 256 {
        return Err("inspector protocol: source label must contain 1 to 256 characters".to_owned());
    }
    let time_origin_ms = finite_number_field(source_object, "timeOriginMs")?;
    let capability_values = source_object
        .get("capabilities")
        .and_then(Value::as_array)
        .ok_or_else(|| "inspector protocol: source capabilities must be an array".to_owned())?;
    let mut capabilities = Vec::with_capacity(capability_values.len());
    for capability in capability_values {
        let parsed: InspectorSourceCapability = serde_json::from_value(capability.clone())
            .map_err(|error| format!("inspector protocol: unknown source capability: {error}"))?;
        if capabilities
            .iter()
            .any(|existing: &InspectorSourceCapability| existing.kind() == parsed.kind())
        {
            return Err(format!(
                "inspector protocol: source declares {} more than once",
                parsed.kind()
            ));
        }
        capabilities.push(parsed);
    }
    if kind != InspectorSourceKind::Client && !capabilities.is_empty() {
        return Err(
            "inspector protocol: Host sources cannot declare Client capabilities".to_owned(),
        );
    }
    let topic_values = object
        .get("topics")
        .and_then(Value::as_array)
        .ok_or_else(|| "inspector protocol: source/open needs source and topics".to_owned())?;
    let mut topics = Vec::with_capacity(topic_values.len());
    for topic in topic_values {
        let topic = topic.as_str().ok_or_else(|| {
            "inspector protocol: every source topic must contain 1 to 128 characters".to_owned()
        })?;
        validate_topic(topic)?;
        topics.push(topic.to_owned());
    }
    Ok(SourceOpenFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "source/open".to_owned(),
        source: InspectorSourceDescriptor {
            source_id: parse_id_field(source_object, "sourceId")?,
            generation: parse_generation_field(source_object)?,
            kind,
            label: label.to_owned(),
            time_origin_ms,
            capabilities,
        },
        topics,
    })
}

enum RecordsFrame {
    Replace(SourceReplaceFrame),
    Append(SourceAppendFrame),
}

fn parse_records_frame(
    value: &Value,
    max_records: usize,
    replace: bool,
) -> ProtocolResult<RecordsFrame> {
    let label = if replace {
        "source/replace frame"
    } else {
        "source/append frame"
    };
    let keys: &[&str] = if replace {
        &[
            "v",
            "t",
            "sourceId",
            "generation",
            "nextSequence",
            "records",
        ]
    } else {
        &[
            "v",
            "t",
            "sourceId",
            "generation",
            "firstSequence",
            "droppedBefore",
            "records",
        ]
    };
    let object = exact_object(value, keys, label)?;
    let record_values = object
        .get("records")
        .and_then(Value::as_array)
        .filter(|records| records.len() <= max_records)
        .ok_or_else(|| format!("inspector protocol: source batch exceeds {max_records} records"))?;
    let mut records = Vec::with_capacity(record_values.len());
    for record in record_values {
        records.push(parse_record(record)?);
    }
    let source_id = parse_source_id(object)?;
    let generation = parse_generation(object)?;
    if replace {
        return Ok(RecordsFrame::Replace(SourceReplaceFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/replace".to_owned(),
            source_id,
            generation,
            next_sequence: natural_value(object.get("nextSequence"), "nextSequence")?,
            records,
        }));
    }
    Ok(RecordsFrame::Append(SourceAppendFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "source/append".to_owned(),
        source_id,
        generation,
        first_sequence: natural_value(object.get("firstSequence"), "firstSequence")?,
        dropped_before: natural_value(object.get("droppedBefore"), "droppedBefore")?,
        records,
    }))
}

fn parse_record(value: &Value) -> ProtocolResult<InspectorRecordInput> {
    let object = exact_object(
        value,
        &["monotonicMs", "topic", "payload"],
        "observation record",
    )?;
    let monotonic_ms = finite_number_field(object, "monotonicMs")?;
    let topic = string_field(object, "topic")?;
    validate_topic(topic)?;
    let payload = object
        .get("payload")
        .cloned()
        .ok_or_else(|| "inspector protocol: invalid observation record".to_owned())?;
    Ok(InspectorRecordInput {
        monotonic_ms,
        topic: topic.to_owned(),
        payload,
    })
}

fn parse_id_field(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    key: &str,
) -> ProtocolResult<InspectorSourceId> {
    InspectorSourceId::new(string_field(object, key)?)
}

fn parse_generation_field(
    object: &dsh_prelude::serde_json::Map<String, Value>,
) -> ProtocolResult<InspectorSourceGeneration> {
    InspectorSourceGeneration::new(string_field(object, "generation")?)
}

fn parse_source_id(
    object: &dsh_prelude::serde_json::Map<String, Value>,
) -> ProtocolResult<InspectorSourceId> {
    parse_id_field(object, "sourceId")
}

fn parse_generation(
    object: &dsh_prelude::serde_json::Map<String, Value>,
) -> ProtocolResult<InspectorSourceGeneration> {
    parse_generation_field(object)
}

/// Closed non-CDP Inspector query command.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum InspectorQuery {
    #[serde(rename = "cordis-tree/get")]
    CordisTreeGet,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum InspectorQueryResult {
    #[serde(rename = "cordis-tree/get")]
    CordisTreeGet { tree: CordisRuntimeTree },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InspectorQueryErrorCode {
    InvalidRequest,
    StaleSource,
    ResultTooLarge,
    InternalError,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorQueryError {
    pub code: InspectorQueryErrorCode,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorQueryRequestFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub request_id: InspectorQueryRequestId,
    pub query: InspectorQuery,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum InspectorQueryOutcome {
    Ok {
        ok: bool,
        result: InspectorQueryResult,
    },
    Err {
        ok: bool,
        error: InspectorQueryError,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorQueryResponseFrame {
    pub v: u64,
    pub t: String,
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub request_id: InspectorQueryRequestId,
    pub outcome: InspectorQueryOutcome,
}

/// Test whether a decoded carrier value belongs to the query protocol before source dispatch.
pub fn is_inspector_query_request_envelope(value: &Value) -> bool {
    value.get("t").and_then(Value::as_str) == Some("query/request")
}

/// Parse one bounded source-to-Worker query request.
pub fn parse_inspector_query_request_frame(
    value: &Value,
) -> ProtocolResult<InspectorQueryRequestFrame> {
    let object = exact_object(
        value,
        &["v", "t", "sourceId", "generation", "requestId", "query"],
        "Inspector query request",
    )?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str) != Some("query/request")
    {
        return Err("inspector protocol: invalid Inspector query request envelope".to_owned());
    }
    let query_value = object
        .get("query")
        .ok_or_else(|| "inspector protocol: invalid Inspector query".to_owned())?;
    let query: InspectorQuery = serde_json::from_value(query_value.clone())
        .map_err(|error| format!("inspector protocol: invalid Inspector query: {error}"))?;
    let request_id = object
        .get("requestId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: requestId must be a string".to_owned())?;
    Ok(InspectorQueryRequestFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "query/request".to_owned(),
        source_id: parse_source_id(object)?,
        generation: parse_generation(object)?,
        request_id: InspectorQueryRequestId::new(request_id)?,
        query,
    })
}

/// Read correlation identity even from a malformed query frame, so failures can be correlated.
pub fn parse_inspector_query_frame_identity(
    value: &Value,
) -> ProtocolResult<(
    InspectorSourceId,
    InspectorSourceGeneration,
    InspectorQueryRequestId,
)> {
    let object = value
        .as_object()
        .ok_or_else(|| "inspector protocol: invalid query request envelope".to_owned())?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || object.get("t").and_then(Value::as_str) != Some("query/request")
    {
        return Err("inspector protocol: invalid query request envelope".to_owned());
    }
    let request_id = object
        .get("requestId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: requestId must be a string".to_owned())?;
    Ok((
        parse_source_id(object)?,
        parse_generation(object)?,
        InspectorQueryRequestId::new(request_id)?,
    ))
}
