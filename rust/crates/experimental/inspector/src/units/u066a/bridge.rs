//! Reconnecting source bridge state machines, query correlation, buffering, and dispatch.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::tokio::sync::oneshot;

use crate::units::u046a::cdp::{ClientRuntimeFrame, INSPECTOR_PROTOCOL_VERSION};
use crate::units::u046a::ids::{
    InspectorQueryRequestId, InspectorSourceGeneration, InspectorSourceId,
};
use crate::units::u046a::json::{json_byte_length, serializable_byte_length};
use crate::units::u046a::protocol::{
    InspectorQuery, InspectorQueryOutcome, InspectorQueryRequestFrame, InspectorQueryResponseFrame,
    InspectorQueryResult, InspectorRecordInput, SourceAppendFrame, SourceReplaceFrame,
};

use super::cdp::{
    reject_console_bridge_command, reject_runtime_bridge_command, reject_sources_bridge_command,
};
use super::shared::{InspectorQueryFailure, InspectorQueryRequester};

pub const SOURCE_FRAME_OVERHEAD_BYTES: usize = 4_096;
pub const MAX_TOPIC_CODE_UNITS: usize = 128;
pub const STATE_RECORD_OVERHEAD_BYTES: usize = 1_024;

/// Payload budget of a source's single retained state topic.
pub fn max_state_payload_bytes(max_frame_bytes: usize) -> usize {
    max_frame_bytes.saturating_sub(SOURCE_FRAME_OVERHEAD_BYTES + STATE_RECORD_OVERHEAD_BYTES)
}

/// Limits and declared topics shared by both source transports.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorSourceBufferOptions {
    pub topics: Vec<String>,
    pub max_queued_records: usize,
    pub max_queued_bytes: usize,
    pub max_records_per_frame: usize,
    pub max_frame_bytes: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct QueuedRecord {
    sequence: u64,
    bytes: usize,
    record: InspectorRecordInput,
}

/// Owns retained state, queued events, and source-local sequencing independently of carrier.
pub struct InspectorSourceBuffer {
    options: InspectorSourceBufferOptions,
    queue: VecDeque<QueuedRecord>,
    state: HashMap<String, InspectorRecordInput>,
    queued_bytes: usize,
    next_sequence: u64,
    expected_sequence: u64,
}

impl InspectorSourceBuffer {
    pub fn new(options: InspectorSourceBufferOptions) -> Self {
        Self {
            options,
            queue: VecDeque::new(),
            state: HashMap::new(),
            queued_bytes: 0,
            next_sequence: 1,
            expected_sequence: 1,
        }
    }

