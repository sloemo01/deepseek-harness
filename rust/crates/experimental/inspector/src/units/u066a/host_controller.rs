//! Host controller option resolution and validation.

use super::bridge::max_state_payload_bytes;

pub const DEFAULT_MAX_REQUEST_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_RESPONSE_BODY_BYTES: usize = 32 * 1024 * 1024;
pub const DEFAULT_MAX_BODY_CHUNK_BYTES: usize = 48 * 1024;
pub const DEFAULT_MAX_JOURNAL_BYTES: usize = 256 * 1024 * 1024;
pub const DEFAULT_MAX_RETAINED_REQUESTS: usize = 2_000;
pub const DEFAULT_MAX_SOURCE_FRAME_BYTES: usize = 128 * 1024;
pub const DEFAULT_MAX_SOURCE_RECORDS_PER_FRAME: usize = 128;
pub const DEFAULT_MAX_QUEUED_RECORDS: usize = 2_048;
pub const DEFAULT_MAX_QUEUED_BYTES: usize = 16 * 1024 * 1024;
pub const DEFAULT_STARTUP_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_STOP_TIMEOUT_MS: u64 = 5_000;
pub const DEFAULT_CLIENT_RECONNECT_BASE_MS: u64 = 250;
pub const DEFAULT_CLIENT_RECONNECT_MAX_MS: u64 = 5_000;
pub const DEFAULT_CLIENT_RUNTIME_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_QUERY_TIMEOUT_MS: u64 = 10_000;
pub const DEFAULT_MAX_CLIENT_RUNTIME_OBJECTS: usize = 10_000;
pub const DEFAULT_MAX_CLIENT_RUNTIME_PROPERTIES: usize = 2_000;
pub const DEFAULT_MAX_CLIENT_SOURCE_BYTES: usize = 8 * 1024 * 1024;
pub const DEFAULT_MAX_CORDIS_NODES: usize = 2_048;
pub const DEFAULT_MAX_DISCONNECTED_CORDIS_TREES: usize = 8;

/// User-facing Host options; every memory and lifecycle bound is configurable.
/// `None` selects the TypeScript default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InspectorOptions {
    pub port: Option<usize>,
    pub client_origins: Option<Vec<String>>,
    pub capture_fetch: Option<bool>,
    pub max_request_body_bytes: Option<usize>,
    pub max_response_body_bytes: Option<usize>,
    pub max_body_chunk_bytes: Option<usize>,
    pub max_journal_bytes: Option<usize>,
    pub max_retained_requests: Option<usize>,
    pub max_source_frame_bytes: Option<usize>,
    pub max_source_records_per_frame: Option<usize>,
    pub max_queued_records: Option<usize>,
    pub max_queued_bytes: Option<usize>,
    pub startup_timeout_ms: Option<u64>,
    pub stop_timeout_ms: Option<u64>,
    pub client_reconnect_base_ms: Option<u64>,
    pub client_reconnect_max_ms: Option<u64>,
    pub client_runtime_timeout_ms: Option<u64>,
    pub query_timeout_ms: Option<u64>,
    pub max_client_runtime_objects: Option<usize>,
    pub max_client_runtime_properties: Option<usize>,
    pub max_client_source_bytes: Option<usize>,
    pub max_cordis_nodes: Option<usize>,
    pub max_disconnected_cordis_trees: Option<usize>,
}

/// Fully resolved options used by one running Inspector.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorSpec {
    pub host: String,
    pub port: usize,
    pub client_origins: Vec<String>,
    pub capture_fetch: bool,
    pub max_request_body_bytes: usize,
    pub max_response_body_bytes: usize,
    pub max_body_chunk_bytes: usize,
    pub max_journal_bytes: usize,
    pub max_retained_requests: usize,
    pub max_source_frame_bytes: usize,
    pub max_source_records_per_frame: usize,
    pub max_queued_records: usize,
    pub max_queued_bytes: usize,
    pub startup_timeout_ms: u64,
    pub stop_timeout_ms: u64,
    pub client_reconnect_base_ms: u64,
    pub client_reconnect_max_ms: u64,
    pub client_runtime_timeout_ms: u64,
    pub query_timeout_ms: u64,
    pub max_client_runtime_objects: usize,
    pub max_client_runtime_properties: usize,
    pub max_client_source_bytes: usize,
    pub max_cordis_nodes: usize,
    pub max_disconnected_cordis_trees: usize,
}

