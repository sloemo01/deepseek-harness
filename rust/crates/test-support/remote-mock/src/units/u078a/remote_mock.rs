//! `RemoteMock`: endpoint defaults, native endpoint spies, live stream control,
//! the carrier face, and the request/outcome log.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll};

use dsh_prelude::futures::{FutureExt, future::join_all};
use dsh_prelude::tokio::sync::oneshot;

use super::log::{LoggedMissMode, LoggedStreamState, MockLogStore};
use super::streams::{
    BoxedStream, ClientStream, HandleUplink, MockClientStream, MockStream, RemoteStreamHandle,
    StreamScript, UplinkReader, stream_script,
};
use super::value::{AbortSignal, DynamicValue, MockError};

/// Future computing one unary answer.
pub type UnaryFuture =
    Pin<Box<dyn Future<Output = Result<DynamicValue, MockError>> + Send + 'static>>;

/// The value/future separation preserves JavaScript's synchronous-prefix and
/// pending-log behavior: invoking a rule produces an answer object before it is awaited.
pub enum UnaryAnswer {
    Ready(Result<DynamicValue, MockError>),
    Future(UnaryFuture),
}

impl std::fmt::Debug for UnaryAnswer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready(result) => formatter.debug_tuple("Ready").field(result).finish(),
            Self::Future(_) => formatter.write_str("Future"),
        }
    }
}

impl UnaryAnswer {
    pub fn value(value: DynamicValue) -> Self {
        Self::Ready(Ok(value))
    }

    pub fn failed(error: MockError) -> Self {
        Self::Ready(Err(error))
    }

    pub fn future<F>(future: F) -> Self
    where
        F: Future<Output = Result<DynamicValue, MockError>> + Send + 'static,
    {
        Self::Future(Box::pin(future))
    }

    pub async fn settle(self) -> Result<DynamicValue, MockError> {
        match self {
            Self::Ready(result) => result,
            Self::Future(future) => match AssertUnwindSafe(future).catch_unwind().await {
                Ok(result) => result,
                Err(panic) => Err(panic_error(panic)),
            },
        }
    }
}

fn panic_error(panic: Box<dyn std::any::Any + Send>) -> MockError {
    let message = if let Some(message) = panic.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = panic.downcast_ref::<String>() {
        message.clone()
    } else {
        "mock implementation panicked".to_string()
    };
    MockError::new(message)
}

/// Positional-argument unary handler. It may compute synchronously or return a future.
pub type UnaryRuleFn =
    Arc<dyn Fn(Vec<DynamicValue>) -> Result<UnaryAnswer, MockError> + Send + Sync + 'static>;

/// Endpoint default: either a verbatim value (including explicit undefined) or a positional handler.
#[derive(Clone)]
pub enum UnaryRule {
    Fixed(DynamicValue),
    Handler(UnaryRuleFn),
}

impl UnaryRule {
    pub fn value(value: impl Into<DynamicValue>) -> Self {
        Self::Fixed(value.into())
    }

    pub fn handler(rule: UnaryRuleFn) -> Self {
        Self::Handler(rule)
    }
}

/// Lift a synchronous positional handler into a unary rule.
pub fn unary_sync<F>(rule: F) -> UnaryRule
where
    F: Fn(Vec<DynamicValue>) -> Result<DynamicValue, MockError> + Send + Sync + 'static,
{
    UnaryRule::Handler(Arc::new(move |args| rule(args).map(UnaryAnswer::value)))
}

/// Lift an asynchronous positional handler into a unary rule.
pub fn unary_async<F, Fut>(rule: F) -> UnaryRule
where
    F: Fn(Vec<DynamicValue>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<DynamicValue, MockError>> + Send + 'static,
{
    UnaryRule::Handler(Arc::new(move |args| Ok(UnaryAnswer::future(rule(args)))))
}

/// Endpoint defaults loaded in bulk.
#[derive(Clone, Default)]
pub struct RemoteTable {
    pub unary: Vec<(String, UnaryRule)>,
    pub stream: Vec<(String, StreamScript)>,
    /// Endpoints declared as streams without a script.
    pub streams: Vec<String>,
}

impl RemoteTable {
    pub fn unary_entry(mut self, endpoint: impl Into<String>, rule: UnaryRule) -> Self {
        self.unary.push((endpoint.into(), rule));
        self
    }

    pub fn stream_entry(mut self, endpoint: impl Into<String>, script: StreamScript) -> Self {
        self.stream.push((endpoint.into(), script));
        self
    }

    pub fn declared_stream(mut self, endpoint: impl Into<String>) -> Self {
        self.streams.push(endpoint.into());
        self
    }
}

/// Host facts carried by the built-in `$events` ready frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostFacts {
    pub home: String,
}

/// Construction options.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteMockOptions {
    pub host: Option<HostFacts>,
}

/// Filter over the args a stream was opened with.
pub type StreamFilter = Arc<dyn Fn(&[DynamicValue]) -> bool + Send + Sync + 'static>;