    pub fn has_pending(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Validate and enqueue one observation, dropping the oldest prefix as needed.
    pub fn publish(
        &mut self,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<(), String> {
        let record = self.record(topic, payload, monotonic_ms)?;
        self.enqueue(record);
        Ok(())
    }

    /// Replace one retained topic and enqueue the same observation for live delivery.
    pub fn set_state(
        &mut self,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<(), String> {
        let record = self.record(topic, payload, monotonic_ms)?;
        let previous = self.state.insert(topic.to_owned(), record.clone());
        if !self.state_fits() {
            match previous {
                None => {
                    self.state.remove(topic);
                }
                Some(previous) => {
                    self.state.insert(topic.to_owned(), previous);
                }
            }
            return Err("inspector: source state exceeds the source-frame byte limit".to_owned());
        }
        self.enqueue(record);
        Ok(())
    }

    /// Build a complete state replacement and absorb every preceding queue drop.
    pub fn replacement(
        &mut self,
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
    ) -> SourceReplaceFrame {
        let next_sequence = self
            .queue
            .front()
            .map_or(self.next_sequence, |record| record.sequence);
        self.expected_sequence = next_sequence;
        SourceReplaceFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/replace".to_owned(),
            source_id,
            generation,
            next_sequence,
            records: self.state.values().cloned().collect(),
        }
    }

    /// Remove and sequence the next transport-sized observation batch.
    pub fn take_batch(
        &mut self,
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
    ) -> Option<SourceAppendFrame> {
        let first = self.queue.front()?.clone();
        let mut batch = Vec::new();
        let mut batch_bytes = SOURCE_FRAME_OVERHEAD_BYTES;
        while batch.len() < self.options.max_records_per_frame && !self.queue.is_empty() {
            let candidate = self.queue.front()?.clone();
            if candidate.sequence != first.sequence + batch.len() as u64 {
                break;
            }
            if !batch.is_empty() && batch_bytes + candidate.bytes > self.options.max_frame_bytes {
                break;
            }
            self.queue.pop_front();
            self.queued_bytes = self.queued_bytes.saturating_sub(candidate.bytes);
            batch_bytes += candidate.bytes;
            batch.push(candidate);
        }
        let first_sequence = first.sequence;
        let records: Vec<_> = batch.into_iter().map(|record| record.record).collect();
        let frame = SourceAppendFrame {
            v: INSPECTOR_PROTOCOL_VERSION,
            t: "source/append".to_owned(),
            source_id,
            generation,
            first_sequence,
            dropped_before: first_sequence.saturating_sub(self.expected_sequence),
            records,
        };
        self.expected_sequence = first_sequence + frame.records.len() as u64;
        Some(frame)
    }

    /// Discard observations that have not entered a transport frame.
    pub fn discard_pending(&mut self) {
        self.queue.clear();
        self.queued_bytes = 0;
    }

    fn record(
        &self,
        topic: &str,
        payload: Value,
        monotonic_ms: f64,
    ) -> Result<InspectorRecordInput, String> {
        if topic.is_empty() || topic.len() > MAX_TOPIC_CODE_UNITS {
            return Err(format!(
                "inspector: topic must contain 1 to {MAX_TOPIC_CODE_UNITS} characters"
            ));
        }
        if !self.options.topics.iter().any(|declared| declared == "*")
            && !self.options.topics.iter().any(|declared| declared == topic)
        {
            return Err(format!(
                "inspector: source does not declare topic {}",
                Value::String(topic.to_owned())
            ));
        }
        if !monotonic_ms.is_finite() {
            return Err("inspector: monotonicMs must be finite".to_owned());
        }
        Ok(InspectorRecordInput {
            monotonic_ms,
            topic: topic.to_owned(),
            payload,
        })
    }

    fn enqueue(&mut self, record: InspectorRecordInput) {
        let bytes = json_byte_length(&serde_json::to_value(&record).expect("record serializes"));
        let sequence = self.next_sequence;
        self.next_sequence += 1;
        if bytes + SOURCE_FRAME_OVERHEAD_BYTES > self.options.max_frame_bytes {
            return;
        }
        self.queue.push_back(QueuedRecord {
            sequence,
            bytes,
            record,
        });
        self.queued_bytes += bytes;
        while self.queue.len() > self.options.max_queued_records
            || self.queued_bytes > self.options.max_queued_bytes
        {
            if let Some(dropped) = self.queue.pop_front() {
                self.queued_bytes = self.queued_bytes.saturating_sub(dropped.bytes);
            }
        }
    }

    fn state_fits(&self) -> bool {
        let records: Vec<_> = self.state.values().collect();
        json_byte_length(&serde_json::to_value(records).expect("records serialize"))
            + SOURCE_FRAME_OVERHEAD_BYTES
            <= self.options.max_frame_bytes
    }
}

/// Active carrier write used by the shared query owner.
pub trait InspectorQuerySender: Send + Sync {
    fn send(&self, frame: InspectorQueryRequestFrame) -> Result<(), String>;
}

struct ActiveQueryGeneration {
    source_id: InspectorSourceId,
    generation: InspectorSourceGeneration,
    sender: Arc<dyn InspectorQuerySender>,
}

struct PendingQuery {
    op: &'static str,
    settle: oneshot::Sender<Result<InspectorQueryResult, InspectorQueryFailure>>,
}

#[derive(Default)]
struct QueryState {
    pending: HashMap<String, PendingQuery>,
    active: Option<ActiveQueryGeneration>,
    next_request_id: u64,
    closed: bool,
}

/// Correlates requests for one reconnecting Host or Client source.
pub struct InspectorQueryConnection {
    timeout: Duration,
    max_frame_bytes: usize,
    state: Mutex<QueryState>,
}

impl InspectorQueryConnection {
    pub fn new(timeout_ms: u64, max_frame_bytes: usize) -> Self {
        Self {
            timeout: Duration::from_millis(timeout_ms),
            max_frame_bytes,
            state: Mutex::new(QueryState::default()),
        }
    }

    /// Admit the source generation acknowledged by the Worker.
    pub fn connect(
        &self,
        source_id: InspectorSourceId,
        generation: InspectorSourceGeneration,
        sender: Arc<dyn InspectorQuerySender>,
    ) -> Result<(), String> {
        let mut state = self.state.lock().expect("query connection poisoned");
        if state.closed {
            return Err("inspector query connection is closed".to_owned());
        }
        reject_all_pending(&mut state, "Inspector source generation replaced");
        state.active = Some(ActiveQueryGeneration {
            source_id,
            generation,
            sender,
        });
        Ok(())
    }

    /// Consume a decoded carrier value when it is a query response.
    pub fn receive(&self, value: &Value) -> Result<bool, String> {
        if value.get("t").and_then(Value::as_str) != Some("query/response") {
            return Ok(false);
        }
        let frame: InspectorQueryResponseFrame = match serde_json::from_value(value.clone()) {
            Ok(frame) => frame,
            Err(error) => {
                let message = format!("Invalid Inspector query response: {error}");
                self.disconnect(&message);
                return Err(message);
            }
        };
        if serializable_byte_length(&frame) > self.max_frame_bytes {
            let message = format!(
                "inspector protocol: query response exceeds {} bytes",
                self.max_frame_bytes
            );
            self.disconnect(&message);
            return Err(message);
        }
        let mut state = self.state.lock().expect("query connection poisoned");
        let Some(pending) = state.pending.remove(frame.request_id.as_str()) else {
            return Ok(true);
        };
        let active_matches = state.active.as_ref().is_some_and(|active| {
            active.source_id == frame.source_id && active.generation == frame.generation
        });
        if !active_matches {
            drop(state);
            let _ = pending.settle.send(Err(InspectorQueryFailure::transport(
                "Inspector query response source generation does not match",
            )));
            return Ok(true);
        }
        match frame.outcome {
            InspectorQueryOutcome::Err { error, .. } => {
                let _ = pending
                    .settle
                    .send(Err(InspectorQueryFailure::remote(error)));
            }
            InspectorQueryOutcome::Ok { result, .. } => {
                let result_op = query_result_op(&result);
                if result_op != pending.op {
                    let _ = pending
                        .settle
                        .send(Err(InspectorQueryFailure::transport(format!(
                            "Inspector query response op {result_op} does not match {}",
                            pending.op
                        ))));
                } else {
                    let _ = pending.settle.send(Ok(result));
                }
            }
        }
        Ok(true)
    }

    /// Reject all in-flight queries because the active generation is gone.
    pub fn disconnect(&self, reason: &str) {
        let mut state = self.state.lock().expect("query connection poisoned");
        state.active = None;
        reject_all_pending(&mut state, reason);
    }

    /// Close future use and reject all in-flight queries.
    pub fn close(&self, reason: &str) {
        let mut state = self.state.lock().expect("query connection poisoned");
        state.closed = true;
        state.active = None;
        reject_all_pending(&mut state, reason);
    }
}

#[async_trait]
impl InspectorQueryRequester for InspectorQueryConnection {
    async fn request(
        &self,
        query: InspectorQuery,
    ) -> Result<InspectorQueryResult, InspectorQueryFailure> {
        let (frame, receiver) = {
            let mut state = self.state.lock().expect("query connection poisoned");
            let Some(active) = state.active.as_ref() else {
                return Err(InspectorQueryFailure::transport(
                    "Inspector query transport is not connected",
                ));
            };
            if state.closed {
                return Err(InspectorQueryFailure::transport(
                    "Inspector query transport is not connected",
                ));
            }
            let active_source_id = active.source_id.clone();
            let active_generation = active.generation.clone();
            let active_sender = active.sender.clone();
            state.next_request_id += 1;
            let request_id =
                InspectorQueryRequestId::new(format!("query-{}", state.next_request_id))
                    .map_err(InspectorQueryFailure::transport)?;
            let frame = InspectorQueryRequestFrame {
                v: INSPECTOR_PROTOCOL_VERSION,
                t: "query/request".to_owned(),
                source_id: active_source_id,
                generation: active_generation,
                request_id,
                query: query.clone(),
            };
            if serializable_byte_length(&frame) > self.max_frame_bytes {
                return Err(InspectorQueryFailure::transport(format!(
                    "Inspector query request exceeds {} bytes",
                    self.max_frame_bytes
                )));
            }
            let (sender, receiver) = oneshot::channel();
            state.pending.insert(
                frame.request_id.as_str().to_owned(),
                PendingQuery {
                    op: query_op(&query),
                    settle: sender,
                },
            );
            let send_result = active_sender.send(frame.clone());
            if let Err(error) = send_result {
                state.pending.remove(frame.request_id.as_str());
                return Err(InspectorQueryFailure::transport(error));
            }
            (frame, receiver)
        };
        match dsh_prelude::tokio::time::timeout(self.timeout, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_canceled)) => Err(InspectorQueryFailure::transport(
                "Inspector query transport is not connected",
            )),
            Err(_elapsed) => {
                self.state
                    .lock()
                    .expect("query connection poisoned")
                    .pending
                    .remove(frame.request_id.as_str());
                Err(InspectorQueryFailure::transport(format!(
                    "Inspector query {} timed out after {}ms",
                    query_op(&query),
                    self.timeout.as_millis()
                )))
            }
        }
    }
}