/// Resolve and validate all deployment-varying Inspector choices.
pub fn resolve_inspector_options(options: InspectorOptions) -> Result<InspectorSpec, String> {
    let spec = InspectorSpec {
        host: "127.0.0.1".to_owned(),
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
        startup_timeout_ms: natural_u64(
            options
                .startup_timeout_ms
                .unwrap_or(DEFAULT_STARTUP_TIMEOUT_MS),
            "startupTimeoutMs",
        )?,
        stop_timeout_ms: natural_u64(
            options.stop_timeout_ms.unwrap_or(DEFAULT_STOP_TIMEOUT_MS),
            "stopTimeoutMs",
        )?,
        client_reconnect_base_ms: natural_u64(
            options
                .client_reconnect_base_ms
                .unwrap_or(DEFAULT_CLIENT_RECONNECT_BASE_MS),
            "clientReconnectBaseMs",
        )?,
        client_reconnect_max_ms: natural_u64(
            options
                .client_reconnect_max_ms
                .unwrap_or(DEFAULT_CLIENT_RECONNECT_MAX_MS),
            "clientReconnectMaxMs",
        )?,
        client_runtime_timeout_ms: natural_u64(
            options
                .client_runtime_timeout_ms
                .unwrap_or(DEFAULT_CLIENT_RUNTIME_TIMEOUT_MS),
            "clientRuntimeTimeoutMs",
        )?,
        query_timeout_ms: natural_u64(
            options.query_timeout_ms.unwrap_or(DEFAULT_QUERY_TIMEOUT_MS),
            "queryTimeoutMs",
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
    if spec.port > 65_535 {
        return Err("inspector: port must not exceed 65535".to_owned());
    }
    let largest_encoded_chunk = spec.max_body_chunk_bytes.div_ceil(3) * 4 + 4_096;
    if largest_encoded_chunk > spec.max_source_frame_bytes {
        return Err("inspector: maxSourceFrameBytes cannot carry one base64 body chunk".to_owned());
    }
    if max_state_payload_bytes(spec.max_source_frame_bytes) == 0 {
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
        let canonical = url::Url::parse(origin)
            .ok()
            .map(|url| url.origin().ascii_serialization());
        if canonical.as_deref() != Some(origin.as_str()) {
            return Err(format!(
                "inspector: client origin must be canonical: {origin}"
            ));
        }
    }
    Ok(spec)
}

fn natural(value: usize, name: &str, zero: bool) -> Result<usize, String> {
    if !zero && value < 1 {
        return Err(format!(
            "inspector: {name} must be {} safe integer",
            if zero { "a non-negative" } else { "a positive" }
        ));
    }
    Ok(value)
}

fn natural_u64(value: u64, name: &str) -> Result<u64, String> {
    if value < 1 {
        return Err(format!("inspector: {name} must be a positive safe integer"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_worker_budgets() {
        let spec = resolve_inspector_options(InspectorOptions::default()).unwrap();
        assert_eq!(spec.port, 0);
        assert!(spec.capture_fetch);
        assert_eq!(spec.max_source_frame_bytes, 128 * 1024);
        assert_eq!(spec.max_disconnected_cordis_trees, 8);
    }

    #[test]
    fn validates_chunk_carriage_and_origin_canonicalization() {
        let error = resolve_inspector_options(InspectorOptions {
            max_source_frame_bytes: Some(5_121),
            max_body_chunk_bytes: Some(1_024),
            ..InspectorOptions::default()
        })
        .unwrap_err();
        assert_eq!(
            error,
            "inspector: maxSourceFrameBytes cannot carry one base64 body chunk"
        );
        let error = resolve_inspector_options(InspectorOptions {
            client_origins: Some(vec!["https://example.test/path".to_owned()]),
            ..InspectorOptions::default()
        })
        .unwrap_err();
        assert_eq!(
            error,
            "inspector: client origin must be canonical: https://example.test/path"
        );
    }
}
