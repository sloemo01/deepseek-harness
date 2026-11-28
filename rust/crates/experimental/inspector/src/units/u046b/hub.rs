//! Worker-owned source generations, observation dispatch, and extension transport.

use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::units::u046a::cdp::{ClientRuntimeFrame, INSPECTOR_PROTOCOL_VERSION};
use crate::units::u046a::json::serializable_byte_length;
use crate::units::u046a::protocol::{
    InspectorRecordInput, InspectorSourceDescriptor, InspectorSourceKind, SourceRejectionCode,
    SourceToWorkerFrame, WorkerToSourceFrame, parse_source_frame,
};

/// One validated record with its source-local sequence.
#[derive(Clone, Debug, PartialEq)]
pub struct IngestedInspectorRecord {
    pub monotonic_ms: f64,
    pub topic: String,
    pub payload: Value,
    pub sequence: u64,
}

impl IngestedInspectorRecord {
    fn new(input: &InspectorRecordInput, sequence: u64) -> Self {
        Self {
            monotonic_ms: input.monotonic_ms,
            topic: input.topic.clone(),
            payload: input.payload.clone(),
            sequence,
        }
    }
}

/// One connected source's reply and close operations.
pub trait SourceConnection: Send {
    fn kind(&self) -> InspectorSourceKind;
    fn send(&self, frame: WorkerToSourceFrame);
    fn close(&self, code: u16, reason: &str);
}

/// Consumer of source lifecycle and records.
pub trait InspectorRecordConsumer: Send {
    fn topics(&self) -> HashSet<String>;
    fn replace(&mut self, source: &InspectorSourceDescriptor, records: &[IngestedInspectorRecord]);
    fn append(&mut self, source: &InspectorSourceDescriptor, records: &[IngestedInspectorRecord]);
    fn close(&mut self, source: &InspectorSourceDescriptor, reason: &str);
}

struct SourceState {
    source: InspectorSourceDescriptor,
    topics: HashSet<String>,
    connection: Arc<dyn SourceConnection>,
    expected_sequence: u64,
    dropped: u64,
    topic_counts: BTreeMap<String, u64>,
}

/// Source lifecycle and typed extension frames observed inside the Worker.
#[derive(Clone, Debug, PartialEq)]
pub enum InspectorSourceEvent {
    Opened {
        source: InspectorSourceDescriptor,
    },
    Closed {
        source: InspectorSourceDescriptor,
        reason: String,
    },
    ClientRuntimeResponse {
        source: InspectorSourceDescriptor,
        frame: Box<ClientRuntimeFrame>,
    },
    ClientConsoleEvent {
        source: InspectorSourceDescriptor,
        frame: Value,
    },
    ClientSourceResponse {
        source: InspectorSourceDescriptor,
        frame: Value,
    },
}

/// Read-only diagnostic for `DSHInspector.getSources`.
#[derive(Clone, Debug, PartialEq)]
pub struct InspectorSourceView {
    pub source_id: String,
    pub generation: String,
    pub kind: InspectorSourceKind,
    pub label: String,
    pub capabilities: Vec<String>,
    pub expected_sequence: u64,
    pub dropped: u64,
    pub topics: BTreeMap<String, u64>,
}

type SharedConsumer = Arc<Mutex<dyn InspectorRecordConsumer>>;

/// Serial Worker-side owner of every Host and Client source generation.
pub struct InspectorSourceRegistry {
    sources: HashMap<InspectorSourceIdKey, SourceState>,
    consumers: Vec<SharedConsumer>,
    max_frame_bytes: usize,
    max_records_per_frame: usize,
    status_listeners: Vec<Box<dyn Fn() + Send>>,
    event_listeners: Vec<Box<dyn Fn(&InspectorSourceEvent) + Send>>,
}

type InspectorSourceIdKey = String;

impl InspectorSourceRegistry {
    pub fn new(
        consumers: Vec<SharedConsumer>,
        max_frame_bytes: usize,
        max_records_per_frame: usize,
    ) -> Self {
        Self {
            sources: HashMap::new(),
            consumers,
            max_frame_bytes,
            max_records_per_frame,
            status_listeners: Vec::new(),
            event_listeners: Vec::new(),
        }
    }

