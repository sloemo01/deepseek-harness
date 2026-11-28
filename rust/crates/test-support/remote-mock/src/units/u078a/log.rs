//! What a `RemoteMock` saw: answered calls, opened streams, and requests without a rule.

use std::sync::{Arc, Mutex};

use super::value::DynamicValue;

/// Lifecycle of one unary call entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoggedCallState {
    Pending,
    Answered,
    Failed,
}

impl LoggedCallState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Answered => "answered",
            Self::Failed => "failed",
        }
    }
}

/// Lifecycle of one stream-open entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoggedStreamState {
    Open,
    Ended,
    Failed,
    Cancelled,
}

impl LoggedStreamState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Ended => "ended",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One unary call, logged when its rule is selected and settled when the rule does.
#[derive(Clone, Debug, PartialEq)]
pub struct LoggedCall {
    pub endpoint: String,
    /// Positional args as the caller passed them.
    pub args: Vec<DynamicValue>,
    /// `pending` until the rule settles, then `answered` or `failed`.
    pub state: LoggedCallState,
    /// The answer once `answered`, the thrown error once `failed`.
    pub result: DynamicValue,
    /// Global order across calls and stream opens.
    pub seq: u64,
}

/// One stream open and its current state.
#[derive(Clone, Debug, PartialEq)]
pub struct LoggedStream {
    pub endpoint: String,
    /// Positional args the stream was opened with.
    pub args: Vec<DynamicValue>,
    pub state: LoggedStreamState,
    /// Items delivered to the consumer so far.
    pub pushed: u64,
    /// Global order across calls and stream opens.
    pub seq: u64,
}

/// One request that found no rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedMiss {
    pub endpoint: String,
    pub mode: LoggedMissMode,
}

/// How an unmatched endpoint was requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoggedMissMode {
    Unary,
    Stream,
}

impl LoggedMissMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unary => "unary",
            Self::Stream => "stream",
        }
    }
}

/// Read side of the mock log.
pub trait MockLog {
    /// Unary calls, oldest first, optionally restricted to one endpoint.
    fn calls(&self, endpoint: Option<&str>) -> Vec<LoggedCall>;
    /// Stream opens, oldest first, optionally restricted to one endpoint.
    fn streams(&self, endpoint: Option<&str>) -> Vec<LoggedStream>;
    /// First positional arg of calls and stream opens in global order.
    fn requests(&self, endpoint: Option<&str>) -> Vec<DynamicValue>;
    /// Requests that found no rule, oldest first.
    fn unmatched(&self) -> Vec<LoggedMiss>;
}

/// Shared mutable unary record updated by the dispatcher.
#[derive(Clone)]
pub(crate) struct CallRecord {
    inner: Arc<Mutex<LoggedCall>>,
}

impl CallRecord {
    pub(crate) fn snapshot(&self) -> LoggedCall {
        self.inner.lock().expect("call log mutex poisoned").clone()
    }

    pub(crate) fn answer(&self, result: DynamicValue) {
        let mut entry = self.inner.lock().expect("call log mutex poisoned");
        entry.result = result;
        entry.state = LoggedCallState::Answered;
    }

    pub(crate) fn fail(&self, error: DynamicValue) {
        let mut entry = self.inner.lock().expect("call log mutex poisoned");
        entry.result = error;
        entry.state = LoggedCallState::Failed;
    }
}

/// Shared mutable stream record updated by the live stream.
#[derive(Clone)]
pub(crate) struct StreamRecord {
    inner: Arc<Mutex<LoggedStream>>,
}

impl StreamRecord {
    pub(crate) fn snapshot(&self) -> LoggedStream {
        self.inner
            .lock()
            .expect("stream log mutex poisoned")
            .clone()
    }

    pub(crate) fn endpoint(&self) -> String {
        self.inner
            .lock()
            .expect("stream log mutex poisoned")
            .endpoint
            .clone()
    }

    pub(crate) fn args(&self) -> Vec<DynamicValue> {
        self.inner
            .lock()
            .expect("stream log mutex poisoned")
            .args
            .clone()
    }

    pub(crate) fn state(&self) -> LoggedStreamState {
        self.inner.lock().expect("stream log mutex poisoned").state
    }

    pub(crate) fn set_state(&self, state: LoggedStreamState) {
        self.inner.lock().expect("stream log mutex poisoned").state = state;
    }

    pub(crate) fn increment_pushed(&self) {
        self.inner.lock().expect("stream log mutex poisoned").pushed += 1;
    }
}

