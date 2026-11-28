//! Session telemetry spans and sink contract.
//!
//! Ported from `packages/session/session-telemetry/src/index.ts`.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionTelemetrySpan {
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub name: String,
    pub session_id: String,
    pub start_time_ms: i64,
    pub end_time_ms: Option<i64>,
    pub attributes: BTreeMap<String, Value>,
    pub error: Option<String>,
}

pub trait SessionTelemetrySink: Send + Sync {
    fn record_span(&self, span: SessionTelemetrySpan);
}

#[derive(Clone, Default)]
pub struct InMemoryTelemetrySink {
    spans: Arc<RwLock<Vec<SessionTelemetrySpan>>>,
}

impl InMemoryTelemetrySink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spans(&self) -> Vec<SessionTelemetrySpan> {
        self.spans.read().expect("telemetry lock poisoned").clone()
    }
}

impl SessionTelemetrySink for InMemoryTelemetrySink {
    fn record_span(&self, span: SessionTelemetrySpan) {
        self.spans
            .write()
            .expect("telemetry lock poisoned")
            .push(span);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_telemetry_spans() {
        let sink = InMemoryTelemetrySink::new();
        sink.record_span(SessionTelemetrySpan {
            trace_id: "t1".into(),
            span_id: "s1".into(),
            parent_span_id: None,
            name: "agent.turn".into(),
            session_id: "sess-1".into(),
            start_time_ms: 10,
            end_time_ms: Some(25),
            attributes: BTreeMap::new(),
            error: None,
        });
        assert_eq!(sink.spans().len(), 1);
    }
}
