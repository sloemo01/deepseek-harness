//! Worker-owned repository of normalized fetch observations and captured bodies.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::units::u046a::network::{InspectorEventSourceParser, InspectorHeader};
use crate::units::u046a::protocol::InspectorSourceDescriptor;

use super::hub::{IngestedInspectorRecord, InspectorRecordConsumer};

pub const FETCH_TOPICS: [&str; 7] = [
    "fetch/start",
    "fetch/request-body-chunk",
    "fetch/request-body-end",
    "fetch/response",
    "fetch/response-body-chunk",
    "fetch/end",
    "fetch/error",
];

/// Bounded retention policy for observed network requests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetworkStoreOptions {
    pub max_retained_requests: usize,
    pub max_journal_bytes: usize,
}

/// Captured body data returned without a CDP representation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapturedNetworkBody {
    pub bytes: Vec<u8>,
    pub truncated: bool,
    pub capture_error: Option<String>,
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NetworkStoreEvent {
    RequestStarted {
        request_key: String,
        request_id: String,
        timestamp_ms: f64,
        wall_time_ms: f64,
        url: String,
        method: String,
        headers: Vec<InspectorHeader>,
        has_body: bool,
    },
    ResponseReceived {
        request_key: String,
        request_id: String,
        timestamp_ms: f64,
        url: String,
        status: f64,
        status_text: String,
        headers: Vec<InspectorHeader>,
        mime_type: String,
    },
    ResponseData {
        request_key: String,
        request_id: String,
        timestamp_ms: f64,
        data: String,
        byte_length: usize,
    },
    EventSourceMessage {
        request_key: String,
        request_id: String,
        timestamp_ms: f64,
        event_name: String,
        event_id: String,
        data: String,
    },
    RequestFinished {
        request_key: String,
        request_id: String,
        timestamp_ms: f64,
        encoded_data_length: usize,
        truncated: bool,
    },
    RequestFailed {
        request_key: String,
        request_id: String,
        timestamp_ms: f64,
        error_text: String,
        canceled: bool,
    },
    RequestEvicted {
        request_key: String,
    },
}

impl NetworkStoreEvent {
    fn request_key(&self) -> Option<&str> {
        match self {
            Self::RequestStarted { request_key, .. }
            | Self::ResponseReceived { request_key, .. }
            | Self::ResponseData { request_key, .. }
            | Self::EventSourceMessage { request_key, .. }
            | Self::RequestFinished { request_key, .. }
            | Self::RequestFailed { request_key, .. } => Some(request_key),
            Self::RequestEvicted { .. } => None,
        }
    }

    fn journalable(&self) -> bool {
        !matches!(
            self,
            Self::ResponseData { .. } | Self::RequestEvicted { .. }
        )
    }
}

#[derive(Debug)]
struct CapturedRequest {
    key: String,
    request_id: String,
    source_id: String,
    request_body: Vec<Vec<u8>>,
    response_body: Vec<Vec<u8>>,
    request_body_bytes: usize,
    response_body_bytes: usize,
    request_body_truncated: bool,
    response_body_truncated: bool,
    request_capture_error: Option<String>,
    response_capture_error: Option<String>,
    response_seen: bool,
    completed: bool,
    event_source_parser: Option<InspectorEventSourceParser>,
    next_event_source_id: u64,
}

/// Validated Network observation store independent of CDP connection state.
pub struct NetworkStore {
    options: NetworkStoreOptions,
    requests: HashMap<String, CapturedRequest>,
    request_order: Vec<String>,
    journal: Vec<NetworkStoreEvent>,
    completed: Vec<String>,
    listeners: Vec<Box<dyn Fn(&NetworkStoreEvent) + Send>>,
    journal_bytes: usize,
}

impl NetworkStore {
    pub fn new(options: NetworkStoreOptions) -> Self {
        Self {
            options,
            requests: HashMap::new(),
            request_order: Vec::new(),
            journal: Vec::new(),
            completed: Vec::new(),
            listeners: Vec::new(),
            journal_bytes: 0,
        }
    }

    /// Read retained request lifecycle events in observation order.
    pub fn replay(&self) -> &[NetworkStoreEvent] {
        &self.journal
    }