fn reject_all_pending(state: &mut QueryState, reason: &str) {
    for (_, pending) in state.pending.drain() {
        let _ = pending
            .settle
            .send(Err(InspectorQueryFailure::transport(reason.to_owned())));
    }
}

fn query_op(query: &InspectorQuery) -> &'static str {
    match query {
        InspectorQuery::CordisTreeGet => "cordis-tree/get",
    }
}

fn query_result_op(result: &InspectorQueryResult) -> &'static str {
    match result {
        InspectorQueryResult::CordisTreeGet { .. } => "cordis-tree/get",
    }
}

/// Owns one bounded-backoff timer and prevents reconnection after disposal.
pub struct ClientBridgeLifecycle {
    base_delay_ms: u64,
    max_delay_ms: u64,
    state: Arc<Mutex<LifecycleState>>,
}

#[derive(Default)]
struct LifecycleState {
    reconnect_attempt: u32,
    timer: Option<dsh_prelude::tokio::task::AbortHandle>,
    closed: bool,
}

impl ClientBridgeLifecycle {
    pub fn new(base_delay_ms: u64, max_delay_ms: u64) -> Self {
        Self {
            base_delay_ms,
            max_delay_ms,
            state: Arc::new(Mutex::new(LifecycleState::default())),
        }
    }

