//! Service-definition vocabulary ported from `packages/session/session-telemetry/src/index.ts`.
//!
//! The record shape intentionally preserves the TypeScript wire vocabulary:
//! camelCase envelope keys, `ledger`/`ops` channels, dynamic string-or-number
//! attributes, and a JSON payload body.  Session event payloads are already
//! constrained to JSON by the canonical session log, so `serde_json::Value` is
//! the lossless Rust representation of TypeScript's `unknown` here.

use dsh_core::{SessionId, SessionSeq, events::EventEnvelope};
use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{Number, Value},
};
use std::{collections::BTreeMap, sync::Arc};

/// Severity pre-mapped at capture time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionTelemetrySeverity {
    Info,
    Warn,
    Error,
}

/// One dynamic telemetry attribute value, matching TypeScript's `string | number`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SessionTelemetryAttributeValue {
    String(String),
    Number(Number),
}

impl From<&str> for SessionTelemetryAttributeValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<String> for SessionTelemetryAttributeValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<u64> for SessionTelemetryAttributeValue {
    fn from(value: u64) -> Self {
        Self::Number(Number::from(value))
    }
}

impl From<u32> for SessionTelemetryAttributeValue {
    fn from(value: u32) -> Self {
        Self::Number(Number::from(value))
    }
}

impl From<usize> for SessionTelemetryAttributeValue {
    fn from(value: usize) -> Self {
        Self::Number(Number::from(value as u64))
    }
}

/// Attribute map carried by every outbound record.
pub type SessionTelemetryAttributes = BTreeMap<String, SessionTelemetryAttributeValue>;

/// Canonical event envelope mirrored without its `data` member.
///
/// `surfaceOp` and `sourceEventSeqs` remain opaque JSON for the same reason as
/// in the session-format crate: telemetry mirrors rather than interprets those
/// extension-owned fields.  Their values are cloned, so a receiver can mutate
/// its copy without touching the canonical event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionTelemetrySourceEnvelope {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: SessionSeq,
    pub time: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Value>,
}

impl From<&EventEnvelope> for SessionTelemetrySourceEnvelope {
    fn from(event: &EventEnvelope) -> Self {
        Self {
            kind: event.kind.clone(),
            seq: event.seq,
            time: event.time,
            ignorable: event.ignorable,
            surface_op: event.surface_op.clone(),
            source_event_seqs: event.source_event_seqs.clone(),
        }
    }
}

/// Session identity and copied envelope for a ledger record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionTelemetrySourceEvent {
    pub session_id: SessionId,
    pub envelope: SessionTelemetrySourceEnvelope,
}

/// One logical record handed to a backend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionTelemetryRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event: Option<SessionTelemetrySourceEvent>,
    pub channel: SessionTelemetryChannel,
    /// Unix epoch milliseconds.
    pub time: i64,
    pub severity: SessionTelemetrySeverity,
    pub attributes: SessionTelemetryAttributes,
    pub body: Value,
}

/// Record instrumentation channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionTelemetryChannel {
    Ledger,
    Ops,
}

/// Backend result type.  The coordinator treats every error as contained
/// capture failure and reports only its display text, exactly as the
/// TypeScript implementation stringifies thrown values for its warning.
pub type SessionTelemetryResult<T = ()> = dsh_prelude::anyhow::Result<T>;

/// Minimum backend contract required by the coordinator.
///
/// `emit` and `flush` are synchronous, non-blocking handoff operations.  A
/// backend must enqueue rather than perform transport work on these calls.
#[async_trait]
pub trait SessionTelemetrySink: Send + Sync {
    /// Enqueue one logical record.  Ownership passes to the backend.
    fn emit(&self, record: SessionTelemetryRecord) -> SessionTelemetryResult;

    /// Optional fire-and-forget turn-end flush hint.
    fn flush(&self) -> SessionTelemetryResult {
        Ok(())
    }

    /// Drain queued records and reach backend quiescence.
    async fn shutdown(&self) -> SessionTelemetryResult;
}

/// Deployment-selected session-sharing mode, not confirmation of delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionTelemetrySharingStatus {
    Full,
    FeedbackOnly,
    Disabled,
}

/// Loadable backend contract: sink behavior plus the required sharing disclosure.
pub trait SessionTelemetryBackend: SessionTelemetrySink {
    fn sharing(&self) -> SessionTelemetrySharingStatus;
}

/// Type-erased service value registered under cordis' exact `sessionTelemetry` key.
///
/// Rust's service registry cannot downcast directly to a trait-object `Arc`,
/// so this newtype is the typed service cell.  Consumers should use
/// [`session_telemetry_backend`] rather than depending on the cell's shape.
pub struct SessionTelemetryBackendService {
    backend: Arc<dyn SessionTelemetryBackend>,
}

impl SessionTelemetryBackendService {
    pub fn new(backend: Arc<dyn SessionTelemetryBackend>) -> Self {
        Self { backend }
    }

    pub fn backend(&self) -> Arc<dyn SessionTelemetryBackend> {
        self.backend.clone()
    }
}

/// Publish the process' one telemetry backend under the exact TypeScript service key.
pub fn provide_session_telemetry_backend(
    ctx: &dsh_cordis::Context,
    backend: Arc<dyn SessionTelemetryBackend>,
) -> Result<(), dsh_cordis::ContextError> {
    ctx.provide(
        "sessionTelemetry",
        Arc::new(SessionTelemetryBackendService::new(backend)),
    )
}

/// Resolve the mounted backend service, or `None` when telemetry is not configured.
pub fn session_telemetry_backend(
    ctx: &dsh_cordis::Context,
) -> Option<Arc<dyn SessionTelemetryBackend>> {
    ctx.get::<SessionTelemetryBackendService>("sessionTelemetry")
        .map(|service| service.backend())
}

/// Build one attributes map from key/value pairs without losing static type information.
pub fn telemetry_attributes(
    entries: impl IntoIterator<Item = (impl Into<String>, SessionTelemetryAttributeValue)>,
) -> SessionTelemetryAttributes {
    entries
        .into_iter()
        .map(|(key, value)| (key.into(), value))
        .collect()
}
