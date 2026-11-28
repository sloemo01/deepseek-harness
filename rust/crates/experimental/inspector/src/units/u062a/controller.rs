//! Host controller vocabulary and lifecycle orchestration for the Inspector Worker.
//!
//! Option resolution and endpoint construction are byte-for-byte behavior ports of the oracle.
//! Worker creation is represented by narrow native traits because the Rust Worker server belongs
//! to sibling migration units; `start_inspector_with_runtime` performs the complete lifecycle once
//! those integrations are supplied.

use std::fmt;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::uuid::Uuid;

use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION;
use crate::units::u046b::control::{InspectorClientBootstrap, InspectorWorkerConfig};

pub const DEFAULT_MAX_REQUEST_BODY_BYTES: u64 = 8 * 1024 * 1024;
pub const DEFAULT_MAX_RESPONSE_BODY_BYTES: u64 = 32 * 1024 * 1024;
pub const DEFAULT_MAX_BODY_CHUNK_BYTES: u64 = 48 * 1024;
pub const DEFAULT_MAX_JOURNAL_BYTES: u64 = 256 * 1024 * 1024;
pub const DEFAULT_MAX_RETAINED_REQUESTS: u64 = 2_000;
pub const DEFAULT_MAX_SOURCE_FRAME_BYTES: u64 = 128 * 1024;
pub const DEFAULT_MAX_SOURCE_RECORDS_PER_FRAME: u64 = 128;
pub const DEFAULT_MAX_QUEUED_RECORDS: u64 = 2_048;
pub const DEFAULT_MAX_QUEUED_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_STARTUP_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_STOP_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_CLIENT_RECONNECT_BASE_MS: u64 = 250;
pub const DEFAULT_CLIENT_RECONNECT_MAX_MS: u64 = 5_000;
pub const DEFAULT_CLIENT_RUNTIME_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_QUERY_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_MAX_CLIENT_RUNTIME_OBJECTS: u64 = 10_000;
pub const DEFAULT_MAX_CLIENT_RUNTIME_PROPERTIES: u64 = 2_000;
pub const DEFAULT_MAX_CLIENT_SOURCE_BYTES: u64 = 8 * 1024 * 1024;
pub const DEFAULT_MAX_CORDIS_NODES: u64 = 2_048;
pub const DEFAULT_MAX_DISCONNECTED_CORDIS_TREES: u64 = 8;

const SOURCE_FRAME_OVERHEAD_BYTES: u64 = 4_096;
const STATE_RECORD_OVERHEAD_BYTES: u64 = 1_024;

/// User-facing Host options; every memory and lifecycle bound is configurable.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct InspectorOptions {
    pub host: Option<String>,
    pub port: Option<u64>,
    pub client_origins: Option<Vec<String>>,
    pub capture_fetch: Option<bool>,
    pub max_request_body_bytes: Option<u64>,
    pub max_response_body_bytes: Option<u64>,
    pub max_body_chunk_bytes: Option<u64>,
    pub max_journal_bytes: Option<u64>,
    pub max_retained_requests: Option<u64>,
    pub max_source_frame_bytes: Option<u64>,
    pub max_source_records_per_frame: Option<u64>,
    pub max_queued_records: Option<u64>,
    pub max_queued_bytes: Option<u64>,
    pub startup_timeout_ms: Option<u64>,
    pub stop_timeout_ms: Option<u64>,
    pub client_reconnect_base_ms: Option<u64>,
    pub client_reconnect_max_ms: Option<u64>,
    pub client_runtime_timeout_ms: Option<u64>,
    pub query_timeout_ms: Option<u64>,
    pub max_client_runtime_objects: Option<u64>,
    pub max_client_runtime_properties: Option<u64>,
    pub max_client_source_bytes: Option<u64>,
    pub max_cordis_nodes: Option<u64>,
    pub max_disconnected_cordis_trees: Option<u64>,
}