    /// Reset backoff after the Worker accepts a source generation.
    pub fn connected(&self) {
        self.state
            .lock()
            .expect("client lifecycle poisoned")
            .reconnect_attempt = 0;
    }

    /// Schedule the next reconnect attempt unless one is already pending.
    pub fn reconnect(&self, connect: Arc<dyn Fn() + Send + Sync>) {
        let mut state = self.state.lock().expect("client lifecycle poisoned");
        if state.timer.is_some() || state.closed {
            return;
        }
        let cap = (self.base_delay_ms.saturating_mul(
            1u64.checked_shl(state.reconnect_attempt)
                .unwrap_or(u64::MAX),
        ))
        .min(self.max_delay_ms);
        state.reconnect_attempt = state.reconnect_attempt.saturating_add(1);
        let random = random_unit_interval();
        let delay_ms = cap / 2 + (random * (cap as f64) / 2.0) as u64;
        let lifecycle_state = self.state_ptr();
        let task = dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            if let Some(state) = lifecycle_state.upgrade() {
                state.lock().expect("client lifecycle poisoned").timer = None;
            }
            connect();
        });
        state.timer = Some(task.abort_handle());
    }

    /// Stop pending and future reconnect attempts.
    pub fn close(&self) {
        let mut state = self.state.lock().expect("client lifecycle poisoned");
        if state.closed {
            return;
        }
        state.closed = true;
        if let Some(timer) = state.timer.take() {
            timer.abort();
        }
    }

    /// Cancel a scheduled attempt while the page is outside its active lifetime.
    pub fn cancel_reconnect(&self) {
        if let Some(timer) = self
            .state
            .lock()
            .expect("client lifecycle poisoned")
            .timer
            .take()
        {
            timer.abort();
        }
    }

    fn state_ptr(&self) -> std::sync::Weak<Mutex<LifecycleState>> {
        Arc::downgrade(&self.state)
    }
}

