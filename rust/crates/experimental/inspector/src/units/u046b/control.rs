//! Exact decoders for Host, Worker, and injected Client lifecycle values.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u046a::validation::{
    ProtocolResult, exact_keys, exact_object, natural_value, string_field,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorWorkerConfig {
    pub host: String,
    pub start_port: u64,
    pub target_id: String,
    pub client_token: String,
    pub client_origins: Vec<String>,
    pub max_source_frame_bytes: u64,
    pub max_source_records_per_frame: u64,
    pub max_retained_requests: u64,
    pub max_journal_bytes: u64,
    pub client_runtime_timeout_ms: u64,
    pub max_cordis_nodes: u64,
    pub max_disconnected_cordis_trees: u64,
    pub max_client_source_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum InspectorHostControl {
    Shutdown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum InspectorWorkerControl {
    Ready {
        host: String,
        port: u64,
        #[serde(rename = "targetId")]
        target_id: String,
    },
    Failure {
        message: String,
    },
    Stopped,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorClientBootstrap {
    pub endpoint: String,
    pub protocol: String,
    pub max_queued_records: u64,
    pub max_queued_bytes: u64,
    pub max_records_per_frame: u64,
    pub max_frame_bytes: u64,
    pub reconnect_base_ms: u64,
    pub reconnect_max_ms: u64,
    pub query_timeout_ms: u64,
    pub max_runtime_objects_per_session: u64,
    pub max_runtime_properties_per_result: u64,
    pub max_cordis_nodes: u64,
    pub max_client_source_bytes: u64,
}

/// Decode the structured-cloned Worker configuration.
pub fn parse_inspector_worker_config(value: &Value) -> ProtocolResult<InspectorWorkerConfig> {
    let record = exact_object(
        value,
        &[
            "host",
            "startPort",
            "targetId",
            "clientToken",
            "clientOrigins",
            "maxSourceFrameBytes",
            "maxSourceRecordsPerFrame",
            "maxRetainedRequests",
            "maxJournalBytes",
            "clientRuntimeTimeoutMs",
            "maxCordisNodes",
            "maxDisconnectedCordisTrees",
            "maxClientSourceBytes",
        ],
        "Worker config",
    )?;
    if string_field(record, "host")? != "127.0.0.1" {
        return Err("inspector protocol: Worker host must be 127.0.0.1".to_owned());
    }
    let target_id = string_field(record, "targetId")?;
    if target_id.is_empty() {
        return Err("inspector protocol: Worker targetId must be a non-empty string".to_owned());
    }
    let client_token = string_field(record, "clientToken")?;
    if client_token.is_empty() {
        return Err("inspector protocol: Worker clientToken must be a non-empty string".to_owned());
    }
    let origins_value = record
        .get("clientOrigins")
        .and_then(Value::as_array)
        .ok_or_else(|| "inspector protocol: Worker clientOrigins must be strings".to_owned())?;
    let mut client_origins = Vec::with_capacity(origins_value.len());
    for origin in origins_value {
        client_origins.push(
            origin
                .as_str()
                .ok_or_else(|| {
                    "inspector protocol: Worker clientOrigins must be strings".to_owned()
                })?
                .to_owned(),
        );
    }
    let start_port = natural_zero(record.get("startPort"), "startPort")?;
    if start_port > 65_535 {
        return Err("inspector protocol: Worker startPort must not exceed 65535".to_owned());
    }
    Ok(InspectorWorkerConfig {
        host: "127.0.0.1".to_owned(),
        start_port,
        target_id: target_id.to_owned(),
        client_token: client_token.to_owned(),
        client_origins,
        max_source_frame_bytes: positive(record.get("maxSourceFrameBytes"), "maxSourceFrameBytes")?,
        max_source_records_per_frame: positive(
            record.get("maxSourceRecordsPerFrame"),
            "maxSourceRecordsPerFrame",
        )?,
        max_retained_requests: positive(record.get("maxRetainedRequests"), "maxRetainedRequests")?,
        max_journal_bytes: positive(record.get("maxJournalBytes"), "maxJournalBytes")?,
        client_runtime_timeout_ms: positive(
            record.get("clientRuntimeTimeoutMs"),
            "clientRuntimeTimeoutMs",
        )?,
        max_client_source_bytes: positive(
            record.get("maxClientSourceBytes"),
            "maxClientSourceBytes",
        )?,
        max_cordis_nodes: positive(record.get("maxCordisNodes"), "maxCordisNodes")?,
        max_disconnected_cordis_trees: natural_zero(
            record.get("maxDisconnectedCordisTrees"),
            "maxDisconnectedCordisTrees",
        )?,
    })
}

/// Decode one Host-to-Worker lifecycle command.
pub fn parse_inspector_host_control(value: &Value) -> ProtocolResult<InspectorHostControl> {
    let record = exact_object(value, &["type"], "Host control message")?;
    if string_field(record, "type")? != "shutdown" {
        return Err("inspector protocol: unknown Host control message".to_owned());
    }
    Ok(InspectorHostControl::Shutdown)
}

/// Decode one Worker-to-Host lifecycle event.
pub fn parse_inspector_worker_control(value: &Value) -> ProtocolResult<InspectorWorkerControl> {
    let object = value
        .as_object()
        .ok_or_else(|| "inspector protocol: Worker control message must have a type".to_owned())?;
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: Worker control message must have a type".to_owned())?;
    match kind {
        "ready" => {
            exact_keys(
                object,
                &["type", "host", "port", "targetId"],
                "Worker ready message",
            )?;
            let host = string_field(object, "host")?;
            let target_id = string_field(object, "targetId")?;
            Ok(InspectorWorkerControl::Ready {
                host: host.to_owned(),
                port: natural_zero(object.get("port"), "port")?,
                target_id: target_id.to_owned(),
            })
        }
        "failure" => {
            exact_keys(object, &["type", "message"], "Worker failure message")?;
            Ok(InspectorWorkerControl::Failure {
                message: string_field(object, "message")?.to_owned(),
            })
        }
        "stopped" => {
            exact_keys(object, &["type"], "Worker stopped message")?;
            Ok(InspectorWorkerControl::Stopped)
        }
        _ => Err("inspector protocol: unknown Worker control message".to_owned()),
    }
}

/// Decode bootstrap data injected into the browser global.
pub fn parse_inspector_client_bootstrap(value: &Value) -> ProtocolResult<InspectorClientBootstrap> {
    let record = exact_object(
        value,
        &[
            "endpoint",
            "protocol",
            "maxQueuedRecords",
            "maxQueuedBytes",
            "maxRecordsPerFrame",
            "maxFrameBytes",
            "reconnectBaseMs",
            "reconnectMaxMs",
            "queryTimeoutMs",
            "maxRuntimeObjectsPerSession",
            "maxRuntimePropertiesPerResult",
            "maxCordisNodes",
            "maxClientSourceBytes",
        ],
        "Client bootstrap",
    )?;
    let endpoint = string_field(record, "endpoint")?;
    validate_loopback_websocket_endpoint(endpoint)?;
    let protocol = string_field(record, "protocol")?;
    if protocol.is_empty() || protocol.len() > 256 {
        return Err(
            "inspector protocol: Client bootstrap protocol must contain 1 to 256 characters"
                .to_owned(),
        );
    }
    let bootstrap = InspectorClientBootstrap {
        endpoint: endpoint.to_owned(),
        protocol: protocol.to_owned(),
        max_queued_records: positive(record.get("maxQueuedRecords"), "maxQueuedRecords")?,
        max_queued_bytes: positive(record.get("maxQueuedBytes"), "maxQueuedBytes")?,
        max_records_per_frame: positive(record.get("maxRecordsPerFrame"), "maxRecordsPerFrame")?,
        max_frame_bytes: positive(record.get("maxFrameBytes"), "maxFrameBytes")?,
        reconnect_base_ms: positive(record.get("reconnectBaseMs"), "reconnectBaseMs")?,
        reconnect_max_ms: positive(record.get("reconnectMaxMs"), "reconnectMaxMs")?,
        query_timeout_ms: positive(record.get("queryTimeoutMs"), "queryTimeoutMs")?,
        max_runtime_objects_per_session: positive(
            record.get("maxRuntimeObjectsPerSession"),
            "maxRuntimeObjectsPerSession",
        )?,
        max_runtime_properties_per_result: positive(
            record.get("maxRuntimePropertiesPerResult"),
            "maxRuntimePropertiesPerResult",
        )?,
        max_client_source_bytes: positive(
            record.get("maxClientSourceBytes"),
            "maxClientSourceBytes",
        )?,
        max_cordis_nodes: positive(record.get("maxCordisNodes"), "maxCordisNodes")?,
    };
    if bootstrap.reconnect_max_ms < bootstrap.reconnect_base_ms {
        return Err(
            "inspector protocol: reconnectMaxMs must be at least reconnectBaseMs".to_owned(),
        );
    }
    Ok(bootstrap)
}

fn validate_loopback_websocket_endpoint(endpoint: &str) -> ProtocolResult<()> {
    if !endpoint.starts_with("ws://127.0.0.1") {
        return Err(
            "inspector protocol: Client bootstrap endpoint must use ws on 127.0.0.1".to_owned(),
        );
    }
    let rest = &endpoint["ws://127.0.0.1".len()..];
    if rest.is_empty() || rest.starts_with(':') || rest.starts_with('/') || rest.starts_with('?') {
        return Ok(());
    }
    Err("inspector protocol: Client bootstrap endpoint must be an absolute URL".to_owned())
}

fn positive(value: Option<&Value>, label: &str) -> ProtocolResult<u64> {
    let number = natural_value(value, label)?;
    if number == 0 {
        return Err(format!(
            "inspector protocol: {label} must be a positive safe integer"
        ));
    }
    Ok(number)
}

fn natural_zero(value: Option<&Value>, label: &str) -> ProtocolResult<u64> {
    natural_value(value, label)
}
