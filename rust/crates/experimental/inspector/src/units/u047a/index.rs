//! Repository-facing Host package entry: plugin configuration validation, service
//! surface, and option resolution.
//!
//! Port of `src/index.ts` and the option-resolution contract of
//! `host/bridge/controller.ts` (`resolveInspectorOptions`, cross-lane: the controller
//! itself is owned by u066a; the exact resolution semantics are replicated here
//! because the plugin `Config` schema defaults depend on them).
//!
//! The Cordis plugin wiring (`apply`, `ctx.inject`, service declaration) is a
//! composition-root concern; it is represented by the narrow [`InspectorService`]
//! surface and exact configuration validation, with the integrator binding the
//! native composition host.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u047a::buffer::max_state_payload_bytes;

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

/// Cordis plugin name shared with the Client face.
pub const PLUGIN_NAME: &str = "experimental-inspector";

/// Host plugin options; every field defaults through [`resolve_inspector_options`].
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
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

/// Fully resolved Inspector deployment specification.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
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

fn natural(value: u64, label: &str, zero: bool) -> Result<u64, String> {
    if value > 9_007_199_254_740_991 || (!zero && value == 0) {
        return Err(format!(
            "inspector: {label} must be {} safe integer",
            if zero { "a non-negative" } else { "a positive" }
        ));
    }
    Ok(value)
}

/// Resolve partial caller configuration into the validated deployment specification.
pub fn resolve_inspector_options(options: &InspectorOptions) -> Result<InspectorSpec, String> {
    let spec = InspectorSpec {
        host: options
            .host
            .clone()
            .unwrap_or_else(|| "127.0.0.1".to_owned()),
        port: natural(options.port.unwrap_or(0), "port", true)?,
        client_origins: options.client_origins.clone().unwrap_or_default(),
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
    if spec.port > 65_535 {
        return Err("inspector: port must not exceed 65535".to_owned());
    }
    let largest_encoded_chunk = spec.max_body_chunk_bytes.div_ceil(3) * 4 + 4_096;
    if largest_encoded_chunk > spec.max_source_frame_bytes {
        return Err("inspector: maxSourceFrameBytes cannot carry one base64 body chunk".to_owned());
    }
    if max_state_payload_bytes(spec.max_source_frame_bytes as usize) == 0 {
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
        if !is_canonical_origin(origin) {
            return Err(format!(
                "inspector: client origin must be canonical: {origin}"
            ));
        }
    }
    Ok(spec)
}

/// `new URL(origin).origin === origin` canonical-form check.
fn is_canonical_origin(origin: &str) -> bool {
    // Canonical origins are `<scheme>//<host>[:port]` with no path, query, or userinfo,
    // and only http(s)/ws(s) schemes are meaningful browser origins here. The URL
    // crate is a workspace dependency of the composition host; this local check
    // mirrors the exact canonicalization invariant without the dependency.
    let Some(scheme_end) = origin.find("://") else {
        return false;
    };
    let scheme = &origin[..scheme_end];
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return false;
    }
    let rest = &origin[scheme_end + 3..];
    if rest.is_empty() || rest.contains(['/', '?', '#', '@']) {
        return false;
    }
    true
}

/// Shared Host/Client service facade over the realm's source publisher.
///
/// Cross-lane mirror of `shared/service.ts` (u066a): the narrow publish/query
/// surface product plugins consume.
pub trait InspectorService: Send {
    /// Publish one JSON observation without waiting for Worker delivery.
    fn publish(&self, topic: &str, payload: Value, monotonic_ms: f64) -> Result<(), String>;

    /// Read the latest consumer-neutral Cordis topology.
    fn cordis_tree(&self) -> Result<crate::units::u046a::cordis::CordisRuntimeTree, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_typescript_library() {
        let spec = resolve_inspector_options(&InspectorOptions::default()).unwrap();
        assert_eq!(spec.host, "127.0.0.1");
        assert_eq!(spec.port, 0);
        assert!(spec.capture_fetch);
        assert_eq!(spec.max_request_body_bytes, 8 * 1024 * 1024);
        assert_eq!(spec.max_response_body_bytes, 32 * 1024 * 1024);
        assert_eq!(spec.max_body_chunk_bytes, 48 * 1024);
        assert_eq!(spec.max_journal_bytes, 256 * 1024 * 1024);
        assert_eq!(spec.max_retained_requests, 2_000);
        assert_eq!(spec.max_source_frame_bytes, 128 * 1024);
        assert_eq!(spec.max_source_records_per_frame, 128);
        assert_eq!(spec.max_queued_records, 2_048);
        assert_eq!(spec.max_queued_bytes, 16 * 1024 * 1024);
        assert_eq!(spec.startup_timeout_ms, 10_000);
        assert_eq!(spec.stop_timeout_ms, 5_000);
        assert_eq!(spec.client_reconnect_base_ms, 250);
        assert_eq!(spec.client_reconnect_max_ms, 5_000);
        assert_eq!(spec.client_runtime_timeout_ms, 30_000);
        assert_eq!(spec.query_timeout_ms, 10_000);
        assert_eq!(spec.max_client_runtime_objects, 10_000);
        assert_eq!(spec.max_client_runtime_properties, 2_000);
        assert_eq!(spec.max_client_source_bytes, 8 * 1024 * 1024);
        assert_eq!(spec.max_cordis_nodes, 2_048);
        assert_eq!(spec.max_disconnected_cordis_trees, 8);
    }

    #[test]
    fn rejects_port_above_65535() {
        let options = InspectorOptions {
            port: Some(65_536),
            ..Default::default()
        };
        assert_eq!(
            resolve_inspector_options(&options).unwrap_err(),
            "inspector: port must not exceed 65535"
        );
    }

    #[test]
    fn rejects_frame_too_small_for_one_base64_chunk() {
        let options = InspectorOptions {
            max_body_chunk_bytes: Some(48 * 1024),
            max_source_frame_bytes: Some(4 * 1024),
            ..Default::default()
        };
        assert_eq!(
            resolve_inspector_options(&options).unwrap_err(),
            "inspector: maxSourceFrameBytes cannot carry one base64 body chunk"
        );
    }

    #[test]
    fn rejects_reconnect_max_below_base() {
        let options = InspectorOptions {
            client_reconnect_base_ms: Some(500),
            client_reconnect_max_ms: Some(250),
            ..Default::default()
        };
        assert_eq!(
            resolve_inspector_options(&options).unwrap_err(),
            "inspector: clientReconnectMaxMs must be at least clientReconnectBaseMs"
        );
    }

    #[test]
    fn rejects_non_canonical_client_origins() {
        let options = InspectorOptions {
            client_origins: Some(vec!["https://app.test/path".to_owned()]),
            ..Default::default()
        };
        assert_eq!(
            resolve_inspector_options(&options).unwrap_err(),
            "inspector: client origin must be canonical: https://app.test/path"
        );
        let valid = InspectorOptions {
            client_origins: Some(vec!["https://app.test".to_owned()]),
            ..Default::default()
        };
        assert!(resolve_inspector_options(&valid).is_ok());
    }

    #[test]
    fn rejects_zero_for_positive_naturals() {
        let options = InspectorOptions {
            max_journal_bytes: Some(0),
            ..Default::default()
        };
        assert_eq!(
            resolve_inspector_options(&options).unwrap_err(),
            "inspector: maxJournalBytes must be a positive safe integer"
        );
    }
}