#[derive(Clone)]
enum UnaryBehavior {
    Value(DynamicValue),
    Reject(MockError),
    Implementation(UnaryRuleFn),
}

struct EndpointMockInner {
    calls: Mutex<Vec<Vec<DynamicValue>>>,
    once: Mutex<VecDeque<UnaryBehavior>>,
    persistent: Mutex<Option<UnaryBehavior>>,
    default: UnaryRuleFn,
}

/// Native spy/mock for one unary endpoint. Identity is stable for the lifetime
/// of its owning `RemoteMock`, regardless of table replacement.
#[derive(Clone)]
pub struct EndpointMock {
    inner: Arc<EndpointMockInner>,
}

impl EndpointMock {
    fn new(default: UnaryRuleFn) -> Self {
        Self {
            inner: Arc::new(EndpointMockInner {
                calls: Mutex::new(Vec::new()),
                once: Mutex::new(VecDeque::new()),
                persistent: Mutex::new(None),
                default,
            }),
        }
    }

    /// Invoke the spy synchronously through implementation selection. A returned
    /// `UnaryAnswer` is independently awaitable, matching the JS promise boundary.
    pub fn invoke(&self, args: Vec<DynamicValue>) -> Result<UnaryAnswer, MockError> {
        self.inner
            .calls
            .lock()
            .expect("endpoint mock calls mutex poisoned")
            .push(args.clone());
        let behavior = {
            let mut once = self
                .inner
                .once
                .lock()
                .expect("endpoint mock once mutex poisoned");
            once.pop_front().or_else(|| {
                self.inner
                    .persistent
                    .lock()
                    .expect("endpoint mock behavior mutex poisoned")
                    .clone()
            })
        };
        catch_unwind(AssertUnwindSafe(|| match behavior {
            Some(UnaryBehavior::Value(value)) => Ok(UnaryAnswer::value(value)),
            Some(UnaryBehavior::Reject(error)) => {
                Ok(UnaryAnswer::future(async move { Err(error) }))
            }
            Some(UnaryBehavior::Implementation(rule)) => rule(args),
            None => (self.inner.default)(args),
        }))
        .unwrap_or_else(|panic| Err(panic_error(panic)))
    }

    /// Invoke and settle the answer.
    pub async fn call(&self, args: Vec<DynamicValue>) -> Result<DynamicValue, MockError> {
        self.invoke(args)?.settle().await
    }

    pub fn mock_calls(&self) -> Vec<Vec<DynamicValue>> {
        self.inner
            .calls
            .lock()
            .expect("endpoint mock calls mutex poisoned")
            .clone()
    }

    pub fn call_count(&self) -> usize {
        self.inner
            .calls
            .lock()
            .expect("endpoint mock calls mutex poisoned")
            .len()
    }

    pub fn mock_return_value_once(&self, value: impl Into<DynamicValue>) -> &Self {
        self.inner
            .once
            .lock()
            .expect("endpoint mock once mutex poisoned")
            .push_back(UnaryBehavior::Value(value.into()));
        self
    }

    pub fn mock_resolved_value_once(&self, value: impl Into<DynamicValue>) -> &Self {
        self.mock_return_value_once(value)
    }

    pub fn mock_rejected_value_once(&self, error: impl Into<MockError>) -> &Self {
        self.inner
            .once
            .lock()
            .expect("endpoint mock once mutex poisoned")
            .push_back(UnaryBehavior::Reject(error.into()));
        self
    }

    pub fn mock_return_value(&self, value: impl Into<DynamicValue>) -> &Self {
        *self
            .inner
            .persistent
            .lock()
            .expect("endpoint mock behavior mutex poisoned") =
            Some(UnaryBehavior::Value(value.into()));
        self
    }

    pub fn mock_resolved_value(&self, value: impl Into<DynamicValue>) -> &Self {
        self.mock_return_value(value)
    }

    pub fn mock_rejected_value(&self, error: impl Into<MockError>) -> &Self {
        *self
            .inner
            .persistent
            .lock()
            .expect("endpoint mock behavior mutex poisoned") =
            Some(UnaryBehavior::Reject(error.into()));
        self
    }

    pub fn mock_implementation(&self, implementation: UnaryRuleFn) -> &Self {
        *self
            .inner
            .persistent
            .lock()
            .expect("endpoint mock behavior mutex poisoned") =
            Some(UnaryBehavior::Implementation(implementation));
        self
    }

    pub fn mock_implementation_once(&self, implementation: UnaryRuleFn) -> &Self {
        self.inner
            .once
            .lock()
            .expect("endpoint mock once mutex poisoned")
            .push_back(UnaryBehavior::Implementation(implementation));
        self
    }

    /// Clear invocation history without clearing queued or persistent answers.
    pub fn mock_clear(&self) -> &Self {
        self.inner
            .calls
            .lock()
            .expect("endpoint mock calls mutex poisoned")
            .clear();
        self
    }

