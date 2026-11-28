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
    /// Durable surface operation marker (`append` or replacement). Persisted
    /// as a top-level event field beside `type`/`data`; central Definitions
    /// classify append-surface events exactly as the oracle
    /// `isAppendSurfaceEvent` does.
    pub surface_op: Option<String>,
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
            surface_op: None,
        }
    }

    /// Attach the persisted surface-operation marker.
    pub fn with_surface_op(mut self, surface_op: Option<String>) -> Self {
        self.surface_op = surface_op;
        self
    }

    /// Oracle `isAppendSurfaceEvent` for the `tool/result` family: the event
    /// carries the append marker, meaning it entered the model-visible
    /// surface at its own log position and is durable transcript material.
    pub fn is_append_surface(&self) -> bool {
        self.surface_op.as_deref() == Some("append")
    }
}