    /// Parse and apply one frame; malformed input closes only its source transport.
    pub fn receive(&mut self, connection: Arc<dyn SourceConnection>, value: &Value) {
        let outcome = (|| -> Result<(), String> {
            let frame = parse_source_frame(value, self.max_records_per_frame)?;
            if serializable_byte_length(value) > self.max_frame_bytes {
                return Err(format!(
                    "inspector protocol: source frame exceeds {} bytes",
                    self.max_frame_bytes
                ));
            }
            self.apply(connection.clone(), frame)
        })();
        if let Err(message) = outcome {
            connection.send(WorkerToSourceFrame::SourceRejected {
                v: INSPECTOR_PROTOCOL_VERSION,
                code: SourceRejectionCode::InvalidFrame,
                message: message.clone(),
            });
            connection.close(1008, &message);
        }
    }

    /// Remove every generation carried by a closed connection.
    pub fn disconnect(&mut self, connection: &Arc<dyn SourceConnection>, reason: &str) {
        let keys: Vec<String> = self
            .sources
            .iter()
            .filter(|(_, state)| Arc::ptr_eq(&state.connection, connection))
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Some(state) = self.sources.remove(&key) {
                self.close_consumers(&state.source, reason);
                self.emit(InspectorSourceEvent::Closed {
                    source: state.source,
                    reason: reason.to_owned(),
                });
            }
        }
        self.notify_status();
    }

    /// Read current source status for the diagnostic CDP domain.
    pub fn describe(&self) -> Vec<InspectorSourceView> {
        self.sources
            .values()
            .map(|state| InspectorSourceView {
                source_id: state.source.source_id.to_string(),
                generation: state.source.generation.to_string(),
                kind: state.source.kind,
                label: state.source.label.clone(),
                capabilities: state
                    .source
                    .capabilities
                    .iter()
                    .map(|capability| capability.kind().to_owned())
                    .collect(),
                expected_sequence: state.expected_sequence,
                dropped: state.dropped,
                topics: state.topic_counts.clone(),
            })
            .collect()
    }

    /// Subscribe to source status changes. Registration itself owns the subscription.
    pub fn subscribe_status(&mut self, listener: Box<dyn Fn() + Send>) -> usize {
        self.status_listeners.push(listener);
        self.status_listeners.len() - 1
    }

    /// Subscribe to source admission, removal, and typed extension frames.
    pub fn subscribe_events(
        &mut self,
        listener: Box<dyn Fn(&InspectorSourceEvent) + Send>,
    ) -> usize {
        self.event_listeners.push(listener);
        self.event_listeners.len() - 1
    }

    /// Send a typed control frame only to its still-active source generation.
    pub fn send(
        &self,
        source: &InspectorSourceDescriptor,
        frame: WorkerToSourceFrame,
    ) -> Result<bool, String> {
        let Some(state) = self.sources.get(source.source_id.as_str()) else {
            return Ok(false);
        };
        if state.source.generation != source.generation {
            return Ok(false);
        }
        if serializable_byte_length(&frame) > self.max_frame_bytes {
            return Err(format!(
                "inspector protocol: Worker source frame exceeds {} bytes",
                self.max_frame_bytes
            ));
        }
        state.connection.send(frame);
        Ok(true)
    }

    /// Close every source and forget all state.
    pub fn close(&mut self) {
        let sources: Vec<InspectorSourceDescriptor> = self
            .sources
            .values()
            .map(|state| state.source.clone())
            .collect();
        for source in sources {
            self.close_consumers(&source, "inspector worker stopped");
            self.emit(InspectorSourceEvent::Closed {
                source,
                reason: "inspector worker stopped".to_owned(),
            });
        }
        self.sources.clear();
        self.notify_status();
    }

    fn apply(
        &mut self,
        connection: Arc<dyn SourceConnection>,
        frame: SourceToWorkerFrame,
    ) -> Result<(), String> {
        if let SourceToWorkerFrame::Open(open) = frame {
            return self
                .open(connection, open.source, open.topics)
                .map_err(str::to_owned);
        }
        let (source_id, generation) = match &frame {
            SourceToWorkerFrame::Replace(frame) => (&frame.source_id, &frame.generation),
            SourceToWorkerFrame::Append(frame) => (&frame.source_id, &frame.generation),
            SourceToWorkerFrame::Close(frame) => (&frame.source_id, &frame.generation),
            SourceToWorkerFrame::ClientRuntimeResponse(runtime_frame) => {
                let ClientRuntimeFrame::Response {
                    source_id,
                    generation,
                    ..
                } = runtime_frame
                else {
                    return Err("inspector protocol: invalid Client Runtime response".to_owned());
                };
                return self.apply_runtime_extension(
                    connection,
                    runtime_frame.clone(),
                    source_id.as_str(),
                    generation.as_str(),
                );
            }
            SourceToWorkerFrame::ClientConsoleEvent(frame)
            | SourceToWorkerFrame::ClientSourceResponse(frame) => {
                let object = frame
                    .as_object()
                    .ok_or_else(|| "inspector protocol: invalid extension frame".to_owned())?;
                let source = object
                    .get("sourceId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "inspector protocol: invalid extension frame".to_owned())?;
                let generation = object
                    .get("generation")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "inspector protocol: invalid extension frame".to_owned())?;
                // Lookup below uses temporary key strings; this branch returns through a dedicated path.
                return self.apply_extension(connection, frame.clone(), source, generation);
            }
            SourceToWorkerFrame::Open(_) => unreachable!(),
        };
        let key = source_id.to_string();
        let generation = generation.clone();
        let Some(state) = self.sources.get_mut(&key) else {
            return Err(
                "inspector protocol: frame does not belong to the active source generation"
                    .to_owned(),
            );
        };
        if !Arc::ptr_eq(&state.connection, &connection) || state.source.generation != generation {
            return Err(
                "inspector protocol: frame does not belong to the active source generation"
                    .to_owned(),
            );
        }
        match frame {
            SourceToWorkerFrame::Close(_) => {
                let source = state.source.clone();
                self.sources.remove(&key);
                self.close_consumers(&source, "source closed");
                self.emit(InspectorSourceEvent::Closed {
                    source,
                    reason: "source closed".to_owned(),
                });
                self.notify_status();
                Ok(())
            }
            SourceToWorkerFrame::Replace(frame) => {
                assert_topics(state, &frame.records)?;
                state.expected_sequence = frame.next_sequence;
                let ingested: Vec<_> = frame
                    .records
                    .iter()
                    .enumerate()
                    .map(|(index, record)| {
                        IngestedInspectorRecord::new(record, frame.next_sequence + index as u64)
                    })
                    .collect();
                count_topics(state, &frame.records);
                let source = state.source.clone();
                self.replace_consumers(&source, &ingested);
                self.notify_status();
                Ok(())
            }
            SourceToWorkerFrame::Append(frame) => {
                assert_topics(state, &frame.records)?;
                let expected = state.expected_sequence;
                let gap = frame.first_sequence as i128 - expected as i128;
                if gap < 0 || gap != frame.dropped_before as i128 {
                    state
                        .connection
                        .send(WorkerToSourceFrame::SourceResnapshot {
                            v: INSPECTOR_PROTOCOL_VERSION,
                            source_id: state.source.source_id.clone(),
                            generation: state.source.generation.clone(),
                            expected_sequence: expected,
                            reason: format!(
                                "expected sequence {expected}, received {}",
                                frame.first_sequence
                            ),
                        });
                    return Ok(());
                }
                state.dropped += frame.dropped_before;
                let ingested: Vec<_> = frame
                    .records
                    .iter()
                    .enumerate()
                    .map(|(index, record)| {
                        IngestedInspectorRecord::new(record, frame.first_sequence + index as u64)
                    })
                    .collect();
                state.expected_sequence = frame.first_sequence + frame.records.len() as u64;
                count_topics(state, &frame.records);
                let source = state.source.clone();
                let connection = state.connection.clone();
                let next_sequence = state.expected_sequence;
                self.append_consumers(&source, &ingested);
                connection.send(WorkerToSourceFrame::SourceAppendAcknowledged {
                    v: INSPECTOR_PROTOCOL_VERSION,
                    source_id: source.source_id.clone(),
                    generation: source.generation.clone(),
                    next_sequence,
                });
                self.notify_status();
                Ok(())
            }
            _ => unreachable!(),
        }
    }

    fn apply_runtime_extension(
        &mut self,
        connection: Arc<dyn SourceConnection>,
        frame: ClientRuntimeFrame,
        source_id: &str,
        generation: &str,
    ) -> Result<(), String> {
        let Some(state) = self.sources.get(source_id) else {
            return Err(
                "inspector protocol: frame does not belong to the active source generation"
                    .to_owned(),
            );
        };
        if !Arc::ptr_eq(&state.connection, &connection)
            || state.source.generation.as_str() != generation
        {
            return Err(
                "inspector protocol: frame does not belong to the active source generation"
                    .to_owned(),
            );
        }
        if state.source.kind != InspectorSourceKind::Client
            || !state
                .source
                .capabilities
                .iter()
                .any(|candidate| candidate.kind() == "client-runtime")
        {
            return Err("inspector protocol: source did not declare Client Runtime".to_owned());
        }
        self.emit(InspectorSourceEvent::ClientRuntimeResponse {
            source: state.source.clone(),
            frame: Box::new(frame),
        });
        Ok(())
    }

    fn apply_extension(
        &mut self,
        connection: Arc<dyn SourceConnection>,
        frame: Value,
        source_id: &str,
        generation: &str,
    ) -> Result<(), String> {
        let Some(state) = self.sources.get(source_id) else {
            return Err(
                "inspector protocol: frame does not belong to the active source generation"
                    .to_owned(),
            );
        };
        if !Arc::ptr_eq(&state.connection, &connection)
            || state.source.generation.as_str() != generation
        {
            return Err(
                "inspector protocol: frame does not belong to the active source generation"
                    .to_owned(),
            );
        }
        let kind = frame.get("t").and_then(Value::as_str).unwrap_or_default();
        let capability = match kind {
            "client-console/event" => "client-console",
            "client-sources/response" => "client-sources",
            _ => return Err("inspector protocol: invalid extension frame".to_owned()),
        };
        if state.source.kind != InspectorSourceKind::Client
            || !state
                .source
                .capabilities
                .iter()
                .any(|candidate| candidate.kind() == capability)
        {
            return Err(match capability {
                "client-console" => {
                    "inspector protocol: source did not declare Client Console".to_owned()
                }
                _ => "inspector protocol: source did not declare Client Sources".to_owned(),
            });
        }
        let event = if capability == "client-console" {
            InspectorSourceEvent::ClientConsoleEvent {
                source: state.source.clone(),
                frame,
            }
        } else {
            InspectorSourceEvent::ClientSourceResponse {
                source: state.source.clone(),
                frame,
            }
        };
        self.emit(event);
        Ok(())
    }

    fn open(
        &mut self,
        connection: Arc<dyn SourceConnection>,
        source: InspectorSourceDescriptor,
        topics: Vec<String>,
    ) -> Result<(), &'static str> {
        if source.kind != connection.kind() {
            return Err("inspector protocol: source kind does not match its carrier");
        }
        let key = source.source_id.to_string();
        if let Some(prior) = self.sources.remove(&key) {
            self.close_consumers(&prior.source, "source generation replaced");
            self.emit(InspectorSourceEvent::Closed {
                source: prior.source,
                reason: "source generation replaced".to_owned(),
            });
        }
        connection.send(WorkerToSourceFrame::SourceAccepted {
            v: INSPECTOR_PROTOCOL_VERSION,
            source_id: source.source_id.clone(),
            generation: source.generation.clone(),
        });
        self.sources.insert(
            key,
            SourceState {
                source: source.clone(),
                topics: topics.into_iter().collect(),
                connection,
                expected_sequence: 1,
                dropped: 0,
                topic_counts: BTreeMap::new(),
            },
        );
        self.emit(InspectorSourceEvent::Opened { source });
        self.notify_status();
        Ok(())
    }

    fn close_consumers(&mut self, source: &InspectorSourceDescriptor, reason: &str) {
        for consumer in &self.consumers {
            if let Ok(mut consumer) = consumer.lock() {
                consumer.close(source, reason);
            }
        }
    }

    fn replace_consumers(
        &mut self,
        source: &InspectorSourceDescriptor,
        records: &[IngestedInspectorRecord],
    ) {
        for consumer in &self.consumers {
            if let Ok(mut consumer) = consumer.lock() {
                consumer.replace(source, records);
            }
        }
    }

    fn append_consumers(
        &mut self,
        source: &InspectorSourceDescriptor,
        records: &[IngestedInspectorRecord],
    ) {
        for consumer in &self.consumers {
            if let Ok(mut consumer) = consumer.lock() {
                consumer.append(source, records);
            }
        }
    }

    fn notify_status(&self) {
        for listener in &self.status_listeners {
            listener();
        }
    }

    fn emit(&self, event: InspectorSourceEvent) {
        for listener in &self.event_listeners {
            listener(&event);
        }
    }
}

fn assert_topics(state: &SourceState, records: &[InspectorRecordInput]) -> Result<(), String> {
    for record in records {
        if !state.topics.contains("*") && !state.topics.contains(&record.topic) {
            return Err(format!(
                "inspector protocol: source did not declare topic {}",
                Value::String(record.topic.clone())
            ));
        }
    }
    Ok(())
}

fn count_topics(state: &mut SourceState, records: &[InspectorRecordInput]) {
    for record in records {
        *state.topic_counts.entry(record.topic.clone()).or_insert(0) += 1;
    }
}
