//! Host-realm observation source over a dedicated Worker port.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_prelude::serde_json::{self, Value};

use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION;
use crate::units::u046a::protocol::{
    InspectorQueryRequestFrame, InspectorSourceDescriptor, SourceCloseFrame, SourceOpenFrame,
};

use super::bridge::{
    BridgeFrame, InspectorQueryConnection, InspectorQuerySender, InspectorSourceBufferOptions,
    dispatch_host_bridge_frame, parse_worker_source_frame,
};
use super::host_bridge::{HostBridgePublisher, HostMessagePort};
use super::realm::create_host_realm_source;

/// Buffer limits for one source publisher.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostSourceOptions {
    pub label: String,
    pub topics: Vec<String>,
    pub max_queued_records: usize,
    pub max_queued_bytes: usize,
    pub max_records_per_frame: usize,
    pub max_frame_bytes: usize,
    pub query_timeout_ms: u64,
}

impl HostSourceOptions {
    fn buffer_options(&self) -> InspectorSourceBufferOptions {
        InspectorSourceBufferOptions {
            topics: self.topics.clone(),
            max_queued_records: self.max_queued_records,
            max_queued_bytes: self.max_queued_bytes,
            max_records_per_frame: self.max_records_per_frame,
            max_frame_bytes: self.max_frame_bytes,
        }
    }
}

struct PortQuerySender {
    port: Arc<dyn HostMessagePort>,
}

impl InspectorQuerySender for PortQuerySender {
    fn send(&self, frame: InspectorQueryRequestFrame) -> Result<(), String> {
        self.port
            .post_message(serde_json::to_value(frame).expect("query frame serializes"));
        Ok(())
    }
}

/// Non-blocking Host source; queue overflow is represented by `droppedBefore` on the next batch.
pub struct HostInspectorSource {
    port: Arc<dyn HostMessagePort>,
    source: InspectorSourceDescriptor,
    publisher: Arc<HostBridgePublisher>,
    queries: Arc<InspectorQueryConnection>,
    closed: AtomicBool,
}

impl HostInspectorSource {
    /// Construct the generation and synchronously open it on its dedicated port.
    /// `time_origin_ms` is the Host realm's `performance.timeOrigin` equivalent.
    pub fn new(
        port: Arc<dyn HostMessagePort>,
        options: HostSourceOptions,
        time_origin_ms: f64,
    ) -> Arc<Self> {
        let source = create_host_realm_source(&options.label, time_origin_ms);
        let publisher =
            HostBridgePublisher::new(port.clone(), source.clone(), options.buffer_options());
        let queries = Arc::new(InspectorQueryConnection::new(
            options.query_timeout_ms,
            options.max_frame_bytes,
        ));
        let this = Arc::new(Self {
            port: port.clone(),
            source: source.clone(),
            publisher,
            queries,
            closed: AtomicBool::new(false),
        });
        let open = SourceOpenFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/open".to_owned(),
            source,
            topics: options.topics,
        };
        port.post_message(serde_json::to_value(open).expect("open frame serializes"));
        this.publisher.replace();
        this
    }

    pub fn descriptor(&self) -> &InspectorSourceDescriptor {
        &self.source
    }

    pub fn publisher(&self) -> &Arc<HostBridgePublisher> {
        &self.publisher
    }

    pub fn queries(&self) -> &Arc<InspectorQueryConnection> {
        &self.queries
    }

    /// Consume one message delivered by the process adapter's port callback.
    /// Invalid or hostile input closes the Host source exactly like the TypeScript catch path.
    pub fn receive_value(&self, value: &Value) {
        match parse_worker_source_frame(value) {
            Ok(frame) => self.receive(frame),
            Err(_) => self.close(),
        }
    }

    /// Notify query correlation that the process port closed.
    pub fn port_closed(&self) {
        self.queries
            .disconnect("Inspector Host source disconnected");
    }

    /// Flush pending observations and close the source port.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.publisher.close();
        self.queries.close("Inspector Host source closed");
        let frame = SourceCloseFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/close".to_owned(),
            source_id: self.source.source_id.clone(),
            generation: self.source.generation.clone(),
        };
        self.port
            .post_message(serde_json::to_value(frame).expect("close frame serializes"));
        self.port.close();
    }

    fn receive(&self, frame: BridgeFrame) {
        if !matches!(frame, BridgeFrame::SourceRejected(_)) && !self.generation_matches(&frame) {
            return;
        }
        let publisher = self.publisher.clone();
        let queries = self.queries.clone();
        let port = self.port.clone();
        let source = self.source.clone();
        struct Handlers {
            publisher: Arc<HostBridgePublisher>,
            queries: Arc<InspectorQueryConnection>,
            port: Arc<dyn HostMessagePort>,
            source: InspectorSourceDescriptor,
        }
        impl super::bridge::HostBridgeFrameHandlers for Handlers {
            fn accepted(&mut self, _frame: &Value) {
                let sender: Arc<dyn InspectorQuerySender> = Arc::new(PortQuerySender {
                    port: self.port.clone(),
                });
                let _ = self.queries.connect(
                    self.source.source_id.clone(),
                    self.source.generation.clone(),
                    sender,
                );
            }

            fn acknowledged(&mut self, frame: &Value) {
                if let Some(next) = frame.get("nextSequence").and_then(Value::as_u64) {
                    let _ = self.publisher.acknowledge(next);
                }
            }

            fn resnapshot(&mut self, _frame: &Value) {
                self.publisher.replace();
            }

            fn rejected(&mut self, frame: &Value) {
                let message = frame
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                self.queries
                    .disconnect(&format!("Inspector Host source rejected: {message}"));
            }
        }
        let mut handlers = Handlers {
            publisher,
            queries,
            port,
            source,
        };
        dispatch_host_bridge_frame(&frame, &mut handlers);
    }

    fn generation_matches(&self, frame: &BridgeFrame) -> bool {
        let value = match frame {
            BridgeFrame::SourceAccepted(value)
            | BridgeFrame::SourceAppendAcknowledged(value)
            | BridgeFrame::SourceResnapshot(value)
            | BridgeFrame::ClientRuntimeCancel(value)
            | BridgeFrame::ClientRuntimeResponseAcknowledged(value)
            | BridgeFrame::ClientRuntimeSessionClosed(value)
            | BridgeFrame::ClientConsoleEnable(value)
            | BridgeFrame::ClientConsoleDisable(value)
            | BridgeFrame::ClientSourcesRequest(value)
            | BridgeFrame::ClientSourcesSessionClosed(value) => value,
            BridgeFrame::ClientRuntimeRequest(frame) => {
                return match &**frame {
                    crate::units::u046a::cdp::ClientRuntimeFrame::Request {
                        source_id,
                        generation,
                        ..
                    } => {
                        *source_id == self.source.source_id && *generation == self.source.generation
                    }
                    _ => false,
                };
            }
            BridgeFrame::SourceRejected(_) => return true,
        };
        value.get("sourceId").and_then(Value::as_str) == Some(self.source.source_id.as_str())
            && value.get("generation").and_then(Value::as_str)
                == Some(self.source.generation.as_str())
    }
}
