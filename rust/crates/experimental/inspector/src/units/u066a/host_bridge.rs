//! Buffered Host observation publication over a dedicated Worker port.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::Value;

use crate::units::u046a::protocol::InspectorSourceDescriptor;

use super::bridge::{InspectorSourceBuffer, InspectorSourceBufferOptions};

/// MessagePort-like carrier owned by the Host process adapter.
pub trait HostMessagePort: Send + Sync {
    fn post_message(&self, value: Value);
    fn close(&self);
}

/// Non-blocking Host publisher with microtask-coalesced port writes.
pub struct HostBridgePublisher {
    port: Arc<dyn HostMessagePort>,
    source: InspectorSourceDescriptor,
    records: Mutex<InspectorSourceBuffer>,
    flush_scheduled: AtomicBool,
    in_flight_next_sequence: Mutex<Option<u64>>,
    closed: AtomicBool,
}

impl HostBridgePublisher {
    /// Construct the publisher as an `Arc`; scheduling needs a weak self-reference just
    /// like the TypeScript microtask closure captures the publisher object.
    pub fn new(
        port: Arc<dyn HostMessagePort>,
        source: InspectorSourceDescriptor,
        options: InspectorSourceBufferOptions,
    ) -> Arc<Self> {
        Arc::new(Self {
            port,
            source,
            records: Mutex::new(InspectorSourceBuffer::new(options)),
            flush_scheduled: AtomicBool::new(false),
            in_flight_next_sequence: Mutex::new(None),
            closed: AtomicBool::new(false),
        })
    }

    pub fn publish(
        self: &Arc<Self>,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<(), String> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.records
            .lock()
            .expect("host publisher buffer poisoned")
            .publish(topic, payload, monotonic_ms)?;
        self.schedule_flush();
        Ok(())
    }

    pub fn set_state(
        self: &Arc<Self>,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<(), String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("inspector: Host source is closed".to_owned());
        }
        self.records
            .lock()
            .expect("host publisher buffer poisoned")
            .set_state(topic, payload, monotonic_ms)?;
        self.schedule_flush();
        Ok(())
    }

    /// Send the retained state as a complete source replacement.
    pub fn replace(self: &Arc<Self>) {
        *self
            .in_flight_next_sequence
            .lock()
            .expect("host publisher credit poisoned") = None;
        let frame = self
            .records
            .lock()
            .expect("host publisher buffer poisoned")
            .replacement(
                self.source.source_id.clone(),
                self.source.generation.clone(),
            );
        self.port.post_message(
            dsh_prelude::serde_json::to_value(frame).expect("replace frame serializes"),
        );
        self.schedule_flush();
    }

    /// Send one queued batch when no earlier port batch awaits acknowledgement.
    pub fn flush(&self) {
        if self.closed.load(Ordering::SeqCst)
            || self
                .in_flight_next_sequence
                .lock()
                .expect("host publisher credit poisoned")
                .is_some()
        {
            return;
        }
        let frame = self
            .records
            .lock()
            .expect("host publisher buffer poisoned")
            .take_batch(
                self.source.source_id.clone(),
                self.source.generation.clone(),
            );
        let Some(frame) = frame else {
            return;
        };
        let next = frame.first_sequence + frame.records.len() as u64;
        self.port.post_message(
            dsh_prelude::serde_json::to_value(frame).expect("append frame serializes"),
        );
        *self
            .in_flight_next_sequence
            .lock()
            .expect("host publisher credit poisoned") = Some(next);
    }

    /// Release one in-flight batch and schedule the next bounded transfer.
    pub fn acknowledge(self: &Arc<Self>, next_sequence: u64) -> Result<(), String> {
        if self.closed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let mut credit = self
            .in_flight_next_sequence
            .lock()
            .expect("host publisher credit poisoned");
        let Some(expected) = *credit else {
            return Ok(());
        };
        if next_sequence != expected {
            return Err(
                "inspector: Host source acknowledgement does not match the in-flight batch"
                    .to_owned(),
            );
        }
        *credit = None;
        drop(credit);
        self.schedule_flush();
        Ok(())
    }

    /// Send at most one final batch, discard later queued observations, and reject publication.
    pub fn close(&self) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        self.flush();
        self.closed.store(true, Ordering::SeqCst);
        self.records
            .lock()
            .expect("host publisher buffer poisoned")
            .discard_pending();
    }

    fn schedule_flush(self: &Arc<Self>) {
        if !self
            .records
            .lock()
            .expect("host publisher buffer poisoned")
            .has_pending()
            || self.flush_scheduled.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let weak = Arc::downgrade(self);
        dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::task::yield_now().await;
            if let Some(this) = weak.upgrade() {
                this.flush_scheduled.store(false, Ordering::SeqCst);
                this.flush();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u046a::cordis::CordisRuntimeSourceKind;
    use crate::units::u046a::ids::{InspectorSourceGeneration, InspectorSourceId};

    struct Port {
        messages: Mutex<Vec<Value>>,
    }

    impl HostMessagePort for Port {
        fn post_message(&self, value: Value) {
            self.messages.lock().unwrap().push(value);
        }
        fn close(&self) {}
    }

    fn source() -> InspectorSourceDescriptor {
        InspectorSourceDescriptor {
            source_id: InspectorSourceId::new("source").unwrap(),
            generation: InspectorSourceGeneration::new("generation").unwrap(),
            kind: CordisRuntimeSourceKind::Host,
            label: "Host".to_owned(),
            time_origin_ms: 0.0,
            capabilities: Vec::new(),
        }
    }

    fn options() -> InspectorSourceBufferOptions {
        InspectorSourceBufferOptions {
            topics: vec!["topic".to_owned()],
            max_queued_records: 10,
            max_queued_bytes: 100_000,
            max_records_per_frame: 10,
            max_frame_bytes: 100_000,
        }
    }

    #[test]
    fn acknowledgement_must_match_in_flight_batch() {
        dsh_prelude::tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(async {
                let port = Arc::new(Port {
                    messages: Mutex::new(Vec::new()),
                });
                let publisher = HostBridgePublisher::new(port, source(), options());
                publisher.flush();
                assert_eq!(publisher.acknowledge(1).unwrap(), ());
                assert!(publisher.acknowledge(2).is_ok());
                publisher
                    .publish("topic", dsh_prelude::serde_json::json!(1), 0.0)
                    .unwrap();
                publisher.flush();
                assert!(publisher.acknowledge(2).is_err());
                assert!(publisher.acknowledge(1).is_ok());
            });
    }
}