    /// Clear invocation history and all overrides, restoring the live default rule.
    pub fn mock_reset(&self) -> &Self {
        self.mock_clear();
        self.inner
            .once
            .lock()
            .expect("endpoint mock once mutex poisoned")
            .clear();
        *self
            .inner
            .persistent
            .lock()
            .expect("endpoint mock behavior mutex poisoned") = None;
        self
    }

    // JavaScript/vitest spelling aliases retained for migrated tests.
    #[allow(non_snake_case)]
    pub fn mockReturnValueOnce(&self, value: impl Into<DynamicValue>) -> &Self {
        self.mock_return_value_once(value)
    }
    #[allow(non_snake_case)]
    pub fn mockResolvedValueOnce(&self, value: impl Into<DynamicValue>) -> &Self {
        self.mock_resolved_value_once(value)
    }
    #[allow(non_snake_case)]
    pub fn mockRejectedValueOnce(&self, error: impl Into<MockError>) -> &Self {
        self.mock_rejected_value_once(error)
    }
    #[allow(non_snake_case)]
    pub fn mockReturnValue(&self, value: impl Into<DynamicValue>) -> &Self {
        self.mock_return_value(value)
    }
    #[allow(non_snake_case)]
    pub fn mockResolvedValue(&self, value: impl Into<DynamicValue>) -> &Self {
        self.mock_resolved_value(value)
    }
    #[allow(non_snake_case)]
    pub fn mockRejectedValue(&self, error: impl Into<MockError>) -> &Self {
        self.mock_rejected_value(error)
    }
    #[allow(non_snake_case)]
    pub fn mockImplementation(&self, implementation: UnaryRuleFn) -> &Self {
        self.mock_implementation(implementation)
    }
    #[allow(non_snake_case)]
    pub fn mockImplementationOnce(&self, implementation: UnaryRuleFn) -> &Self {
        self.mock_implementation_once(implementation)
    }
    #[allow(non_snake_case)]
    pub fn mockClear(&self) -> &Self {
        self.mock_clear()
    }
    #[allow(non_snake_case)]
    pub fn mockReset(&self) -> &Self {
        self.mock_reset()
    }
}

/// Native stream implementation override. The argument vector preserves the
/// generated method shape, including a trailing `DynamicValue::Signal` when supplied.
pub type StreamImplementation =
    Arc<dyn Fn(Vec<DynamicValue>) -> Result<ClientStream, MockError> + Send + Sync + 'static>;

/// Default stream implementation. The hidden carrier uplink is supplied only while
/// the default runs, so native overrides remain outside controlled-stream management.
type StreamDefaultImplementation = Arc<
    dyn Fn(Vec<DynamicValue>, Option<UplinkReader>) -> Result<ClientStream, MockError>
        + Send
        + Sync
        + 'static,
>;

#[derive(Clone)]
enum StreamBehavior {
    Handle(RemoteStreamHandle),
    Implementation(StreamImplementation),
}

struct StreamEndpointMockInner {
    calls: Mutex<Vec<Vec<DynamicValue>>>,
    once: Mutex<VecDeque<StreamBehavior>>,
    persistent: Mutex<Option<StreamBehavior>>,
    default: StreamDefaultImplementation,
}

/// Native spy/mock for one stream endpoint.
#[derive(Clone)]
pub struct StreamEndpointMock {
    inner: Arc<StreamEndpointMockInner>,
}

impl StreamEndpointMock {
    fn new(default: StreamDefaultImplementation) -> Self {
        Self {
            inner: Arc::new(StreamEndpointMockInner {
                calls: Mutex::new(Vec::new()),
                once: Mutex::new(VecDeque::new()),
                persistent: Mutex::new(None),
                default,
            }),
        }
    }

    pub fn invoke(&self, values: Vec<DynamicValue>) -> Result<ClientStream, MockError> {
        self.invoke_with_uplink(values, None)
    }

    pub(crate) fn invoke_with_uplink(
        &self,
        values: Vec<DynamicValue>,
        uplink: Option<UplinkReader>,
    ) -> Result<ClientStream, MockError> {
        self.inner
            .calls
            .lock()
            .expect("stream mock calls mutex poisoned")
            .push(values.clone());
        let behavior = {
            let mut once = self
                .inner
                .once
                .lock()
                .expect("stream mock once mutex poisoned");
            once.pop_front().or_else(|| {
                self.inner
                    .persistent
                    .lock()
                    .expect("stream mock behavior mutex poisoned")
                    .clone()
            })
        };
        catch_unwind(AssertUnwindSafe(|| match behavior {
            Some(StreamBehavior::Handle(handle)) => Ok(ClientStream::Passive(handle)),
            Some(StreamBehavior::Implementation(rule)) => rule(values),
            None => (self.inner.default)(values, uplink),
        }))
        .unwrap_or_else(|panic| Err(panic_error(panic)))
    }

