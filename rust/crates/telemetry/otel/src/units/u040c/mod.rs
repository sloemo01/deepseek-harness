//! Shared OTLP telemetry service (`OTel`) providing independent caller-owned
//! ordinary-event (`EventLogReporter`, count-batched) and Session-log (`SessionLogReporter`,
//! byte-bounded) channels.
//!
//! Ported from `packages/telemetry/otel/src/{index,event-log,session-log,transport}.ts`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value, json};

/// Scalar attribute value admitted on OTel event records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum OTelEventScalar {
    String(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

/// Ordinary telemetry event record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OTelEventRecord {
    pub name: String,
    pub time_unix_ms: i64,
    #[serde(default)]
    pub attributes: BTreeMap<String, OTelEventScalar>,
}

/// Byte-bounded Session log record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionLogRecord {
    pub session_id: String,
    pub seq: u64,
    pub time_unix_ms: i64,
    pub body: Value,
}

/// Transport facade for posting OTLP JSON batches.
#[async_trait]
pub trait OtlpLogTransport: Send + Sync {
    async fn send_batch(&self, endpoint: &str, payload: &Value) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLogOptions {
    pub endpoint: String,
    pub scope_name: String,
    pub max_batch_count: usize,
    pub max_queue_size: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLogOptions {
    pub endpoint: String,
    pub scope_name: String,
    pub max_request_bytes: usize,
    pub max_queue_size: usize,
}

/// Independent count-batched ordinary event reporter.
#[derive(Clone)]
pub struct EventLogReporter {
    options: EventLogOptions,
    transport: Arc<dyn OtlpLogTransport>,
    queue: Arc<Mutex<Vec<OTelEventRecord>>>,
}

impl EventLogReporter {
    pub fn new(options: EventLogOptions, transport: Arc<dyn OtlpLogTransport>) -> Self {
        Self {
            options,
            transport,
            queue: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Enqueue an event; returns `false` if dropped because `max_queue_size` is reached.
    pub fn emit(&self, record: OTelEventRecord) -> bool {
        let mut q = self.queue.lock().expect("otel event queue lock poisoned");
        if q.len() >= self.options.max_queue_size.max(1) {
            return false;
        }
        q.push(record);
        true
    }

    /// Flush all queued events in batches of at most `max_batch_count`.
    pub async fn flush(&self) -> Result<usize, String> {
        let drained: Vec<OTelEventRecord> = {
            let mut q = self.queue.lock().expect("otel event queue lock poisoned");
            std::mem::take(&mut *q)
        };
        let total = drained.len();
        let batch_size = self.options.max_batch_count.max(1);
        for chunk in drained.chunks(batch_size) {
            let payload = json!({
                "scope": self.options.scope_name,
                "records": chunk,
            });
            self.transport
                .send_batch(&self.options.endpoint, &payload)
                .await?;
        }
        Ok(total)
    }
}

/// Independent byte-bounded Session-log reporter.
#[derive(Clone)]
pub struct SessionLogReporter {
    options: SessionLogOptions,
    transport: Arc<dyn OtlpLogTransport>,
    queue: Arc<Mutex<Vec<SessionLogRecord>>>,
}

impl SessionLogReporter {
    pub fn new(options: SessionLogOptions, transport: Arc<dyn OtlpLogTransport>) -> Self {
        Self {
            options,
            transport,
            queue: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn emit(&self, record: SessionLogRecord) -> bool {
        let mut q = self.queue.lock().expect("otel session queue lock poisoned");
        if q.len() >= self.options.max_queue_size.max(1) {
            return false;
        }
        q.push(record);
        true
    }

    /// Flush queued session log records, splitting requests so each serialized batch respects
    /// `max_request_bytes` while preserving complete records.
    pub async fn flush(&self) -> Result<usize, String> {
        let drained: Vec<SessionLogRecord> = {
            let mut q = self.queue.lock().expect("otel session queue lock poisoned");
            std::mem::take(&mut *q)
        };
        let limit = self.options.max_request_bytes.max(256);
        let mut current: Vec<SessionLogRecord> = Vec::new();
        let mut current_bytes = 64usize;
        let mut sent = 0usize;

        for rec in drained {
            let rec_bytes = serde_json::to_vec(&rec).map(|b| b.len()).unwrap_or(0) + 2;
            if !current.is_empty() && current_bytes + rec_bytes > limit {
                let payload = json!({
                    "scope": self.options.scope_name,
                    "records": current,
                });
                self.transport
                    .send_batch(&self.options.endpoint, &payload)
                    .await?;
                sent += current.len();
                current.clear();
                current_bytes = 64;
            }
            current_bytes += rec_bytes;
            current.push(rec);
        }

        if !current.is_empty() {
            let payload = json!({
                "scope": self.options.scope_name,
                "records": current,
            });
            self.transport
                .send_batch(&self.options.endpoint, &payload)
                .await?;
            sent += current.len();
        }
        Ok(sent)
    }
}

/// Shared OTel channel factory (stateless: creates independent caller-owned channels).
#[derive(Debug, Default, Clone, Copy)]
pub struct OTelService;

impl OTelService {
    pub fn create_event_reporter(
        &self,
        options: EventLogOptions,
        transport: Arc<dyn OtlpLogTransport>,
    ) -> EventLogReporter {
        EventLogReporter::new(options, transport)
    }

    pub fn create_session_log_reporter(
        &self,
        options: SessionLogOptions,
        transport: Arc<dyn OtlpLogTransport>,
    ) -> SessionLogReporter {
        SessionLogReporter::new(options, transport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MockTransport {
        batches: Mutex<Vec<Value>>,
    }

    #[async_trait]
    impl OtlpLogTransport for MockTransport {
        async fn send_batch(&self, _endpoint: &str, payload: &Value) -> Result<(), String> {
            self.batches.lock().unwrap().push(payload.clone());
            Ok(())
        }
    }

    #[test]
    fn batches_ordinary_events_and_byte_bounds_session_logs() {
        let rt = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let otel = OTelService;
            let tr1 = Arc::new(MockTransport::default());
            let ev_rep = otel.create_event_reporter(
                EventLogOptions {
                    endpoint: "http://127.0.0.1:4318/v1/logs".into(),
                    scope_name: "dsh.events".into(),
                    max_batch_count: 2,
                    max_queue_size: 10,
                },
                tr1.clone(),
            );
            for i in 0..3 {
                assert!(ev_rep.emit(OTelEventRecord {
                    name: format!("ev.{i}"),
                    time_unix_ms: i,
                    attributes: BTreeMap::new(),
                }));
            }
            assert_eq!(ev_rep.flush().await.unwrap(), 3);
            assert_eq!(tr1.batches.lock().unwrap().len(), 2);

            let tr2 = Arc::new(MockTransport::default());
            let sl_rep = otel.create_session_log_reporter(
                SessionLogOptions {
                    endpoint: "http://127.0.0.1:4318/v1/logs".into(),
                    scope_name: "dsh.session".into(),
                    max_request_bytes: 300,
                    max_queue_size: 10,
                },
                tr2.clone(),
            );
            for i in 0..3 {
                assert!(sl_rep.emit(SessionLogRecord {
                    session_id: "s1".into(),
                    seq: i,
                    time_unix_ms: i as i64,
                    body: json!({ "payload": "x".repeat(120) }),
                }));
            }
            assert_eq!(sl_rep.flush().await.unwrap(), 3);
            assert!(tr2.batches.lock().unwrap().len() >= 2);
        });
    }
}