/// Fully resolved options used by one running Inspector.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorSpec {
    pub host: String,
    pub port: u64,
    pub client_origins: Vec<String>,
    pub capture_fetch: bool,
    pub max_request_body_bytes: u64,
    pub max_response_body_bytes: u64,
    pub max_body_chunk_bytes: u64,
    pub max_journal_bytes: u64,
    pub max_retained_requests: u64,
    pub max_source_frame_bytes: u64,
    pub max_source_records_per_frame: u64,
    pub max_queued_records: u64,
    pub max_queued_bytes: u64,
    pub startup_timeout_ms: u64,
    pub stop_timeout_ms: u64,
    pub client_reconnect_base_ms: u64,
    pub client_reconnect_max_ms: u64,
    pub client_runtime_timeout_ms: u64,
    pub query_timeout_ms: u64,
    pub max_client_runtime_objects: u64,
    pub max_client_runtime_properties: u64,
    pub max_client_source_bytes: u64,
    pub max_cordis_nodes: u64,
    pub max_disconnected_cordis_trees: u64,
}

/// Addresses and browser bootstrap of one bound Worker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorEndpoint {
    pub http_url: String,
    pub web_socket_debugger_url: String,
    pub devtools_frontend_url: String,
    pub client: InspectorClientBootstrap,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorWorkerReady {
    pub host: String,
    pub port: u64,
    pub target_id: String,
}

/// Worker boot payload. The host-source carrier itself is integration-owned.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorWorkerBoot {
    pub config: InspectorWorkerConfig,
}

/// Error aggregation matching closeInspector's AggregateError contract.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorShutdownError {
    pub message: String,
    pub failures: Vec<String>,
}

impl fmt::Display for InspectorShutdownError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for InspectorShutdownError {}

/// Native Worker lifecycle surface required by the Host controller.
#[async_trait]
pub trait InspectorWorkerLifecycleControl: Send {
    async fn wait_for_ready(&mut self, timeout_ms: u64) -> Result<InspectorWorkerReady, String>;
    async fn stop(&mut self, timeout_ms: u64) -> Result<(), String>;
    async fn terminate(&mut self) -> Result<(), String>;
    fn mark_running(&mut self, on_unexpected_stop: Arc<dyn Fn(String) + Send + Sync>);
}

/// Host observation source lifecycle surface.
pub trait HostInspectorSourceControl: Send {
    fn close(&self) -> Result<(), String>;
}

/// Fetch capture lifecycle surface.
#[async_trait]
pub trait FetchObserverControl: Send {
    async fn stop(&self) -> Result<(), String>;
}

/// Integration bundle produced by the Worker/process owner after it binds its host-source carrier.
pub struct InspectorRuntimeParts {
    pub lifecycle: Box<dyn InspectorWorkerLifecycleControl>,
    pub source: Box<dyn HostInspectorSourceControl>,
    pub fetch_observer: Option<Box<dyn FetchObserverControl>>,
}

/// Factory owned by the integration layer. It receives exact worker boot configuration and the
/// resolved spec, then returns the Worker lifecycle plus its already-connected Host source.
pub trait InspectorRuntimeFactory: Send {
    fn spawn(
        &self,
        spec: &InspectorSpec,
        boot: InspectorWorkerBoot,
        client_protocol: String,
    ) -> Result<InspectorRuntimeParts, String>;
}

/// Running Host-side Inspector owner.
pub struct InspectorHandle {
    pub endpoint: InspectorEndpoint,
    pub source: Box<dyn HostInspectorSourceControl>,
    lifecycle: Option<Box<dyn InspectorWorkerLifecycleControl>>,
    fetch_observer: Option<Box<dyn FetchObserverControl>>,
    stop_timeout_ms: u64,
    closing: Arc<Mutex<Option<bool>>>,
}

impl InspectorHandle {
    /// Stop capture and wait for the Worker to release every socket and V8 session.
    /// Repeated calls share the same logical close operation; the first close owns the parts.
    pub async fn close(&mut self) -> Result<(), InspectorShutdownError> {
        {
            let mut closing = self.closing.lock().expect("Inspector close state poisoned");
            if closing.is_some() {
                return Ok(());
            }
            *closing = Some(true);
        }
        close_inspector_parts(
            self.lifecycle.take(),
            self.source.as_ref(),
            self.fetch_observer.take(),
            self.stop_timeout_ms,
        )
        .await
    }
}

/// Compute the payload budget of a source's single retained state topic.
pub fn max_state_payload_bytes(max_frame_bytes: u64) -> i64 {
    max_frame_bytes as i64 - SOURCE_FRAME_OVERHEAD_BYTES as i64 - STATE_RECORD_OVERHEAD_BYTES as i64
}