fn random_unit_interval() -> f64 {
    let bytes = dsh_prelude::uuid::Uuid::new_v4().into_bytes();
    let value = u64::from_be_bytes(bytes[..8].try_into().expect("uuid has eight bytes"));
    value as f64 / u64::MAX as f64
}

/// Worker-to-source frame variants consumed by the source-side dispatchers.
/// Extension frame payloads that belong to other migration units remain exact JSON values
/// at this facade boundary.
#[derive(Clone, Debug, PartialEq)]
pub enum BridgeFrame {
    SourceAccepted(Value),
    SourceAppendAcknowledged(Value),
    SourceResnapshot(Value),
    SourceRejected(Value),
    ClientRuntimeRequest(Box<ClientRuntimeFrame>),
    ClientRuntimeCancel(Value),
    ClientRuntimeResponseAcknowledged(Value),
    ClientRuntimeSessionClosed(Value),
    ClientConsoleEnable(Value),
    ClientConsoleDisable(Value),
    ClientSourcesRequest(Value),
    ClientSourcesSessionClosed(Value),
}

/// Operations invoked for each Worker-to-Client frame family.
pub trait ClientBridgeFrameHandlers {
    fn accepted(&mut self, frame: &Value);
    fn acknowledged(&mut self, frame: &Value);
    fn resnapshot(&mut self, frame: &Value);
    fn rejected(&mut self, frame: &Value);
    fn runtime(&mut self, frame: &ClientRuntimeFrame);
    fn runtime_canceled(&mut self, frame: &Value);
    fn runtime_acknowledged(&mut self, frame: &Value);
    fn runtime_closed(&mut self, frame: &Value);
    fn console_enabled(&mut self, frame: &Value);
    fn console_disabled(&mut self, frame: &Value);
    fn sources(&mut self, frame: &Value);
    fn sources_closed(&mut self, frame: &Value);
}

/// Dispatch one validated Worker frame without exposing transport details to adapters.
pub fn dispatch_client_bridge_frame(
    frame: &BridgeFrame,
    handlers: &mut dyn ClientBridgeFrameHandlers,
) {
    match frame {
        BridgeFrame::SourceAccepted(frame) => handlers.accepted(frame),
        BridgeFrame::SourceAppendAcknowledged(frame) => handlers.acknowledged(frame),
        BridgeFrame::SourceResnapshot(frame) => handlers.resnapshot(frame),
        BridgeFrame::SourceRejected(frame) => handlers.rejected(frame),
        BridgeFrame::ClientRuntimeRequest(frame) => handlers.runtime(frame),
        BridgeFrame::ClientRuntimeCancel(frame) => handlers.runtime_canceled(frame),
        BridgeFrame::ClientRuntimeResponseAcknowledged(frame) => {
            handlers.runtime_acknowledged(frame)
        }
        BridgeFrame::ClientRuntimeSessionClosed(frame) => handlers.runtime_closed(frame),
        BridgeFrame::ClientConsoleEnable(frame) => handlers.console_enabled(frame),
        BridgeFrame::ClientConsoleDisable(frame) => handlers.console_disabled(frame),
        BridgeFrame::ClientSourcesRequest(frame) => handlers.sources(frame),
        BridgeFrame::ClientSourcesSessionClosed(frame) => handlers.sources_closed(frame),
    }
}

/// Operations invoked for source-lifecycle frames addressed to the Host.
pub trait HostBridgeFrameHandlers {
    fn accepted(&mut self, frame: &Value);
    fn acknowledged(&mut self, frame: &Value);
    fn resnapshot(&mut self, frame: &Value);
    fn rejected(&mut self, frame: &Value);
}