    pub fn mock_calls(&self) -> Vec<Vec<DynamicValue>> {
        self.inner
            .calls
            .lock()
            .expect("stream mock calls mutex poisoned")
            .clone()
    }

    pub fn call_count(&self) -> usize {
        self.inner
            .calls
            .lock()
            .expect("stream mock calls mutex poisoned")
            .len()
    }

    pub fn mock_return_value_once(&self, handle: RemoteStreamHandle) -> &Self {
        self.inner
            .once
            .lock()
            .expect("stream mock once mutex poisoned")
            .push_back(StreamBehavior::Handle(handle));
        self
    }

    pub fn mock_return_value(&self, handle: RemoteStreamHandle) -> &Self {
        *self
            .inner
            .persistent
            .lock()
            .expect("stream mock behavior mutex poisoned") = Some(StreamBehavior::Handle(handle));
        self
    }

    pub fn mock_implementation(&self, implementation: StreamImplementation) -> &Self {
        *self
            .inner
            .persistent
            .lock()
            .expect("stream mock behavior mutex poisoned") =
            Some(StreamBehavior::Implementation(implementation));
        self
    }

    pub fn mock_implementation_once(&self, implementation: StreamImplementation) -> &Self {
        self.inner
            .once
            .lock()
            .expect("stream mock once mutex poisoned")
            .push_back(StreamBehavior::Implementation(implementation));
        self
    }

    pub fn mock_clear(&self) -> &Self {
        self.inner
            .calls
            .lock()
            .expect("stream mock calls mutex poisoned")
            .clear();
        self
    }

    pub fn mock_reset(&self) -> &Self {
        self.mock_clear();
        self.inner
            .once
            .lock()
            .expect("stream mock once mutex poisoned")
            .clear();
        *self
            .inner
            .persistent
            .lock()
            .expect("stream mock behavior mutex poisoned") = None;
        self
    }

    #[allow(non_snake_case)]
    pub fn mockReturnValueOnce(&self, handle: RemoteStreamHandle) -> &Self {
        self.mock_return_value_once(handle)
    }
    #[allow(non_snake_case)]
    pub fn mockReturnValue(&self, handle: RemoteStreamHandle) -> &Self {
        self.mock_return_value(handle)
    }
    #[allow(non_snake_case)]
    pub fn mockImplementation(&self, implementation: StreamImplementation) -> &Self {
        self.mock_implementation(implementation)
    }
    #[allow(non_snake_case)]
    pub fn mockImplementationOnce(&self, implementation: StreamImplementation) -> &Self {
        self.mock_implementation_once(implementation)
    }
    #[allow(non_snake_case)]
    pub fn mockClear(&self) -> &Self {
        self.mock_clear()
    }
    #[allow(non_snake_case)]
    pub fn mockReset(&self) -> &Self {
        self.mock_reset()
    }
}

/// Current native mock selected by invocation mode.
pub enum RemoteEndpointMock {
    Unary(EndpointMock),
    Stream(StreamEndpointMock),
}

/// Lazy namespace/method access facade. Accessed endpoint names feed `endpoints()`.
pub struct RemoteProxy {
    shared: Arc<Shared>,
}

impl RemoteProxy {
    pub fn method(&self, namespace: &str, method: &str) -> RemoteEndpointMock {
        let endpoint = format!("{namespace}/{method}");
        self.shared
            .accessed_endpoints
            .lock()
            .expect("remote proxy endpoint mutex poisoned")
            .insert(endpoint.clone());
        if mode_of_shared(&self.shared, &endpoint) == Some(EndpointMode::Stream) {
            RemoteEndpointMock::Stream(stream_mock(&self.shared, &endpoint))
        } else {
            RemoteEndpointMock::Unary(unary_mock(&self.shared, &endpoint))
        }
    }
}

/// TypeScript `MockedRemote` at Rust's dynamic boundary: the lazy namespace proxy itself.
pub type MockedRemote = RemoteProxy;

/// Cached namespace facade mirroring the first property access level of the TypeScript proxy.
pub struct RemoteNamespace {
    shared: Arc<Shared>,
    namespace: String,
}

impl RemoteNamespace {
    pub fn method(&self, method: &str) -> RemoteEndpointMock {
        RemoteProxy {
            shared: self.shared.clone(),
        }
        .method(&self.namespace, method)
    }
}