/// Resolve and validate all deployment-varying Inspector choices.
pub fn resolve_inspector_options(options: InspectorOptions) -> Result<InspectorSpec, String> {
    let spec = InspectorSpec {
        host: options.host.unwrap_or_else(|| "127.0.0.1".to_owned()),
        port: natural(options.port.unwrap_or(0), "port", true)?,
        client_origins: options.client_origins.unwrap_or_default(),
        capture_fetch: options.capture_fetch.unwrap_or(true),
        max_request_body_bytes: natural(
            options
                .max_request_body_bytes
                .unwrap_or(DEFAULT_MAX_REQUEST_BODY_BYTES),
            "maxRequestBodyBytes",
            false,
        )?,
        max_response_body_bytes: natural(
            options
                .max_response_body_bytes
                .unwrap_or(DEFAULT_MAX_RESPONSE_BODY_BYTES),
            "maxResponseBodyBytes",
            false,
        )?,
        max_body_chunk_bytes: natural(
            options
                .max_body_chunk_bytes
                .unwrap_or(DEFAULT_MAX_BODY_CHUNK_BYTES),
            "maxBodyChunkBytes",
            false,
        )?,
        max_journal_bytes: natural(
            options
                .max_journal_bytes
                .unwrap_or(DEFAULT_MAX_JOURNAL_BYTES),
            "maxJournalBytes",
            false,
        )?,
        max_retained_requests: natural(
            options
                .max_retained_requests
                .unwrap_or(DEFAULT_MAX_RETAINED_REQUESTS),
            "maxRetainedRequests",
            false,
        )?,
        max_source_frame_bytes: natural(
            options
                .max_source_frame_bytes
                .unwrap_or(DEFAULT_MAX_SOURCE_FRAME_BYTES),
            "maxSourceFrameBytes",
            false,
        )?,
        max_source_records_per_frame: natural(
            options
                .max_source_records_per_frame
                .unwrap_or(DEFAULT_MAX_SOURCE_RECORDS_PER_FRAME),
            "maxSourceRecordsPerFrame",
            false,
        )?,
        max_queued_records: natural(
            options
                .max_queued_records
                .unwrap_or(DEFAULT_MAX_QUEUED_RECORDS),
            "maxQueuedRecords",
            false,
        )?,
        max_queued_bytes: natural(
            options.max_queued_bytes.unwrap_or(DEFAULT_MAX_QUEUED_BYTES),
            "maxQueuedBytes",
            false,
        )?,
        startup_timeout_ms: natural(
            options
                .startup_timeout_ms
                .unwrap_or(DEFAULT_STARTUP_TIMEOUT_MS),
            "startupTimeoutMs",
            false,
        )?,
        stop_timeout_ms: natural(
            options.stop_timeout_ms.unwrap_or(DEFAULT_STOP_TIMEOUT_MS),
            "stopTimeoutMs",
            false,
        )?,
        client_reconnect_base_ms: natural(
            options
                .client_reconnect_base_ms
                .unwrap_or(DEFAULT_CLIENT_RECONNECT_BASE_MS),
            "clientReconnectBaseMs",
            false,
        )?,
        client_reconnect_max_ms: natural(
            options
                .client_reconnect_max_ms
                .unwrap_or(DEFAULT_CLIENT_RECONNECT_MAX_MS),
            "clientReconnectMaxMs",
            false,
        )?,
        client_runtime_timeout_ms: natural(
            options
                .client_runtime_timeout_ms
                .unwrap_or(DEFAULT_CLIENT_RUNTIME_TIMEOUT_MS),
            "clientRuntimeTimeoutMs",
            false,
        )?,
        query_timeout_ms: natural(
            options.query_timeout_ms.unwrap_or(DEFAULT_QUERY_TIMEOUT_MS),
            "queryTimeoutMs",
            false,
        )?,
        max_client_runtime_objects: natural(
            options
                .max_client_runtime_objects
                .unwrap_or(DEFAULT_MAX_CLIENT_RUNTIME_OBJECTS),
            "maxClientRuntimeObjects",
            false,
        )?,
        max_client_runtime_properties: natural(
            options
                .max_client_runtime_properties
                .unwrap_or(DEFAULT_MAX_CLIENT_RUNTIME_PROPERTIES),
            "maxClientRuntimeProperties",
            false,
        )?,
        max_client_source_bytes: natural(
            options
                .max_client_source_bytes
                .unwrap_or(DEFAULT_MAX_CLIENT_SOURCE_BYTES),
            "maxClientSourceBytes",
            false,
        )?,
        max_cordis_nodes: natural(
            options.max_cordis_nodes.unwrap_or(DEFAULT_MAX_CORDIS_NODES),
            "maxCordisNodes",
            false,
        )?,
        max_disconnected_cordis_trees: natural(
            options
                .max_disconnected_cordis_trees
                .unwrap_or(DEFAULT_MAX_DISCONNECTED_CORDIS_TREES),
            "maxDisconnectedCordisTrees",
            true,
        )?,
    };
    if spec.host != "127.0.0.1" {
        return Err("inspector: host must be 127.0.0.1".to_owned());
    }
    if spec.port > 65_535 {
        return Err("inspector: port must not exceed 65535".to_owned());
    }
    let largest_encoded_chunk = spec.max_body_chunk_bytes.div_ceil(3) * 4 + 4_096;
    if largest_encoded_chunk > spec.max_source_frame_bytes {
        return Err("inspector: maxSourceFrameBytes cannot carry one base64 body chunk".to_owned());
    }
    if max_state_payload_bytes(spec.max_source_frame_bytes) <= 0 {
        return Err(
            "inspector: maxSourceFrameBytes cannot carry a Cordis tree snapshot".to_owned(),
        );
    }
    if spec.client_reconnect_max_ms < spec.client_reconnect_base_ms {
        return Err(
            "inspector: clientReconnectMaxMs must be at least clientReconnectBaseMs".to_owned(),
        );
    }
    for origin in &spec.client_origins {
        let parsed = url::Url::parse(origin)
            .map_err(|_| format!("inspector: client origin must be canonical: {origin}"))?;
        let canonical = parsed.origin().ascii_serialization();
        if canonical != *origin {
            return Err(format!(
                "inspector: client origin must be canonical: {origin}"
            ));
        }
    }
    Ok(spec)
}

