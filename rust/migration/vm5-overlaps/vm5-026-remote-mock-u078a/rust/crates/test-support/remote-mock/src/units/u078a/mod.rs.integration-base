//! Endpoint-named mock for Typert Remote traffic: unary answers, scripted
//! streams, carrier logs, and explicit installation facades.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::Value as JsonValue;

pub fn ok(value: JsonValue) -> Result<JsonValue, RemoteMockError> {
    Ok(value)
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteMockError(pub String);

impl std::fmt::Display for RemoteMockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for RemoteMockError {}

#[derive(Debug, Clone, PartialEq)]
pub struct LoggedCall {
    pub endpoint: String,
    pub payload: JsonValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LoggedMiss {
    pub endpoint: String,
    pub payload: JsonValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LoggedStream {
    pub endpoint: String,
    pub payload: JsonValue,
    pub frames: usize,
}

#[derive(Debug, Default, Clone)]
pub struct MockLog {
    pub calls: Vec<LoggedCall>,
    pub misses: Vec<LoggedMiss>,
    pub streams: Vec<LoggedStream>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamFrame {
    Value(JsonValue),
    Error(String),
    Close,
}

pub fn frames(frames: Vec<StreamFrame>) -> StreamScript {
    StreamScript {
        frames: VecDeque::from(frames),
    }
}

pub fn stream_method(namespace: &str, method: &str) -> String {
    endpoint_key(namespace, method)
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamScript {
    pub frames: VecDeque<StreamFrame>,
}

impl StreamScript {
    pub fn values(values: impl IntoIterator<Item = JsonValue>) -> Self {
        let mut frames: VecDeque<_> = values.into_iter().map(StreamFrame::Value).collect();
        frames.push_back(StreamFrame::Close);
        Self { frames }
    }
}

/// Live stream handle. Tests use `open_streams` to assert scripts were not left open.
pub struct MockClientStream {
    frames: VecDeque<StreamFrame>,
    closed: bool,
}

impl MockClientStream {
    pub fn next(&mut self) -> Option<Result<JsonValue, RemoteMockError>> {
        match self.frames.pop_front()? {
            StreamFrame::Value(value) => Some(Ok(value)),
            StreamFrame::Error(message) => {
                self.closed = true;
                Some(Err(RemoteMockError(message)))
            }
            StreamFrame::Close => {
                self.closed = true;
                None
            }
        }
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.frames.clear();
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

#[derive(Clone)]
pub struct StreamHandle {
    inner: Arc<Mutex<MockClientStream>>,
}

impl StreamHandle {
    pub fn next(&self) -> Option<Result<JsonValue, RemoteMockError>> {
        self.inner.lock().unwrap().next()
    }

    pub fn close(&self) {
        self.inner.lock().unwrap().close();
    }
}

pub fn stream_handle(stream: MockClientStream) -> StreamHandle {
    StreamHandle {
        inner: Arc::new(Mutex::new(stream)),
    }
}

#[derive(Debug, Default, Clone)]
pub struct OpenStreams {
    endpoints: HashSet<String>,
}

impl OpenStreams {
    pub fn insert(&mut self, endpoint: String) {
        self.endpoints.insert(endpoint);
    }
    pub fn remove(&mut self, endpoint: &str) {
        self.endpoints.remove(endpoint);
    }
    pub fn is_empty(&self) -> bool {
        self.endpoints.is_empty()
    }
}

pub type UnaryRuleFn = Arc<dyn Fn(JsonValue) -> Result<JsonValue, RemoteMockError> + Send + Sync>;

#[derive(Clone)]
pub enum UnaryRule {
    Value(Result<JsonValue, RemoteMockError>),
    Function(UnaryRuleFn),
}

#[derive(Default)]
pub struct RemoteTable {
    unary: HashMap<String, UnaryRule>,
    streams: HashMap<String, VecDeque<StreamScript>>,
}

impl RemoteTable {
    pub fn unary_value(&mut self, endpoint: impl Into<String>, value: JsonValue) {
        self.unary
            .insert(endpoint.into(), UnaryRule::Value(Ok(value)));
    }

    pub fn unary_error(&mut self, endpoint: impl Into<String>, message: impl Into<String>) {
        self.unary.insert(
            endpoint.into(),
            UnaryRule::Value(Err(RemoteMockError(message.into()))),
        );
    }

    pub fn unary_fn(&mut self, endpoint: impl Into<String>, rule: UnaryRuleFn) {
        self.unary
            .insert(endpoint.into(), UnaryRule::Function(rule));
    }

    pub fn stream(&mut self, endpoint: impl Into<String>, script: StreamScript) {
        self.streams
            .entry(endpoint.into())
            .or_default()
            .push_back(script);
    }
}

#[derive(Debug, Clone, Default)]
pub struct RemoteMockOptions {
    pub allow_missing: bool,
}

/// Endpoint-keyed mock. Endpoint names are `<namespace>/<method>` and values are
/// deliberately opaque JSON so the mock stays transport-neutral.
pub struct RemoteMock {
    table: RemoteTable,
    pub log: MockLog,
    options: RemoteMockOptions,
    open: OpenStreams,
}

fn endpoint_key(namespace: &str, method: &str) -> String {
    format!("{namespace}/{method}")
}

impl RemoteMock {
    pub fn new(options: RemoteMockOptions) -> Self {
        Self {
            table: RemoteTable::default(),
            log: MockLog::default(),
            options,
            open: OpenStreams::default(),
        }
    }

    pub fn table(&mut self) -> &mut RemoteTable {
        &mut self.table
    }

    pub fn call(
        &mut self,
        namespace: &str,
        method: &str,
        payload: JsonValue,
    ) -> Result<JsonValue, RemoteMockError> {
        let endpoint = endpoint_key(namespace, method);
        let Some(rule) = self.table.unary.get(&endpoint).cloned() else {
            self.log.misses.push(LoggedMiss {
                endpoint: endpoint.clone(),
                payload,
            });
            return if self.options.allow_missing {
                Ok(JsonValue::Null)
            } else {
                Err(RemoteMockError(format!(
                    "mock remote has no unary endpoint {endpoint}"
                )))
            };
        };
        let result = match rule {
            UnaryRule::Value(value) => value,
            UnaryRule::Function(function) => function(payload.clone()),
        };
        if result.is_ok() {
            self.log.calls.push(LoggedCall { endpoint, payload });
        }
        result
    }

    pub fn open_stream(
        &mut self,
        namespace: &str,
        method: &str,
        payload: JsonValue,
    ) -> Result<StreamHandle, RemoteMockError> {
        let endpoint = endpoint_key(namespace, method);
        let Some(script) = self
            .table
            .streams
            .get_mut(&endpoint)
            .and_then(VecDeque::pop_front)
        else {
            self.log.misses.push(LoggedMiss {
                endpoint: endpoint.clone(),
                payload,
            });
            return Err(RemoteMockError(format!(
                "mock remote has no scripted stream endpoint {endpoint}"
            )));
        };
        let frames_count = script.frames.len();
        self.log.streams.push(LoggedStream {
            endpoint: endpoint.clone(),
            payload,
            frames: frames_count,
        });
        self.open.insert(endpoint.clone());
        Ok(stream_handle(MockClientStream {
            frames: script.frames,
            closed: false,
        }))
    }

    pub fn assert_no_open_streams(&self) -> Result<(), RemoteMockError> {
        if self.open.is_empty() {
            Ok(())
        } else {
            Err(RemoteMockError(format!(
                "mock remote streams remain open: {}",
                self.open
                    .endpoints
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
    }
}

/// Carrier-face facade accepted by connection tests. It records installation and
/// forwards calls to its mock without owning test lifecycle.
pub struct MockedRemote {
    pub mock: RemoteMock,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn unary_rules_log_hits_and_misses() {
        let mut mock = RemoteMock::new(RemoteMockOptions::default());
        mock.table().unary_value("a/b", json!({"ok": true}));
        assert_eq!(mock.call("a", "b", json!(1)).unwrap(), json!({"ok": true}));
        assert!(mock.call("a", "missing", json!(null)).is_err());
        assert_eq!(mock.log.calls.len(), 1);
        assert_eq!(mock.log.misses.len(), 1);
    }

    #[test]
    fn streams_play_values_then_close() {
        let mut mock = RemoteMock::new(RemoteMockOptions::default());
        mock.table()
            .stream("a/s", StreamScript::values([json!(1), json!(2)]));
        let stream = mock.open_stream("a", "s", json!(null)).unwrap();
        assert_eq!(stream.next().unwrap().unwrap(), json!(1));
        assert_eq!(stream.next().unwrap().unwrap(), json!(2));
        assert!(stream.next().is_none());
    }
}