impl RemoteProxy {
    pub fn namespace(&self, namespace: &str) -> RemoteNamespace {
        RemoteNamespace {
            shared: self.shared.clone(),
            namespace: namespace.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointMode {
    Unary,
    Stream,
}

struct OpenWaiter {
    endpoint: String,
    count: usize,
    sender: oneshot::Sender<()>,
}

pub(crate) struct Shared {
    unary_defaults: Mutex<HashMap<String, UnaryRule>>,
    scripts: Mutex<HashMap<String, Option<StreamScript>>>,
    unary_mocks: Mutex<HashMap<String, EndpointMock>>,
    stream_mocks: Mutex<HashMap<String, StreamEndpointMock>>,
    accessed_endpoints: Mutex<HashSet<String>>,
    log_store: MockLogStore,
    live: Mutex<Vec<MockStream>>,
    open_waiters: Mutex<Vec<OpenWaiter>>,
}

impl Shared {
    fn new() -> Self {
        Self {
            unary_defaults: Mutex::new(HashMap::new()),
            scripts: Mutex::new(HashMap::new()),
            unary_mocks: Mutex::new(HashMap::new()),
            stream_mocks: Mutex::new(HashMap::new()),
            accessed_endpoints: Mutex::new(HashSet::new()),
            log_store: MockLogStore::default(),
            live: Mutex::new(Vec::new()),
            open_waiters: Mutex::new(Vec::new()),
        }
    }

    fn endpoints(&self) -> Vec<String> {
        let mut names = self
            .scripts
            .lock()
            .expect("stream table mutex poisoned")
            .keys()
            .cloned()
            .collect::<HashSet<_>>();
        names.extend(
            self.unary_defaults
                .lock()
                .expect("unary table mutex poisoned")
                .keys()
                .cloned(),
        );
        names.extend(
            self.accessed_endpoints
                .lock()
                .expect("remote proxy endpoint mutex poisoned")
                .iter()
                .cloned(),
        );
        let mut names = names.into_iter().collect::<Vec<_>>();
        names.sort();
        names
    }

    fn no_rule_message(&self, endpoint: &str) -> String {
        format!(
            "remote-mock: no rule for {endpoint}; registered: {}",
            self.endpoints().join(", ")
        )
    }

    fn unary_answer(
        &self,
        endpoint: &str,
        args: Vec<DynamicValue>,
    ) -> Result<UnaryAnswer, MockError> {
        let rule = {
            self.unary_defaults
                .lock()
                .expect("unary table mutex poisoned")
                .get(endpoint)
                .cloned()
        };
        let Some(rule) = rule else {
            self.log_store.miss(endpoint, LoggedMissMode::Unary);
            return Err(MockError::missing_unary_rule(
                self.no_rule_message(endpoint),
            ));
        };
        match rule {
            UnaryRule::Fixed(value) => Ok(UnaryAnswer::value(value)),
            UnaryRule::Handler(rule) => rule(args),
        }
    }

    fn open_script(
        &self,
        endpoint: &str,
        args: Vec<DynamicValue>,
        signal: AbortSignal,
        carrier_uplink: Option<UplinkReader>,
    ) -> Result<ClientStream, MockError> {
        let script = self
            .scripts
            .lock()
            .expect("stream table mutex poisoned")
            .get(endpoint)
            .cloned()
            .flatten();
        let Some(script) = script else {
            self.log_store.miss(endpoint, LoggedMissMode::Stream);
            return Err(MockError::new(self.no_rule_message(endpoint)));
        };

        let (uplink, owned) = match carrier_uplink {
            Some(carrier) => (carrier, None),
            None => {
                let owned = HandleUplink::new();
                (UplinkReader::owned(owned.clone()), Some(owned))
            }
        };
        let release_uplink = owned.clone();
        let record = self.log_store.stream(endpoint, args.clone());
        let stream = MockStream::new(record, signal, uplink, move || {
            if let Some(uplink) = &release_uplink {
                uplink.close();
            }
        });
        self.live
            .lock()
            .expect("live stream mutex poisoned")
            .push(stream.clone());
        self.wake_opened(endpoint);
        stream.run(script, args);
        Ok(ClientStream::Controlled(MockClientStream::new(
            stream, owned,
        )))
    }

    fn wake_opened(&self, endpoint: &str) {
        let opened = self.log_store.streams(Some(endpoint)).len();
        let mut ready = Vec::new();
        {
            let mut waiters = self
                .open_waiters
                .lock()
                .expect("open waiter mutex poisoned");
            let mut index = 0;
            while index < waiters.len() {
                if waiters[index].endpoint == endpoint && opened >= waiters[index].count {
                    ready.push(waiters.remove(index));
                } else {
                    index += 1;
                }
            }
        }
        for waiter in ready {
            let _ = waiter.sender.send(());
        }
    }

    fn matching(&self, endpoint: &str, where_filter: Option<&StreamFilter>) -> Vec<MockStream> {
        let mut live = self.live.lock().expect("live stream mutex poisoned");
        live.retain(|stream| stream.state() == LoggedStreamState::Open || stream.queued() > 0);
        live.iter()
            .filter(|stream| {
                stream.endpoint() == endpoint
                    && where_filter.is_none_or(|filter| filter(&stream.record_args()))
            })
            .cloned()
            .collect()
    }
}

fn mode_of_shared(shared: &Shared, endpoint: &str) -> Option<EndpointMode> {
    if shared
        .scripts
        .lock()
        .expect("stream table mutex poisoned")
        .contains_key(endpoint)
    {
        return Some(EndpointMode::Stream);
    }
    if shared
        .unary_defaults
        .lock()
        .expect("unary table mutex poisoned")
        .contains_key(endpoint)
    {
        return Some(EndpointMode::Unary);
    }
    None
}

fn unary_mock(shared: &Arc<Shared>, endpoint: &str) -> EndpointMock {
    let mut mocks = shared
        .unary_mocks
        .lock()
        .expect("unary mock mutex poisoned");
    if let Some(mock) = mocks.get(endpoint) {
        return mock.clone();
    }
    let endpoint_owned = endpoint.to_string();
    let weak = Arc::downgrade(shared);
    let default: UnaryRuleFn = Arc::new(move |args| {
        let Some(shared) = Weak::upgrade(&weak) else {
            return Err(MockError::new("remote-mock: mock was dropped"));
        };
        shared.unary_answer(&endpoint_owned, args)
    });
    let mock = EndpointMock::new(default);
    mocks.insert(endpoint.to_string(), mock.clone());
    mock
}

fn stream_mock(shared: &Arc<Shared>, endpoint: &str) -> StreamEndpointMock {
    let mut mocks = shared
        .stream_mocks
        .lock()
        .expect("stream mock mutex poisoned");
    if let Some(mock) = mocks.get(endpoint) {
        return mock.clone();
    }
    let endpoint_owned = endpoint.to_string();
    let weak = Arc::downgrade(shared);
    let default: StreamDefaultImplementation = Arc::new(move |mut values, carrier| {
        let Some(shared) = Weak::upgrade(&weak) else {
            return Err(MockError::new("remote-mock: mock was dropped"));
        };
        let signal = match values.last() {
            Some(DynamicValue::Signal(signal)) => {
                let signal = signal.clone();
                values.pop();
                signal
            }
            _ => AbortSignal::idle(),
        };
        shared.open_script(&endpoint_owned, values, signal, carrier)
    });
    let mock = StreamEndpointMock::new(default);
    mocks.insert(endpoint.to_string(), mock.clone());
    mock
}

/// Control and synchronization for streams opened by registered scripts.
pub struct OpenStreams {
    shared: Arc<Shared>,
}

impl OpenStreams {
    /// Push one item into every matching open stream; returns how many received it.
    pub fn push(
        &self,
        endpoint: &str,
        item: DynamicValue,
        where_filter: Option<StreamFilter>,
    ) -> usize {
        let targets = self
            .shared
            .matching(endpoint, where_filter.as_ref())
            .into_iter()
            .filter(|stream| stream.state() == LoggedStreamState::Open)
            .collect::<Vec<_>>();
        for stream in &targets {
            stream.push(item.clone());
        }
        targets.len()
    }

    /// End every matching open stream.
    pub fn end(&self, endpoint: &str, where_filter: Option<StreamFilter>) -> usize {
        let targets = self
            .shared
            .matching(endpoint, where_filter.as_ref())
            .into_iter()
            .filter(|stream| stream.state() == LoggedStreamState::Open)
            .collect::<Vec<_>>();
        for stream in &targets {
            stream.end();
        }
        targets.len()
    }

    /// Fail every matching open stream.
    pub fn fail(
        &self,
        endpoint: &str,
        error: MockError,
        where_filter: Option<StreamFilter>,
    ) -> usize {
        let targets = self
            .shared
            .matching(endpoint, where_filter.as_ref())
            .into_iter()
            .filter(|stream| stream.state() == LoggedStreamState::Open)
            .collect::<Vec<_>>();
        for stream in &targets {
            stream.fail(error.clone());
        }
        targets.len()
    }

    /// Resolve once scripts have opened `endpoint` at least `count` times in total.
    pub async fn opened(&self, endpoint: &str, count: usize) {
        if self.shared.log_store.streams(Some(endpoint)).len() >= count {
            return;
        }
        let receiver = {
            let (sender, receiver) = oneshot::channel();
            self.shared
                .open_waiters
                .lock()
                .expect("open waiter mutex poisoned")
                .push(OpenWaiter {
                    endpoint: endpoint.to_string(),
                    count,
                    sender,
                });
            receiver
        };
        // Close the check/register race: an open may have completed while the waiter was inserted.
        self.shared.wake_opened(endpoint);
        let _ = receiver.await;
    }

    /// Resolve once every matching stream is drained according to the source semantics.
    pub async fn drained(&self, endpoint: &str, where_filter: Option<StreamFilter>) {
        let streams = self.shared.matching(endpoint, where_filter.as_ref());
        join_all(streams.iter().map(|stream| stream.drained())).await;
    }
}

/// The Connection carrier face.
pub struct RpcCarrier {
    shared: Arc<Shared>,
}

impl RpcCarrier {
    /// Carrier unary call. Payloads carry `{ args }`; a call aborted by its signal rejects first.
    pub async fn call(
        &self,
        _channel: &str,
        endpoint: &str,
        payload: DynamicValue,
        mut signal: Option<AbortSignal>,
    ) -> Result<DynamicValue, MockError> {
        let args = args_of(endpoint, &payload)?;
        let mock = RemoteMock::from_shared(self.shared.clone());
        let mut pending = Box::pin(mock.dispatch(endpoint, args));
        // Poll once so synchronous invocation/registration side effects occur before an already-aborted signal wins.
        let completed = {
            let waker = dsh_prelude::futures::task::noop_waker_ref();
            let mut context = Context::from_waker(waker);
            match pending.as_mut().poll(&mut context) {
                Poll::Ready(result) => Some(result),
                Poll::Pending => None,
            }
        };

        match signal.as_mut() {
            None => match completed {
                Some(result) => result,
                None => pending.await,
            },
            Some(signal) => {
                if signal.aborted() {
                    return Err(abort_error(signal));
                }
                if let Some(result) = completed {
                    return result;
                }
                dsh_prelude::tokio::select! {
                    result = pending => result,
                    _ = signal.cancelled() => Err(abort_error(signal)),
                }
            }
        }
    }

    /// Carrier stream open, optionally carrying the carrier's uplink.
    pub fn open(
        &self,
        _channel: &str,
        endpoint: &str,
        payload: DynamicValue,
        signal: AbortSignal,
        uplink: Option<BoxedStream>,
    ) -> Result<ClientStream, MockError> {
        let args = args_of(endpoint, &payload)?;
        let mock = RemoteMock::from_shared(self.shared.clone());
        mock.open_with_uplink(endpoint, args, signal, uplink)
    }
}

/// Endpoint-named Remote mock. `dispatch` / `open` are the core; `rpc` exposes
/// the same core as the decoded carrier accepted by connection installers.
pub struct RemoteMock {
    pub(crate) shared: Arc<Shared>,
    /// Native endpoint mocks selected by namespace/method access.
    pub remote: RemoteProxy,
    /// Everything observed so far.
    pub log: MockLogStore,
    /// Control over streams opened by registered scripts.
    pub streams: OpenStreams,
    /// Connection carrier face.
    pub rpc: RpcCarrier,
}

impl Clone for RemoteMock {
    fn clone(&self) -> Self {
        Self::from_shared(self.shared.clone())
    }
}

impl RemoteMock {
    fn from_shared(shared: Arc<Shared>) -> Self {
        Self {
            remote: RemoteProxy {
                shared: shared.clone(),
            },
            log: shared.log_store.clone(),
            streams: OpenStreams {
                shared: shared.clone(),
            },
            rpc: RpcCarrier {
                shared: shared.clone(),
            },
            shared,
        }
    }

    /// Create a mock whose `$events` stream answers each open with one ready frame and stays open.
    pub fn create(options: RemoteMockOptions) -> Self {
        let mock = Self::from_shared(Arc::new(Shared::new()));
        let host = options.host.unwrap_or(HostFacts {
            home: "/home/mock".to_string(),
        });
        let generation = Arc::new(AtomicUsize::new(0));
        let script = stream_script(move |_args, stream| {
            let host = host.clone();
            let generation = generation.clone();
            async move {
                let current = generation.fetch_add(1, Ordering::SeqCst) + 1;
                stream.push(DynamicValue::object([
                    ("type", DynamicValue::from("ready")),
                    (
                        "clientId",
                        DynamicValue::from(format!("mock-client-{current}")),
                    ),
                    (
                        "host",
                        DynamicValue::object([("home", DynamicValue::from(host.home))]),
                    ),
                ]));
                Ok(())
            }
        });
        mock.set_stream("$events", script);
        mock
    }

    /// Create with the default host facts; equivalent to TypeScript `RemoteMock.create()`.
    pub fn create_default() -> Self {
        Self::create(RemoteMockOptions::default())
    }

    /// Set an endpoint's default unary rule in place.
    pub fn set_unary(&self, endpoint: impl Into<String>, rule: UnaryRule) -> &Self {
        self.shared
            .unary_defaults
            .lock()
            .expect("unary table mutex poisoned")
            .insert(endpoint.into(), rule);
        self
    }

    /// Builder form of [`RemoteMock::set_unary`].
    pub fn unary(self, endpoint: impl Into<String>, rule: UnaryRule) -> Self {
        self.set_unary(endpoint, rule);
        self
    }

    /// Register or replace a stream script in place.
    pub fn set_stream(&self, endpoint: impl Into<String>, script: StreamScript) -> &Self {
        self.shared
            .scripts
            .lock()
            .expect("stream table mutex poisoned")
            .insert(endpoint.into(), Some(script));
        self
    }

    /// Builder form of [`RemoteMock::set_stream`].
    pub fn stream(self, endpoint: impl Into<String>, script: StreamScript) -> Self {
        self.set_stream(endpoint, script);
        self
    }

    /// Declare an endpoint as a stream without replacing any existing script.
    pub fn declare_stream(&self, endpoint: impl Into<String>) -> &Self {
        let endpoint = endpoint.into();
        let mut scripts = self
            .shared
            .scripts
            .lock()
            .expect("stream table mutex poisoned");
        if !scripts.contains_key(&endpoint) {
            scripts.insert(endpoint, None);
        }
        drop(scripts);
        self
    }

    /// Register endpoint defaults without changing native mock overrides.
    pub fn load_in_place(&self, table: RemoteTable) -> &Self {
        for (endpoint, rule) in table.unary {
            self.set_unary(endpoint, rule);
        }
        for endpoint in table.streams {
            self.declare_stream(endpoint);
        }
        for (endpoint, script) in table.stream {
            self.set_stream(endpoint, script);
        }
        self
    }

    /// Builder form of [`RemoteMock::load_in_place`].
    pub fn load(self, table: RemoteTable) -> Self {
        self.load_in_place(table);
        self
    }

    /// Whether an endpoint is declared a stream or has a unary rule.
    pub fn mode_of(&self, endpoint: &str) -> Option<EndpointMode> {
        mode_of_shared(&self.shared, endpoint)
    }

    #[allow(non_snake_case)]
    /// TypeScript spelling alias for [`RemoteMock::mode_of`].
    pub fn modeOf(&self, endpoint: &str) -> Option<EndpointMode> {
        self.mode_of(endpoint)
    }

    /// Registered endpoints and accessed proxy methods, sorted.
    pub fn endpoints(&self) -> Vec<String> {
        self.shared.endpoints()
    }

    /// Answer one unary call with the registered rule's value, verbatim.
    pub async fn dispatch(
        &self,
        endpoint: &str,
        args: Vec<DynamicValue>,
    ) -> Result<DynamicValue, MockError> {
        let mock = unary_mock(&self.shared, endpoint);
        let answer = match mock.invoke(args.clone()) {
            Ok(answer) => answer,
            Err(error) if error.is_missing_unary_rule() => return Err(error),
            Err(error) => UnaryAnswer::failed(error),
        };
        let record = self.shared.log_store.call(endpoint, args);
        match answer.settle().await {
            Ok(value) => {
                record.answer(value.clone());
                Ok(value)
            }
            Err(error) => {
                record.fail(DynamicValue::from(error.clone()));
                Err(error)
            }
        }
    }

    /// Open a stream with no carrier uplink. The returned controlled handle owns its uplink.
    pub fn open(
        &self,
        endpoint: &str,
        args: Vec<DynamicValue>,
        signal: AbortSignal,
    ) -> Result<ClientStream, MockError> {
        self.open_with_uplink(endpoint, args, signal, None)
    }

    /// Open a stream, optionally reading the carrier-supplied uplink as `StreamHandle.uplink`.
    pub fn open_with_uplink(
        &self,
        endpoint: &str,
        args: Vec<DynamicValue>,
        signal: AbortSignal,
        uplink: Option<BoxedStream>,
    ) -> Result<ClientStream, MockError> {
        let uplink = uplink.map(UplinkReader::carrier);
        let mut values = args;
        values.push(DynamicValue::from(signal));
        stream_mock(&self.shared, endpoint).invoke_with_uplink(values, uplink)
    }

    /// Throw when any request found no rule, naming the endpoints and the registered ones.
    pub fn assert_no_unmatched(&self) -> Result<(), MockError> {
        let unmatched = self.log.unmatched();
        if unmatched.is_empty() {
            return Ok(());
        }
        let lines = unmatched
            .iter()
            .map(|entry| format!("  {} ({})", entry.endpoint, entry.mode.as_str()))
            .collect::<Vec<_>>()
            .join("\n");
        Err(MockError::new(format!(
            "remote-mock: {} unmatched request(s):\n{lines}\nregistered: {}",
            unmatched.len(),
            self.endpoints().join(", ")
        )))
    }
}

impl RemoteMock {
    #[allow(non_snake_case)]
    /// TypeScript spelling alias for [`RemoteMock::assert_no_unmatched`].
    pub fn assertNoUnmatched(&self) -> Result<(), MockError> {
        self.assert_no_unmatched()
    }
}

impl Default for RemoteMock {
    fn default() -> Self {
        Self::create_default()
    }
}

/// Positional args from a carrier payload: either the proxies' array or the Gateway's one object.
pub fn args_of(endpoint: &str, payload: &DynamicValue) -> Result<Vec<DynamicValue>, MockError> {
    if let DynamicValue::Object(object) = payload {
        if let Some(args) = object.get("args") {
            match args {
                DynamicValue::Array(args) => return Ok(args.clone()),
                DynamicValue::Object(_) => return Ok(vec![args.clone()]),
                _ => {}
            }
        }
    }
    Err(MockError::new(format!(
        "remote-mock: payload of {endpoint} must be {{ args: unknown[] | object }}"
    )))
}

fn abort_error(signal: &AbortSignal) -> MockError {
    match signal.reason() {
        DynamicValue::Error(error) => (*error).clone(),
        reason => MockError::with_reason("remote-mock: call aborted", reason),
    }
}