/// Build exact Worker configuration from one resolved spec.
pub fn inspector_worker_config(
    spec: &InspectorSpec,
    target_id: String,
    client_token: String,
) -> InspectorWorkerConfig {
    InspectorWorkerConfig {
        host: spec.host.clone(),
        start_port: spec.port,
        target_id,
        client_token,
        client_origins: spec.client_origins.clone(),
        max_source_frame_bytes: spec.max_source_frame_bytes,
        max_source_records_per_frame: spec.max_source_records_per_frame,
        max_retained_requests: spec.max_retained_requests,
        max_journal_bytes: spec.max_journal_bytes,
        client_runtime_timeout_ms: spec.client_runtime_timeout_ms,
        max_cordis_nodes: spec.max_cordis_nodes,
        max_disconnected_cordis_trees: spec.max_disconnected_cordis_trees,
        max_client_source_bytes: spec.max_client_source_bytes,
    }
}

/// Build the externally visible endpoint after the Worker reports ready.
pub fn inspector_endpoint(
    spec: &InspectorSpec,
    ready: &InspectorWorkerReady,
    client_protocol: String,
) -> InspectorEndpoint {
    let authority = format!("{}:{}", ready.host, ready.port);
    InspectorEndpoint {
        http_url: format!("http://{authority}/"),
        web_socket_debugger_url: format!("ws://{authority}/devtools/page/{}", ready.target_id),
        devtools_frontend_url: format!(
            "devtools://devtools/bundled/devtools_app.html?ws={authority}/devtools/page/{}&panel=elements&noJavaScriptCompletion=true",
            ready.target_id
        ),
        client: InspectorClientBootstrap {
            endpoint: format!("ws://{authority}/ingest"),
            protocol: client_protocol,
            max_queued_records: spec.max_queued_records,
            max_queued_bytes: spec.max_queued_bytes,
            max_records_per_frame: spec.max_source_records_per_frame,
            max_frame_bytes: spec.max_source_frame_bytes,
            reconnect_base_ms: spec.client_reconnect_base_ms,
            reconnect_max_ms: spec.client_reconnect_max_ms,
            query_timeout_ms: spec.query_timeout_ms,
            max_runtime_objects_per_session: spec.max_client_runtime_objects,
            max_runtime_properties_per_result: spec.max_client_runtime_properties,
            max_cordis_nodes: spec.max_cordis_nodes,
            max_client_source_bytes: spec.max_client_source_bytes,
        },
    }
}

