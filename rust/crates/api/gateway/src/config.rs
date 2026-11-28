//! Gateway transport configuration (`api/gateway` plugin `config`).

use serde::Deserialize;
use serde_json::Value;

/// Largest timer delay Node accepts.
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;
pub const DEFAULT_WEBSOCKET_HEARTBEAT_INTERVAL_MS: u64 = 2_000;
pub const DEFAULT_STREAM_INBOX_BYTES: u64 = 262_144;
pub const DEFAULT_STREAM_OUTBOX_BYTES: u64 = 1_048_576;

/// Per-message compression for the Remote stream WebSocket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebsocketCompression {
    None,
    Deflate,
}

/// Resolved Gateway configuration; every field has its documented default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayConfig {
    /// WebSocket Ping interval, 1 through [`MAX_TIMER_DELAY_MS`].
    pub websocket_heartbeat_interval_ms: u64,
    /// Buffered uplink frame bytes one logical stream may hold.
    pub stream_inbox_bytes: u64,
    /// Queued downlink bytes one connection may hold before sources pause.
    pub stream_outbox_bytes: u64,
    pub websocket_compression: WebsocketCompression,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            websocket_heartbeat_interval_ms: DEFAULT_WEBSOCKET_HEARTBEAT_INTERVAL_MS,
            stream_inbox_bytes: DEFAULT_STREAM_INBOX_BYTES,
            stream_outbox_bytes: DEFAULT_STREAM_OUTBOX_BYTES,
            websocket_compression: WebsocketCompression::Deflate,
        }
    }
}

/// A configuration field that failed validation.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("api gateway config: {field}: {reason}")]
pub struct ConfigError {
    pub field: &'static str,
    pub reason: String,
}

impl GatewayConfig {
    /// Validate a cordis.yml `config` object; unknown keys are ignored as the zod schema strips them.
    pub fn resolve(value: Option<&Value>) -> Result<Self, ConfigError> {
        let mut config = Self::default();
        let Some(value) = value else {
            return Ok(config);
        };
        let fields = value.as_object().ok_or(ConfigError {
            field: "config",
            reason: "expected object".to_owned(),
        })?;
        if let Some(value) = fields.get("websocketHeartbeatIntervalMs") {
            config.websocket_heartbeat_interval_ms =
                integer("websocketHeartbeatIntervalMs", value, MAX_TIMER_DELAY_MS)?;
        }
        if let Some(value) = fields.get("streamInboxBytes") {
            config.stream_inbox_bytes = integer("streamInboxBytes", value, u64::MAX)?;
        }
        if let Some(value) = fields.get("streamOutboxBytes") {
            config.stream_outbox_bytes = integer("streamOutboxBytes", value, u64::MAX)?;
        }
        if let Some(value) = fields.get("websocketCompression") {
            config.websocket_compression =
                WebsocketCompression::deserialize(value).map_err(|_| ConfigError {
                    field: "websocketCompression",
                    reason: "expected 'none' or 'deflate'".to_owned(),
                })?;
        }
        Ok(config)
    }
}

fn integer(field: &'static str, value: &Value, max: u64) -> Result<u64, ConfigError> {
    let number = value
        .as_f64()
        .filter(|n| n.fract() == 0.0 && *n >= 1.0 && *n <= max as f64);
    match (value.as_u64(), number) {
        (Some(n), _) if (1..=max).contains(&n) => Ok(n),
        (None, Some(n)) => Ok(n as u64),
        _ => Err(ConfigError {
            field,
            reason: format!("expected an integer from 1 through {max}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_and_bounds() {
        assert_eq!(
            GatewayConfig::resolve(None).unwrap(),
            GatewayConfig::default()
        );
        let config = GatewayConfig::resolve(Some(
            &json!({"streamInboxBytes": 10, "websocketCompression": "none", "x": 1}),
        ))
        .unwrap();
        assert_eq!(config.stream_inbox_bytes, 10);
        assert_eq!(config.websocket_compression, WebsocketCompression::None);
        assert!(
            GatewayConfig::resolve(Some(
                &json!({"websocketHeartbeatIntervalMs": 2_147_483_648u64})
            ))
            .is_err()
        );
        assert!(GatewayConfig::resolve(Some(&json!({"streamOutboxBytes": 1.5}))).is_err());
        assert!(GatewayConfig::resolve(Some(&json!({"streamOutboxBytes": 0}))).is_err());
    }
}
