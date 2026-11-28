//! Session event input envelope consumed by the central definition engine.
//!
//! Mirrors the fields of the TypeScript `SessionEventLike` the lane's
//! Conversation Node Definitions read: the event type discriminator, the
//! contiguous durable sequence number, the event time, and the JSON payload.
//! Transient (process-local, non-durable) events participate in matching but
//! are retired independently; the central engine currently accepts durable
//! events and records the distinction for the settlement seam.

use dsh_prelude::serde_json::Value;

/// One durable or transient Session event in the loaded window.
#[derive(Clone, Debug, PartialEq)]
pub struct CentralEvent {
    /// Session event type discriminator, for example `tool-workflow/run-start`.
    pub type_name: String,
    /// Contiguous event sequence number inside the Session log.
    pub seq: u64,
    /// Wall-clock event time in milliseconds, as persisted.
    pub time: i64,
    /// Event payload exactly as persisted.
    pub data: Value,
    /// Whether the event is process-local transient rather than durable.
    pub transient: bool,
}

impl CentralEvent {
    /// Construct one durable event input.
    pub fn durable(
        type_name: impl Into<String>,
        seq: u64,
        time: i64,
        data: Value,
    ) -> Self {
        Self {
            type_name: type_name.into(),
            seq,
            time,
            data,
            transient: false,
        }
    }
}