#[derive(Default)]
struct LogData {
    call_entries: Vec<CallRecord>,
    stream_entries: Vec<StreamRecord>,
    miss_entries: Vec<LoggedMiss>,
    seq: u64,
}

/// The mock's shared log store. Snapshot reads reflect the live state at the instant they are taken.
#[derive(Clone, Default)]
pub struct MockLogStore {
    data: Arc<Mutex<LogData>>,
}

impl MockLogStore {
    pub(crate) fn call(&self, endpoint: impl Into<String>, args: Vec<DynamicValue>) -> CallRecord {
        let mut data = self.data.lock().expect("mock log mutex poisoned");
        data.seq += 1;
        let record = CallRecord {
            inner: Arc::new(Mutex::new(LoggedCall {
                endpoint: endpoint.into(),
                args,
                state: LoggedCallState::Pending,
                result: DynamicValue::Undefined,
                seq: data.seq,
            })),
        };
        data.call_entries.push(record.clone());
        record
    }

    pub(crate) fn stream(
        &self,
        endpoint: impl Into<String>,
        args: Vec<DynamicValue>,
    ) -> StreamRecord {
        let mut data = self.data.lock().expect("mock log mutex poisoned");
        data.seq += 1;
        let record = StreamRecord {
            inner: Arc::new(Mutex::new(LoggedStream {
                endpoint: endpoint.into(),
                args,
                state: LoggedStreamState::Open,
                pushed: 0,
                seq: data.seq,
            })),
        };
        data.stream_entries.push(record.clone());
        record
    }

    pub(crate) fn miss(&self, endpoint: impl Into<String>, mode: LoggedMissMode) {
        self.data
            .lock()
            .expect("mock log mutex poisoned")
            .miss_entries
            .push(LoggedMiss {
                endpoint: endpoint.into(),
                mode,
            });
    }
}

impl MockLogStore {
    /// Unary calls, oldest first, optionally restricted to one endpoint.
    pub fn calls(&self, endpoint: Option<&str>) -> Vec<LoggedCall> {
        <Self as MockLog>::calls(self, endpoint)
    }

    /// Stream opens, oldest first, optionally restricted to one endpoint.
    pub fn streams(&self, endpoint: Option<&str>) -> Vec<LoggedStream> {
        <Self as MockLog>::streams(self, endpoint)
    }

    /// First positional arg of calls and stream opens in global order.
    pub fn requests(&self, endpoint: Option<&str>) -> Vec<DynamicValue> {
        <Self as MockLog>::requests(self, endpoint)
    }

    /// Requests that found no rule, oldest first.
    pub fn unmatched(&self) -> Vec<LoggedMiss> {
        <Self as MockLog>::unmatched(self)
    }
}

impl MockLog for MockLogStore {
    fn calls(&self, endpoint: Option<&str>) -> Vec<LoggedCall> {
        self.data
            .lock()
            .expect("mock log mutex poisoned")
            .call_entries
            .iter()
            .filter(|entry| {
                let snapshot = entry.snapshot();
                endpoint.is_none_or(|endpoint| snapshot.endpoint == endpoint)
            })
            .map(CallRecord::snapshot)
            .collect()
    }

    fn streams(&self, endpoint: Option<&str>) -> Vec<LoggedStream> {
        self.data
            .lock()
            .expect("mock log mutex poisoned")
            .stream_entries
            .iter()
            .filter(|entry| {
                let snapshot = entry.snapshot();
                endpoint.is_none_or(|endpoint| snapshot.endpoint == endpoint)
            })
            .map(StreamRecord::snapshot)
            .collect()
    }

    fn requests(&self, endpoint: Option<&str>) -> Vec<DynamicValue> {
        let mut entries = self
            .calls(endpoint)
            .into_iter()
            .map(|entry| (entry.seq, entry.endpoint, entry.args.first().cloned()))
            .chain(
                self.streams(endpoint)
                    .into_iter()
                    .map(|entry| (entry.seq, entry.endpoint, entry.args.first().cloned())),
            )
            .filter(|(_, entry_endpoint, _)| endpoint.is_some() || !entry_endpoint.starts_with('$'))
            .collect::<Vec<_>>();
        entries.sort_by_key(|(seq, _, _)| *seq);
        entries
            .into_iter()
            .map(|(_, _, request)| request.unwrap_or(DynamicValue::Undefined))
            .collect()
    }

    fn unmatched(&self) -> Vec<LoggedMiss> {
        self.data
            .lock()
            .expect("mock log mutex poisoned")
            .miss_entries
            .clone()
    }
}