/// Dispatch one validated Worker frame and reject Client-only commands on the Host carrier.
pub fn dispatch_host_bridge_frame(frame: &BridgeFrame, handlers: &mut dyn HostBridgeFrameHandlers) {
    match frame {
        BridgeFrame::SourceAccepted(frame) => handlers.accepted(frame),
        BridgeFrame::SourceAppendAcknowledged(frame) => handlers.acknowledged(frame),
        BridgeFrame::SourceResnapshot(frame) => handlers.resnapshot(frame),
        BridgeFrame::SourceRejected(frame) => handlers.rejected(frame),
        BridgeFrame::ClientRuntimeRequest(frame) => {
            if let ClientRuntimeFrame::Request { command, .. } = &**frame {
                reject_runtime_bridge_command(command);
            }
        }
        BridgeFrame::ClientRuntimeCancel(_) | BridgeFrame::ClientRuntimeResponseAcknowledged(_) => {
        }
        BridgeFrame::ClientConsoleEnable(_) => {
            reject_console_bridge_command("client-console/enable")
        }
        BridgeFrame::ClientConsoleDisable(_) => {
            reject_console_bridge_command("client-console/disable")
        }
        BridgeFrame::ClientSourcesRequest(_) => reject_sources_bridge_command(),
        BridgeFrame::ClientRuntimeSessionClosed(_) | BridgeFrame::ClientSourcesSessionClosed(_) => {
        }
    }
}

fn parse_common_source_identity(
    object: &dsh_prelude::serde_json::Map<String, Value>,
) -> Result<(InspectorSourceId, InspectorSourceGeneration), String> {
    let source_id = object
        .get("sourceId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: invalid Worker source frame".to_owned())?;
    let generation = object
        .get("generation")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: invalid Worker source frame".to_owned())?;
    Ok((
        InspectorSourceId::new(source_id)
            .map_err(|_| "inspector protocol: invalid Worker source frame".to_owned())?,
        InspectorSourceGeneration::new(generation)
            .map_err(|_| "inspector protocol: invalid Worker source frame".to_owned())?,
    ))
}

fn exact_worker_keys(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    keys: &[&str],
    label: &str,
) -> Result<(), String> {
    for key in object.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(format!(
                "inspector protocol: {label} has unknown field {}",
                Value::String(key.clone())
            ));
        }
    }
    Ok(())
}

fn natural_worker_field(
    object: &dsh_prelude::serde_json::Map<String, Value>,
    key: &str,
) -> Result<u64, String> {
    object
        .get(key)
        .and_then(Value::as_u64)
        .filter(|value| *value <= 9_007_199_254_740_991)
        .ok_or_else(|| format!("inspector protocol: {key} must be a non-negative safe integer"))
}