    /// Subscribe to live request changes and eviction.
    pub fn subscribe(&mut self, listener: Box<dyn Fn(&NetworkStoreEvent) + Send>) -> usize {
        self.listeners.push(listener);
        self.listeners.len() - 1
    }

    /// Read one retained request body.
    pub fn request_body(&self, request_id: &str) -> Result<CapturedNetworkBody, String> {
        let request = self.request_by_id(request_id)?;
        Ok(body(
            &request.request_body,
            request.request_body_truncated,
            request.request_capture_error.as_deref(),
            request.completed,
        ))
    }

    /// Read one retained response body after response headers have arrived.
    pub fn response_body(&self, request_id: &str) -> Result<CapturedNetworkBody, String> {
        let request = self.request_by_id(request_id)?;
        if !request.response_seen {
            return Err("response headers have not arrived".to_owned());
        }
        Ok(body(
            &request.response_body,
            request.response_body_truncated,
            request.response_capture_error.as_deref(),
            request.completed,
        ))
    }

    /// Release subscribers and all retained request data.
    pub fn dispose(&mut self) {
        self.listeners.clear();
        self.requests.clear();
        self.request_order.clear();
        self.journal.clear();
        self.completed.clear();
        self.journal_bytes = 0;
    }

    fn ingest(
        &mut self,
        source: &InspectorSourceDescriptor,
        record: &IngestedInspectorRecord,
    ) -> Result<(), String> {
        let payload = record
            .payload
            .as_object()
            .ok_or_else(|| "fetch payload must be an object".to_owned())?;
        let local_id = string_field(payload, "requestId")?;
        let key = format!("{}:{}:{local_id}", source.source_id, source.generation);
        let timestamp_ms = source.time_origin_ms + record.monotonic_ms;
        match record.topic.as_str() {
            "fetch/start" => {
                if self.requests.contains_key(&key) {
                    return Err("fetch observation reused an active request id".to_owned());
                }
                let request = CapturedRequest {
                    key: key.clone(),
                    request_id: key.clone(),
                    source_id: source.source_id.to_string(),
                    request_body: Vec::new(),
                    response_body: Vec::new(),
                    request_body_bytes: 0,
                    response_body_bytes: 0,
                    request_body_truncated: false,
                    response_body_truncated: false,
                    request_capture_error: None,
                    response_capture_error: None,
                    response_seen: false,
                    completed: false,
                    event_source_parser: None,
                    next_event_source_id: 0,
                };
                self.requests.insert(key.clone(), request);
                self.request_order.push(key.clone());
                self.publish(NetworkStoreEvent::RequestStarted {
                    request_key: key.clone(),
                    request_id: key,
                    timestamp_ms,
                    wall_time_ms: number_field(payload, "wallTimeMs")?,
                    url: string_field(payload, "url")?,
                    method: string_field(payload, "method")?,
                    headers: header_field(payload, "headers")?,
                    has_body: boolean_field(payload, "hasBody")?,
                });
                self.enforce_retention();
                Ok(())
            }
            "fetch/request-body-chunk" => {
                let data = string_field(payload, "data")?;
                self.append_body(&key, BodySide::Request, data).map(|_| ())
            }
            "fetch/request-body-end" => {
                let Some(request) = self.requests.get_mut(&key) else {
                    return Ok(());
                };
                request.request_body_truncated |= boolean_field(payload, "truncated")?;
                if let Some(error) = optional_string_field(payload, "captureError")? {
                    request.request_capture_error = Some(error);
                }
                Ok(())
            }
            "fetch/response" => {
                let mime_type = string_field(payload, "mimeType")?.to_lowercase();
                let url = string_field(payload, "url")?;
                let status = number_field(payload, "status")?;
                let status_text = string_field(payload, "statusText")?;
                let headers = header_field(payload, "headers")?;
                let Some(request) = self.requests.get_mut(&key) else {
                    return Ok(());
                };
                request.response_seen = true;
                request.event_source_parser =
                    (mime_type == "text/event-stream").then(InspectorEventSourceParser::new);
                let request_id = request.request_id.clone();
                self.publish(NetworkStoreEvent::ResponseReceived {
                    request_key: key,
                    request_id,
                    timestamp_ms,
                    url,
                    status,
                    status_text,
                    headers,
                    mime_type,
                });
                Ok(())
            }
            "fetch/response-body-chunk" => {
                let data = string_field(payload, "data")?;
                let Some(bytes) = self.append_body(&key, BodySide::Response, data.clone())? else {
                    return Ok(());
                };
                let mut events = Vec::new();
                let (request_id, byte_length) = {
                    let Some(request) = self.requests.get_mut(&key) else {
                        return Ok(());
                    };
                    if let Some(parser) = &mut request.event_source_parser {
                        for message in parser.push(&bytes) {
                            request.next_event_source_id += 1;
                            events.push(NetworkStoreEvent::EventSourceMessage {
                                request_key: key.clone(),
                                request_id: request.request_id.clone(),
                                timestamp_ms,
                                event_name: message.event_name,
                                event_id: request.next_event_source_id.to_string(),
                                data: message.data,
                            });
                        }
                    }
                    (request.request_id.clone(), bytes.len())
                };
                for event in events {
                    self.publish(event);
                }
                self.emit(NetworkStoreEvent::ResponseData {
                    request_key: key,
                    request_id,
                    timestamp_ms,
                    data,
                    byte_length,
                });
                Ok(())
            }
            "fetch/end" => {
                let truncated_field = boolean_field(payload, "responseBodyTruncated")?;
                let capture_error = optional_string_field(payload, "responseCaptureError")?;
                let Some(request) = self.requests.get_mut(&key) else {
                    return Ok(());
                };
                request.response_body_truncated |= truncated_field;
                if let Some(error) = capture_error {
                    request.response_capture_error = Some(error);
                }
                let event = NetworkStoreEvent::RequestFinished {
                    request_key: key.clone(),
                    request_id: request.request_id.clone(),
                    timestamp_ms,
                    encoded_data_length: request.response_body_bytes,
                    truncated: request.response_body_truncated,
                };
                self.complete(&key, event);
                Ok(())
            }
            "fetch/error" => {
                let error_text = string_field(payload, "message")?;
                let canceled = boolean_field(payload, "canceled")?;
                let Some(request) = self.requests.get_mut(&key) else {
                    return Ok(());
                };
                if request.completed {
                    return Ok(());
                }
                if request.response_seen {
                    request.response_body_truncated = true;
                    request.response_capture_error = Some(error_text.clone());
                }
                let event = NetworkStoreEvent::RequestFailed {
                    request_key: key.clone(),
                    request_id: request.request_id.clone(),
                    timestamp_ms,
                    error_text,
                    canceled,
                };
                self.complete(&key, event);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn append_body(
        &mut self,
        key: &str,
        side: BodySide,
        encoded: String,
    ) -> Result<Option<Vec<u8>>, String> {
        if !self.requests.contains_key(key) {
            return Ok(None);
        }
        let bytes = decode_canonical_base64(&encoded)?;
        self.evict_completed_for(bytes.len(), key);
        let retain_len = self
            .options
            .max_journal_bytes
            .saturating_sub(self.journal_bytes)
            .min(bytes.len());
        let retained = bytes[..retain_len].to_vec();
        let Some(request) = self.requests.get_mut(key) else {
            return Ok(None);
        };
        match side {
            BodySide::Request => {
                if !retained.is_empty() {
                    request.request_body.push(retained);
                }
                request.request_body_bytes += retain_len;
                request.request_body_truncated |= retain_len < bytes.len();
            }
            BodySide::Response => {
                if !retained.is_empty() {
                    request.response_body.push(retained);
                }
                request.response_body_bytes += retain_len;
                request.response_body_truncated |= retain_len < bytes.len();
            }
        }
        self.journal_bytes += retain_len;
        self.enforce_retention();
        Ok(Some(bytes))
    }

    fn complete(&mut self, key: &str, event: NetworkStoreEvent) {
        let already_completed = self
            .requests
            .get(key)
            .is_none_or(|request| request.completed);
        if already_completed {
            return;
        }
        if let Some(request) = self.requests.get_mut(key) {
            request.completed = true;
        }
        self.publish(event);
        self.completed.push(key.to_owned());
        self.enforce_retention();
    }

    fn publish(&mut self, event: NetworkStoreEvent) {
        if event.journalable() {
            self.journal.push(event.clone());
        }
        self.emit(event);
    }

    fn emit(&self, event: NetworkStoreEvent) {
        for listener in &self.listeners {
            listener(&event);
        }
    }

    fn enforce_retention(&mut self) {
        while self.requests.len() > self.options.max_retained_requests
            || self.journal_bytes > self.options.max_journal_bytes
        {
            let key = self
                .completed
                .first()
                .cloned()
                .or_else(|| self.request_order.first().cloned());
            let Some(key) = key else { break };
            if self.completed.first() == Some(&key) {
                self.completed.remove(0);
            }
            let Some((request_key, request_id, was_completed)) =
                self.requests.get(&key).map(|request| {
                    (
                        request.key.clone(),
                        request.request_id.clone(),
                        request.completed,
                    )
                })
            else {
                continue;
            };
            if !was_completed {
                if let Some(mutable) = self.requests.get_mut(&key) {
                    mutable.completed = true;
                }
                self.publish(NetworkStoreEvent::RequestFailed {
                    request_key,
                    request_id,
                    timestamp_ms: now_ms(),
                    error_text: "Inspector retained-request limit exceeded".to_owned(),
                    canceled: true,
                });
            }
            self.evict(&key);
        }
    }

    fn evict_completed_for(&mut self, bytes: usize, protected_key: &str) {
        while self.journal_bytes + bytes > self.options.max_journal_bytes {
            let Some(index) = self.completed.iter().position(|key| key != protected_key) else {
                return;
            };
            let key = self.completed.remove(index);
            self.evict(&key);
        }
    }

    fn evict(&mut self, key: &str) {
        let Some(request) = self.requests.remove(key) else {
            return;
        };
        self.request_order.retain(|candidate| candidate != key);
        self.completed.retain(|candidate| candidate != key);
        self.journal_bytes = self
            .journal_bytes
            .saturating_sub(request.request_body_bytes + request.response_body_bytes);
        self.journal
            .retain(|event| event.request_key() != Some(request.key.as_str()));
        self.emit(NetworkStoreEvent::RequestEvicted {
            request_key: request.key,
        });
    }

    fn request_by_id(&self, request_id: &str) -> Result<&CapturedRequest, String> {
        self.requests
            .values()
            .find(|candidate| candidate.request_id == request_id)
            .ok_or_else(|| format!("No resource with given identifier: {request_id}"))
    }
}

impl InspectorRecordConsumer for NetworkStore {
    fn topics(&self) -> HashSet<String> {
        FETCH_TOPICS
            .iter()
            .map(|topic| (*topic).to_owned())
            .collect()
    }

    fn replace(&mut self, source: &InspectorSourceDescriptor, records: &[IngestedInspectorRecord]) {
        self.close(source, "source state replaced");
        self.append(source, records);
    }

    fn append(&mut self, source: &InspectorSourceDescriptor, records: &[IngestedInspectorRecord]) {
        for record in records {
            if !FETCH_TOPICS.contains(&record.topic.as_str()) {
                continue;
            }
            // A malformed domain payload loses only that observation; later records remain useful.
            let _ = self.ingest(source, record);
        }
    }

    fn close(&mut self, source: &InspectorSourceDescriptor, reason: &str) {
        let keys: Vec<String> = self
            .requests
            .values()
            .filter(|request| request.source_id == source.source_id.as_str() && !request.completed)
            .map(|request| request.key.clone())
            .collect();
        for key in keys {
            if let Some(request) = self.requests.get_mut(&key) {
                request.completed = true;
            }
            let Some(request) = self.requests.get(&key) else {
                continue;
            };
            self.publish(NetworkStoreEvent::RequestFailed {
                request_key: request.key.clone(),
                request_id: request.request_id.clone(),
                timestamp_ms: now_ms(),
                error_text: reason.to_owned(),
                canceled: true,
            });
            self.completed.push(key);
        }
        self.enforce_retention();
    }
}

#[derive(Clone, Copy)]
enum BodySide {
    Request,
    Response,
}

fn body(
    chunks: &[Vec<u8>],
    truncated: bool,
    capture_error: Option<&str>,
    complete: bool,
) -> CapturedNetworkBody {
    CapturedNetworkBody {
        bytes: chunks.concat(),
        truncated,
        capture_error: capture_error.map(str::to_owned),
        complete,
    }
}

fn decode_canonical_base64(value: &str) -> Result<Vec<u8>, String> {
    if value.is_empty() || value.len() % 4 != 0 {
        return Err("fetch payload body chunk must be canonical base64".to_owned());
    }
    let mut output = Vec::with_capacity(value.len() / 4 * 3);
    let mut saw_padding = false;
    for (group_index, group) in value.as_bytes().chunks(4).enumerate() {
        let mut values = [0u8; 4];
        let mut padding = 0usize;
        for (index, byte) in group.iter().enumerate() {
            match byte {
                b'A'..=b'Z' => values[index] = byte - b'A',
                b'a'..=b'z' => values[index] = byte - b'a' + 26,
                b'0'..=b'9' => values[index] = byte - b'0' + 52,
                b'+' => values[index] = 62,
                b'/' => values[index] = 63,
                b'=' if index >= 2 => {
                    padding += 1;
                    saw_padding = true;
                    values[index] = 0;
                }
                _ => return Err("fetch payload body chunk must be canonical base64".to_owned()),
            }
        }
        if padding > 2 || (padding > 0 && group_index != value.len() / 4 - 1) {
            return Err("fetch payload body chunk must be canonical base64".to_owned());
        }
        if saw_padding && padding == 0 {
            return Err("fetch payload body chunk must be canonical base64".to_owned());
        }
        if padding == 2 && group[2] != b'=' {
            return Err("fetch payload body chunk must be canonical base64".to_owned());
        }
        output.push((values[0] << 2) | (values[1] >> 4));
        if padding < 2 {
            output.push((values[1] << 4) | (values[2] >> 2));
        }
        if padding < 1 {
            output.push((values[2] << 6) | values[3]);
        }
    }
    // Reject non-canonical trailing bits and non-minimal padding by round-tripping.
    if encode_base64(&output) != value {
        return Err("fetch payload body chunk must be canonical base64".to_owned());
    }
    Ok(output)
}

fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = chunk.get(1).copied().unwrap_or(0);
        let c = chunk.get(2).copied().unwrap_or(0);
        out.push(ALPHABET[(a >> 2) as usize] as char);
        out.push(ALPHABET[((a << 4) | (b >> 4)) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[((b << 2) | (c >> 6)) as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(c & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn string_field(value: &serde_json::Map<String, Value>, name: &str) -> Result<String, String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("fetch payload {name} must be a string"))
}

fn optional_string_field(
    value: &serde_json::Map<String, Value>,
    name: &str,
) -> Result<Option<String>, String> {
    match value.get(name) {
        None => Ok(None),
        Some(field) => field
            .as_str()
            .map(|text| Some(text.to_owned()))
            .ok_or_else(|| format!("fetch payload {name} must be a string")),
    }
}

fn number_field(value: &serde_json::Map<String, Value>, name: &str) -> Result<f64, String> {
    value
        .get(name)
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("fetch payload {name} must be finite"))
}

fn boolean_field(value: &serde_json::Map<String, Value>, name: &str) -> Result<bool, String> {
    value
        .get(name)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("fetch payload {name} must be boolean"))
}

fn header_field(
    value: &serde_json::Map<String, Value>,
    name: &str,
) -> Result<Vec<InspectorHeader>, String> {
    let entries = value
        .get(name)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("fetch payload {name} must be a header list"))?;
    let mut headers = Vec::with_capacity(entries.len());
    for entry in entries {
        let pair = entry
            .as_array()
            .filter(|pair| pair.len() == 2)
            .ok_or_else(|| format!("fetch payload {name} contains an invalid header"))?;
        let name = pair[0]
            .as_str()
            .ok_or_else(|| format!("fetch payload {name} contains an invalid header"))?;
        let value = pair[1]
            .as_str()
            .ok_or_else(|| format!("fetch payload {name} contains an invalid header"))?;
        headers.push((name.to_owned(), value.to_owned()));
    }
    Ok(headers)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::{decode_canonical_base64, encode_base64};

    #[test]
    fn canonical_base64_round_trips() {
        for bytes in [b"a".as_slice(), b"ab", b"abc", b"hello world"] {
            let encoded = encode_base64(bytes);
            assert_eq!(decode_canonical_base64(&encoded).unwrap(), bytes);
        }
        assert!(decode_canonical_base64("YQ").is_err());
        assert!(decode_canonical_base64("YQ==").is_ok());
    }
}