/// Start the Worker through an integration-supplied native runtime factory.
pub async fn start_inspector_with_runtime(
    options: InspectorOptions,
    factory: &dyn InspectorRuntimeFactory,
) -> Result<InspectorHandle, String> {
    let spec = resolve_inspector_options(options)?;
    let client_protocol = format!(
        "dsh-inspector-v{}-{}",
        INSPECTOR_PROTOCOL_VERSION,
        random_base64url_32()
    );
    let target_id = Uuid::new_v4().to_string();
    let config = inspector_worker_config(&spec, target_id, client_protocol.clone());
    let boot = InspectorWorkerBoot { config };
    let mut parts = factory.spawn(&spec, boot, client_protocol.clone())?;
    let ready = match parts
        .lifecycle
        .wait_for_ready(spec.startup_timeout_ms)
        .await
    {
        Ok(ready) => ready,
        Err(error) => {
            let _ = parts.source.close();
            let _ = parts.lifecycle.terminate().await;
            return Err(error);
        }
    };
    let endpoint = inspector_endpoint(&spec, &ready, client_protocol);
    Ok(InspectorHandle {
        endpoint,
        source: parts.source,
        lifecycle: Some(parts.lifecycle),
        fetch_observer: parts.fetch_observer,
        stop_timeout_ms: spec.stop_timeout_ms,
        closing: Arc::new(Mutex::new(None)),
    })
}

/// Shutdown in oracle order and aggregate every failure.
pub async fn close_inspector_parts(
    lifecycle: Option<Box<dyn InspectorWorkerLifecycleControl>>,
    source: &dyn HostInspectorSourceControl,
    fetch_observer: Option<Box<dyn FetchObserverControl>>,
    timeout_ms: u64,
) -> Result<(), InspectorShutdownError> {
    let mut failures = Vec::new();
    if let Some(observer) = fetch_observer {
        if let Err(error) = observer.stop().await {
            failures.push(error);
        }
    }
    if let Err(error) = source.close() {
        failures.push(error);
    }
    if let Some(mut lifecycle) = lifecycle {
        if let Err(error) = lifecycle.stop(timeout_ms).await {
            failures.push(error);
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(InspectorShutdownError {
            message: "inspector: shutdown failed".to_owned(),
            failures,
        })
    }
}

fn natural(value: u64, name: &str, zero: bool) -> Result<u64, String> {
    if value > 9_007_199_254_740_991 || (!zero && value < 1) {
        return Err(format!(
            "inspector: {name} must be {} safe integer",
            if zero { "a non-negative" } else { "a positive" }
        ));
    }
    Ok(value)
}

/// Exact shape of Node's randomBytes(32).toString('base64url'): 32 random bytes,
/// unpadded base64url text.
pub fn random_base64url_32() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    base64url_no_pad(&bytes)
}

fn base64url_no_pad(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        output.push(ALPHABET[((value >> 18) & 63) as usize] as char);
        output.push(ALPHABET[((value >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            output.push(ALPHABET[((value >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            output.push(ALPHABET[(value & 63) as usize] as char);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_resolve() {
        let spec = resolve_inspector_options(InspectorOptions::default()).unwrap();
        assert_eq!(spec.host, "127.0.0.1");
        assert_eq!(spec.port, 0);
        assert!(spec.capture_fetch);
    }

    #[test]
    fn rejects_frame_without_state_budget() {
        let error = resolve_inspector_options(InspectorOptions {
            max_source_frame_bytes: Some(5_120),
            max_body_chunk_bytes: Some(1),
            ..InspectorOptions::default()
        })
        .unwrap_err();
        assert_eq!(
            error,
            "inspector: maxSourceFrameBytes cannot carry a Cordis tree snapshot"
        );
    }

    #[test]
    fn random_protocol_suffix_is_base64url() {
        let random = random_base64url_32();
        assert_eq!(random.len(), 43);
        assert!(
            random
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        );
    }
}