/// Parse and rebuild one Worker control frame received by a source.
/// Extension frames are validated at their envelope and otherwise retain exact JSON payloads;
/// Client Runtime commands use the typed CDP model implemented in `u046a`.
pub fn parse_worker_source_frame(value: &Value) -> Result<BridgeFrame, String> {
    let invalid = || "inspector protocol: invalid Worker source frame".to_owned();
    let object = value.as_object().ok_or_else(invalid)?;
    if object.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION) {
        return Err(invalid());
    }
    let frame_type = object
        .get("t")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if frame_type == "source/rejected" {
        exact_worker_keys(
            object,
            &["v", "t", "code", "message"],
            "source/rejected frame",
        )?;
        let code = object
            .get("code")
            .and_then(Value::as_str)
            .ok_or_else(invalid)?;
        if !matches!(code, "invalid-frame" | "version-mismatch" | "unauthorized")
            || !object.get("message").is_some_and(Value::is_string)
        {
            return Err("inspector protocol: invalid source/rejected frame".to_owned());
        }
        return Ok(BridgeFrame::SourceRejected(value.clone()));
    }
    match frame_type {
        "client-runtime/request" => serde_json::from_value::<ClientRuntimeFrame>(value.clone())
            .map_err(|error| format!("inspector protocol: invalid Client Runtime request: {error}"))
            .map(|frame| BridgeFrame::ClientRuntimeRequest(Box::new(frame))),
        "client-runtime/cancel" => serde_json::from_value::<ClientRuntimeFrame>(value.clone())
            .map_err(|error| format!("inspector protocol: invalid Client Runtime cancel: {error}"))
            .map(|_| BridgeFrame::ClientRuntimeCancel(value.clone())),
        "client-runtime/response-acknowledged" => serde_json::from_value::<ClientRuntimeFrame>(
            value.clone(),
        )
        .map_err(|error| {
            format!("inspector protocol: invalid Client Runtime response acknowledgement: {error}")
        })
        .map(|_| BridgeFrame::ClientRuntimeResponseAcknowledged(value.clone())),
        "client-runtime/session-closed" => {
            serde_json::from_value::<ClientRuntimeFrame>(value.clone())
                .map_err(|error| {
                    format!("inspector protocol: invalid Client Runtime session closure: {error}")
                })
                .map(|_| BridgeFrame::ClientRuntimeSessionClosed(value.clone()))
        }
        "client-sources/request" => {
            exact_worker_keys(
                object,
                &[
                    "v",
                    "t",
                    "sourceId",
                    "generation",
                    "sessionId",
                    "requestId",
                    "command",
                ],
                "Client source request",
            )?;
            parse_common_source_identity(object)?;
            Ok(BridgeFrame::ClientSourcesRequest(value.clone()))
        }
        "client-sources/session-closed" => {
            exact_worker_keys(
                object,
                &["v", "t", "sourceId", "generation", "sessionId"],
                "Client source session closure",
            )?;
            parse_common_source_identity(object)?;
            Ok(BridgeFrame::ClientSourcesSessionClosed(value.clone()))
        }
        "client-console/enable" | "client-console/disable" => {
            exact_worker_keys(
                object,
                &["v", "t", "sourceId", "generation", "sessionId"],
                "Client Console control frame",
            )?;
            parse_common_source_identity(object)?;
            Ok(if frame_type.ends_with("enable") {
                BridgeFrame::ClientConsoleEnable(value.clone())
            } else {
                BridgeFrame::ClientConsoleDisable(value.clone())
            })
        }
        "source/accepted" => {
            exact_worker_keys(
                object,
                &["v", "t", "sourceId", "generation"],
                "source/accepted frame",
            )?;
            parse_common_source_identity(object)?;
            Ok(BridgeFrame::SourceAccepted(value.clone()))
        }
        "source/append-acknowledged" => {
            exact_worker_keys(
                object,
                &["v", "t", "sourceId", "generation", "nextSequence"],
                "source append acknowledgement",
            )?;
            parse_common_source_identity(object)?;
            natural_worker_field(object, "nextSequence")?;
            Ok(BridgeFrame::SourceAppendAcknowledged(value.clone()))
        }
        "source/resnapshot" => {
            exact_worker_keys(
                object,
                &[
                    "v",
                    "t",
                    "sourceId",
                    "generation",
                    "expectedSequence",
                    "reason",
                ],
                "source/resnapshot frame",
            )?;
            parse_common_source_identity(object)?;
            natural_worker_field(object, "expectedSequence")?;
            if !object.get("reason").is_some_and(Value::is_string) {
                return Err(invalid());
            }
            Ok(BridgeFrame::SourceResnapshot(value.clone()))
        }
        other => Err(format!(
            "inspector protocol: unknown Worker source frame {}",
            Value::String(other.to_owned())
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn options() -> InspectorSourceBufferOptions {
        InspectorSourceBufferOptions {
            topics: vec!["topic".to_owned()],
            max_queued_records: 2,
            max_queued_bytes: 10_000,
            max_records_per_frame: 2,
            max_frame_bytes: 8_192,
        }
    }

    #[test]
    fn buffer_sequences_batches_and_reports_dropped_prefixes() {
        let mut buffer = InspectorSourceBuffer::new(options());
        for index in 0..3 {
            buffer.publish("topic", json!(index), index as f64).unwrap();
        }
        let source = InspectorSourceId::new("source").unwrap();
        let generation = InspectorSourceGeneration::new("generation").unwrap();
        let batch = buffer.take_batch(source, generation).unwrap();
        assert_eq!(batch.first_sequence, 2);
        assert_eq!(batch.dropped_before, 1);
        assert_eq!(batch.records.len(), 2);
    }

    #[test]
    fn state_too_large_is_rolled_back() {
        let mut buffer = InspectorSourceBuffer::new(InspectorSourceBufferOptions {
            max_frame_bytes: SOURCE_FRAME_OVERHEAD_BYTES + 10,
            ..options()
        });
        assert!(
            buffer
                .set_state("topic", json!("12345678901234567890"), 0.0)
                .is_err()
        );
        assert!(buffer.state.is_empty());
    }
}
