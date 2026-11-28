//! Low-level JSON-RPC client for a DeepSeek Harness SDK runtime subprocess.
//!
//! [`HarnessClient`] owns the child process: it spawns the runtime, speaks
//! the `dsh-sdk-protocol` wire over the child's stdio, fans server
//! notifications out to subscriptions, and tears the child down to quiescence
//! through the shared EOF → SIGTERM → SIGKILL ladder.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::{BoxFuture, Shared};
use dsh_prelude::serde_json::{Map, Value};
use tokio::sync::watch;
use tokio::time::{Duration, sleep};
use tokio_util::sync::CancellationToken;

use dsh_sdk_protocol::units::u004c::{JsonRpcFailure, JsonRpcLineTransport};

use super::dispose::{DisposeGraces, DisposePlatform, RuntimeProcess, dispose_runtime_process};
use super::launch::RuntimeProcessOptions;
use super::types::{
    HarnessClientOptions, HarnessNotification, NotificationFilter, SdkClientError,
    UserQuestionContext, panic_message,
};

/// Retained stderr lines used to diagnose an unexpected runtime death.
const STDERR_TAIL_LIMIT: usize = 400;

/// Grace for the runtime's stdio streams to settle after its exit edge.
const STREAM_SETTLE_MS: u64 = 100;

type SharedCloseFuture = Shared<BoxFuture<'static, Result<(), SdkClientError>>>;

/// Additional runtime-request handler installed through
/// [`HarnessClient::on_request`]; rejection sends an error response.
pub type RuntimeRequestHandler = Arc<
    dyn Fn(String, Map<String, Value>) -> BoxFuture<'static, Result<Value, String>> + Send + Sync,
>;

struct SubscriptionState {
    queue: VecDeque<HarnessNotification>,
    filter: Option<NotificationFilter>,
    failure: Option<SdkClientError>,
}

struct SubscriptionShared {
    state: Mutex<SubscriptionState>,
    version: watch::Sender<u64>,
}

impl SubscriptionShared {
    fn bump(&self) {
        self.version.send_modify(|version| *version += 1);
    }

    /// Reject pending and future waits (delivery stops; the first failure
    /// wins). Already-queued notifications remain drainable.
    fn fail(&self, error: SdkClientError) {
        {
            let mut state = self.state.lock().expect("subscription poisoned");
            if state.failure.is_some() {
                return;
            }
            state.failure = Some(error);
        }
        self.bump();
    }
}

/// One client-side notification stream returned by [`HarnessClient::subscribe`].
pub struct NotificationSubscription {
    shared: Arc<SubscriptionShared>,
    client: Weak<ClientShared>,
    id: String,
}

impl NotificationSubscription {
    /// Await the next matching notification: after the runtime died, drains
    /// what was already delivered and then rejects; after [`Self::close`],
    /// rejects immediately (the queue is dropped).
    pub async fn next(&self) -> Result<HarnessNotification, SdkClientError> {
        let mut receiver = self.shared.version.subscribe();
        loop {
            {
                let mut state = self.shared.state.lock().expect("subscription poisoned");
                if let Some(notification) = state.queue.pop_front() {
                    return Ok(notification);
                }
                if let Some(failure) = &state.failure {
                    return Err(failure.clone());
                }
            }
            if receiver.changed().await.is_err() {
                return Err(SdkClientError::TransportClosed(
                    "notification subscription closed".to_owned(),
                ));
            }
        }
    }

    /// Iterate notifications until the subscription or runtime closes (the
    /// terminating rejection ends the stream), mirroring the oracle's async
    /// iterator.
    pub fn stream(
        &self,
    ) -> impl dsh_prelude::futures::Stream<Item = Result<HarnessNotification, SdkClientError>> + '_
    {
        dsh_prelude::futures::stream::unfold((self, false), |(subscription, done)| async move {
            if done {
                return None;
            }
            match subscription.next().await {
                Ok(notification) => Some((Ok(notification), (subscription, false))),
                // The terminating rejection surfaces once and ends iteration.
                Err(error) => Some((Err(error), (subscription, true))),
            }
        })
    }

    /// Drain one already-delivered notification without waiting.
    pub fn try_next(&self) -> Option<HarnessNotification> {
        self.shared
            .state
            .lock()
            .expect("subscription poisoned")
            .queue
            .pop_front()
    }

    /// Detach from the client; queued items drop and pending waiters reject.
    pub fn close(&self) {
        if let Some(client) = self.client.upgrade() {
            client
                .state
                .lock()
                .expect("client poisoned")
                .subscriptions
                .remove(&self.id);
        }
        // The drop is part of this method's contract; a runtime-death fail()
        // keeps the queue so already-delivered notifications remain drainable.
        {
            let mut state = self.shared.state.lock().expect("subscription poisoned");
            state.queue.clear();
        }
        self.shared.fail(SdkClientError::TransportClosed(
            "notification subscription closed".to_owned(),
        ));
    }

    /// Deliver one notification when the filter matches. A throwing filter
    /// fails only THIS subscription (detached, the throw becomes its terminal
    /// error) — it never disturbs sibling subscriptions or the transport's
    /// read loop.
    fn push(&self, notification: HarnessNotification) {
        let matches = {
            let state = self.shared.state.lock().expect("subscription poisoned");
            if state.failure.is_some() {
                return;
            }
            match &state.filter {
                None => true,
                Some(filter) => {
                    let filter = filter.clone();
                    drop(state);
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        filter(&notification)
                    })) {
                        Ok(matches) => matches,
                        Err(payload) => {
                            self.close_detached_failure(panic_message(payload.as_ref()));
                            return;
                        }
                    }
                }
            }
        };
        if !matches {
            return;
        }
        {
            let mut state = self.shared.state.lock().expect("subscription poisoned");
            state.queue.push_back(notification);
        }
        self.shared.bump();
    }

    /// Oracle `push` catch path: detach, then fail with the thrown value's
    /// message (kept verbatim; non-string panics normalize).
    fn close_detached_failure(&self, message: String) {
        if let Some(client) = self.client.upgrade() {
            client
                .state
                .lock()
                .expect("client poisoned")
                .subscriptions
                .remove(&self.id);
        }
        self.shared.fail(SdkClientError::Protocol(message));
    }
}

#[derive(Default)]
struct ClientState {
    child_started: bool,
    exit_outcome: Option<Option<i32>>,
    spawn_error: Option<String>,
    stderr_tail: VecDeque<String>,
    stderr_eof: bool,
    subscriptions: HashMap<String, Arc<SubscriptionShared>>,
    session_parents: HashMap<String, String>,
    subscription_serial: u64,
    request_handler: Option<RuntimeRequestHandler>,
    user_questions: HashMap<String, UserQuestionSlot>,
}

struct UserQuestionSlot {
    token: CancellationToken,
    reason: Arc<Mutex<Option<String>>>,
}

struct ClientShared {
    runtime: Arc<RuntimeProcessOptions>,
    user_question_handler: Mutex<Option<super::types::UserQuestionHandler>>,
    state: Mutex<ClientState>,
    transport: Mutex<Option<Arc<JsonRpcLineTransport>>>,
    process: Mutex<Option<Arc<RuntimeProcess>>>,
    self_weak: Mutex<Weak<ClientShared>>,
    settled: watch::Sender<bool>,
    close_task: Mutex<Option<SharedCloseFuture>>,
}

impl ClientShared {
    fn append_stderr(&self, lines: impl IntoIterator<Item = String>) {
        let mut state = self.state.lock().expect("client poisoned");
        for line in lines {
            if line.is_empty() {
                continue;
            }
            state.stderr_tail.push_back(line);
        }
        while state.stderr_tail.len() > STDERR_TAIL_LIMIT {
            state.stderr_tail.pop_front();
        }
    }

    /// The transport-closed diagnostic: description and reason, then spawn
    /// error, exit code, and stderr tail when present.
    fn closed_error(&self, reason: &str) -> SdkClientError {
        let state = self.state.lock().expect("client poisoned");
        let mut parts = vec![format!("{}: {reason}", self.runtime.description)];
        if let Some(spawn_error) = &state.spawn_error {
            parts.push(format!("spawn error: {spawn_error}"));
        }
        if let Some(code) = state.exit_outcome {
            // Node renders a signal death's null exit code as the text `null`.
            parts.push(format!(
                "exit code: {}",
                code.map(|value| value.to_string())
                    .unwrap_or_else(|| "null".to_owned())
            ));
        }
        if !state.stderr_tail.is_empty() {
            let tail = state
                .stderr_tail
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n");
            parts.push(format!("stderr tail:\n{tail}"));
        }
        SdkClientError::TransportClosed(parts.join("\n"))
    }

    fn fail_subscriptions(&self, error: SdkClientError) {
        self.abort_user_questions(&error);
        let subscriptions: Vec<Arc<SubscriptionShared>> = {
            let state = self.state.lock().expect("client poisoned");
            state.subscriptions.values().cloned().collect()
        };
        for subscription in subscriptions {
            subscription.fail(error.clone());
        }
    }

    fn abort_user_questions(&self, error: &SdkClientError) {
        let slots: Vec<(CancellationToken, Arc<Mutex<Option<String>>>)> = {
            let state = self.state.lock().expect("client poisoned");
            state
                .user_questions
                .values()
                .map(|slot| (slot.token.clone(), slot.reason.clone()))
                .collect()
        };
        for (token, reason) in slots {
            *reason.lock().expect("question reason poisoned") = Some(error.message());
            token.cancel();
        }
    }

    fn record_session_relationship(&self, notification: &HarnessNotification) {
        if notification.method != "subagent.started" {
            return;
        }
        let parent = notification
            .params
            .get("parentSessionId")
            .and_then(Value::as_str);
        let child = notification
            .params
            .get("childSessionId")
            .and_then(Value::as_str);
        if let (Some(parent), Some(child)) = (parent, child)
            && !parent.is_empty()
            && !child.is_empty()
            && parent != child
        {
            self.state
                .lock()
                .expect("client poisoned")
                .session_parents
                .insert(child.to_owned(), parent.to_owned());
        }
    }

    fn is_descendant_of(&self, session: &str, root: &str) -> bool {
        let state = self.state.lock().expect("client poisoned");
        let mut visited = std::collections::HashSet::new();
        let mut current = session;
        while !visited.contains(current) {
            if current == root {
                return true;
            }
            visited.insert(current);
            match state.session_parents.get(current) {
                Some(parent) => current = parent,
                // The parent map only ever extends chains upward, so a cycle
                // cannot form; the loop guard is defense in depth.
                None => return false,
            }
        }
        false
    }

    fn dispatch_notification(&self, notification: HarnessNotification) {
        self.record_session_relationship(&notification);
        let subscriptions: Vec<(String, Arc<SubscriptionShared>)> = {
            let state = self.state.lock().expect("client poisoned");
            state
                .subscriptions
                .iter()
                .map(|(id, shared)| (id.clone(), shared.clone()))
                .collect()
        };
        let client = self.self_weak.lock().expect("self weak poisoned").clone();
        for (id, shared) in subscriptions {
            let subscription = NotificationSubscription {
                shared,
                client: client.clone(),
                id,
            };
            subscription.push(notification.clone());
        }
    }

    async fn settle_streams(&self) {
        let settled = async {
            let mut receiver = self.settled.subscribe();
            loop {
                if *receiver.borrow() {
                    return;
                }
                if receiver.changed().await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            _ = settled => {}
            _ = sleep(Duration::from_millis(STREAM_SETTLE_MS)) => {}
        }
    }

    fn mark_settled(&self) {
        let done = {
            let state = self.state.lock().expect("client poisoned");
            state.stderr_eof && state.exit_outcome.is_some()
        };
        if done {
            self.settled.send_replace(true);
        }
    }
}

/// JSON-RPC client for the DeepSeek Harness SDK runtime over subprocess stdio.
///
/// The subprocess starts lazily on [`Self::start`] and is owned by this
/// instance until [`Self::close`], which requests protocol `shutdown` and
/// then walks the shared EOF → SIGTERM → SIGKILL dispose ladder to
/// quiescence. There is no wire-level cancel: a timed-out request stays
/// running server-side until the runtime is closed. Cheaply cloneable — all
/// clones share one runtime.
pub struct HarnessClient {
    shared: Arc<ClientShared>,
}

impl HarnessClient {
    /// A client over one resolved runtime process launch. The launch is
    /// shared so a failed handshake's replacement client respawns identically.
    pub fn from_runtime(
        runtime: Arc<RuntimeProcessOptions>,
        options: HarnessClientOptions,
    ) -> Self {
        Self {
            shared: Arc::new(ClientShared {
                runtime,
                user_question_handler: Mutex::new(options.on_user_question.clone()),
                state: Mutex::new(ClientState::default()),
                transport: Mutex::new(None),
                process: Mutex::new(None),
                self_weak: Mutex::new(Weak::new()),
                settled: watch::channel(false).0,
                close_task: Mutex::new(None),
            }),
        }
    }

    /// Construct the transport against a generic process for fake-runtime
    /// tests (oracle `createProcessHarnessClient`).
    pub fn create_process_client(runtime: Arc<RuntimeProcessOptions>) -> Self {
        Self::from_runtime(runtime, HarnessClientOptions::default())
    }

    /// Spawn the runtime subprocess and start reading frames. Idempotent
    /// while the process is live; rejects reuse after close.
    pub fn start(&self) -> Result<(), SdkClientError> {
        if self
            .shared
            .close_task
            .lock()
            .expect("close poisoned")
            .is_some()
        {
            return Err(SdkClientError::TransportClosed(
                "DeepSeek Harness runtime client is closed".to_owned(),
            ));
        }
        {
            let state = self.shared.state.lock().expect("client poisoned");
            if state.child_started {
                return Ok(());
            }
        }

        let environment = (self.shared.runtime.environment)();
        let mut command = tokio::process::Command::new(&self.shared.runtime.command);
        command
            .args(&self.shared.runtime.args)
            .env_clear()
            .envs(&environment)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // The Rust port reaps explicitly through the reaper task; dropping
            // the client never kills a live runtime on its own.
            .kill_on_drop(false);
        if let Some(cwd) = &self.shared.runtime.cwd {
            command.current_dir(cwd);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                {
                    let mut state = self.shared.state.lock().expect("client poisoned");
                    state.child_started = true;
                    state.spawn_error = Some(error.to_string());
                }
                // A spawn failure destroys the pipes without an input 'end'
                // edge, so pending requests must be failed here.
                self.close_transport_sync();
                let failure = self
                    .shared
                    .closed_error("DeepSeek Harness runtime failed to start");
                self.shared.fail_subscriptions(failure.clone());
                return Err(failure);
            }
        };
        {
            let mut state = self.shared.state.lock().expect("client poisoned");
            state.child_started = true;
        }

        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let stdin = child.stdin.take().expect("piped stdin");
        let process = Arc::new(RuntimeProcess::new(child, stdin));

        // stderr tail retention: buffer partial lines, flush the tail on EOF.
        {
            let shared = self.shared.clone();
            let mut stderr = stderr;
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut buffer = String::new();
                let mut chunk = [0u8; 8192];
                loop {
                    match stderr.read(&mut chunk).await {
                        Ok(0) => break,
                        Ok(count) => {
                            buffer.push_str(&String::from_utf8_lossy(&chunk[..count]));
                            while let Some(newline) = buffer.find('\n') {
                                let line = buffer[..newline].to_owned();
                                let rest = buffer[newline + 1..].to_owned();
                                buffer = rest;
                                shared.append_stderr([line]);
                            }
                        }
                        Err(_) => break,
                    }
                }
                if !buffer.is_empty() {
                    shared.append_stderr([std::mem::take(&mut buffer)]);
                }
                {
                    let mut state = shared.state.lock().expect("client poisoned");
                    state.stderr_eof = true;
                }
                shared.mark_settled();
            });
        }

        // Exit edge: record the outcome, fail subscriptions, close transport.
        {
            let shared = self.shared.clone();
            let watch = process.exit_watch();
            let process_ref = process.clone();
            tokio::spawn(async move {
                watch.wait_exited().await;
                let outcome = process_ref.outcome();
                {
                    let mut state = shared.state.lock().expect("client poisoned");
                    state.exit_outcome = Some(outcome.and_then(|value| value.code));
                }
                shared.mark_settled();
                let failure = shared.closed_error("DeepSeek Harness runtime exited");
                shared.fail_subscriptions(failure);
                // All stdio has settled once stdout drained; closing now fails
                // only requests that will never be answered.
                shared.close_transport_async().await;
            });
        }

        let transport = Arc::new(JsonRpcLineTransport::start(stdout, process.stdin_writer()));

        // Runtime-to-client requests: user questions plus any installed
        // additional-request handler.
        {
            let weak = Arc::downgrade(&self.shared);
            let handler: dsh_sdk_protocol::units::u004c::RequestHandler =
                Arc::new(move |method, params| {
                    let weak = weak.clone();
                    Box::pin(async move {
                        let Some(shared) = weak.upgrade() else {
                            return Err(JsonRpcFailure::transport("SDK client dropped"));
                        };
                        handle_runtime_request(&shared, method, params).await
                    }) as BoxFuture<'static, Result<Value, JsonRpcFailure>>
                });
            transport.on_request(handler);
        }

        // Notifications: user-question cancellation plus subscription fanout.
        {
            let weak = Arc::downgrade(&self.shared);
            transport.on_notification(Arc::new(move |method, params| {
                if let Some(shared) = weak.upgrade() {
                    if method == "user-question.cancelled"
                        && let Some(request_id) = params.get("requestId").and_then(Value::as_str)
                    {
                        let slot = {
                            let state = shared.state.lock().expect("client poisoned");
                            state
                                .user_questions
                                .get(request_id)
                                .map(|slot| (slot.token.clone(), slot.reason.clone()))
                        };
                        if let Some((token, reason)) = slot {
                            *reason.lock().expect("question reason poisoned") =
                                Some("SDK runtime cancelled the user question".to_owned());
                            token.cancel();
                        }
                    }
                    shared.dispatch_notification(HarnessNotification { method, params });
                }
            }));
        }

        *self.shared.process.lock().expect("process poisoned") = Some(process);
        *self.shared.transport.lock().expect("transport poisoned") = Some(transport);
        Ok(())
    }

    fn close_transport_sync(&self) {
        // Spawn-failure path: nothing was ever readable, so dropping the slot
        // is equivalent to the oracle's transport close.
        *self.shared.transport.lock().expect("transport poisoned") = None;
    }

    /// Install the additional-request handler; native questions retain their
    /// onUserQuestion callback.
    pub fn on_request(&self, handler: RuntimeRequestHandler) -> Result<(), SdkClientError> {
        if self
            .shared
            .close_task
            .lock()
            .expect("close poisoned")
            .is_some()
        {
            return Err(SdkClientError::TransportClosed(
                "DeepSeek Harness runtime client is closed; create a new client to install a request handler"
                    .to_owned(),
            ));
        }
        if self
            .shared
            .transport
            .lock()
            .expect("transport poisoned")
            .is_none()
        {
            return Err(SdkClientError::TransportClosed(
                "start the SDK client before installing a request handler".to_owned(),
            ));
        }
        self.shared
            .state
            .lock()
            .expect("client poisoned")
            .request_handler = Some(handler);
        Ok(())
    }

    /// Start the runtime if needed, then perform the process-wide handshake.
    pub async fn initialize(&self, params: Map<String, Value>) -> Result<Value, SdkClientError> {
        self.start()?;
        let mut wire = params;
        let user_questions = self
            .shared
            .user_question_handler
            .lock()
            .expect("handler poisoned")
            .is_some();
        if user_questions {
            let capabilities = wire
                .entry("capabilities".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(capabilities) = capabilities {
                capabilities.insert("userQuestions".to_owned(), Value::Bool(true));
            }
        }
        let result = self
            .request(
                "initialize",
                Some(Value::Object(wire)),
                Some(self.shared.runtime.initialize_timeout_ms),
            )
            .await?;
        let identity = result.get("serverInfo").and_then(|info| {
            Some((
                info.get("name")?.as_str()?.to_owned(),
                info.get("version")?.as_str()?.to_owned(),
            ))
        });
        let Some((name, version)) = identity else {
            return Err(SdkClientError::Protocol(format!(
                "initialize returned no server identity: {}",
                compact_json(&result)
            )));
        };
        Ok(dsh_prelude::serde_json::json!({"serverInfo": {"name": name, "version": version}}))
    }

    /// Queue one prompt without native command routing and return its durable
    /// inbox identity.
    pub async fn prompt(
        &self,
        session_id: &str,
        content_blocks: Vec<Value>,
        time_zone: Option<&str>,
    ) -> Result<String, SdkClientError> {
        let mut params = Map::new();
        params.insert("sessionId".to_owned(), Value::String(session_id.to_owned()));
        params.insert("contentBlocks".to_owned(), Value::Array(content_blocks));
        if let Some(time_zone) = time_zone {
            params.insert("timeZone".to_owned(), Value::String(time_zone.to_owned()));
        }
        let result = self
            .request("session/prompt", Some(Value::Object(params)), None)
            .await?;
        match result.get("messageId").and_then(Value::as_str) {
            Some(message_id) => Ok(message_id.to_owned()),
            None => Err(SdkClientError::Protocol(format!(
                "session/prompt returned no message id: {}",
                compact_json(&result)
            ))),
        }
    }

    /// Restore persisted history without sending a prompt; failures propagate
    /// without creating a session.
    pub async fn resume_session(
        &self,
        session_id: &str,
        options: Map<String, Value>,
    ) -> Result<(), SdkClientError> {
        let mut wire = options;
        wire.insert("sessionId".to_owned(), Value::String(session_id.to_owned()));
        self.request("session/resume", Some(Value::Object(wire)), None)
            .await?;
        Ok(())
    }

    /// Read a Session's effective working directory, recovering it if missing.
    pub async fn get_working_directory(&self, session_id: &str) -> Result<String, SdkClientError> {
        let mut params = Map::new();
        params.insert("sessionId".to_owned(), Value::String(session_id.to_owned()));
        self.working_directory_request("session/working-directory/get", params)
            .await
    }

    /// Change a Session's effective directory without changing its origin;
    /// the workspace-write boundary follows it.
    pub async fn set_working_directory(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<String, SdkClientError> {
        let mut params = Map::new();
        params.insert("sessionId".to_owned(), Value::String(session_id.to_owned()));
        params.insert("path".to_owned(), Value::String(path.to_owned()));
        self.working_directory_request("session/working-directory/set", params)
            .await
    }

    async fn working_directory_request(
        &self,
        method: &str,
        params: Map<String, Value>,
    ) -> Result<String, SdkClientError> {
        let result = self
            .request(method, Some(Value::Object(params)), None)
            .await?;
        match result.get("cwd").and_then(Value::as_str) {
            Some(cwd) => Ok(cwd.to_owned()),
            None => Err(SdkClientError::Protocol(format!(
                "{method} returned no working directory: {}",
                compact_json(&result)
            ))),
        }
    }

    /// Send one JSON-RPC request and await its result.
    pub async fn request(
        &self,
        method: &str,
        params: Option<Value>,
        timeout_ms: Option<u64>,
    ) -> Result<Value, SdkClientError> {
        self.start()?;
        // A dead runtime cannot answer; fail with process context instead of
        // writing into a destroyed pipe and hanging until the timeout.
        let runtime_dead = {
            let state = self.shared.state.lock().expect("client poisoned");
            state.exit_outcome.is_some() || state.spawn_error.is_some()
        };
        if runtime_dead {
            self.shared.settle_streams().await;
            return Err(self
                .shared
                .closed_error("DeepSeek Harness runtime is not running"));
        }
        let transport = self
            .shared
            .transport
            .lock()
            .expect("transport poisoned")
            .clone();
        let Some(transport) = transport else {
            return Err(SdkClientError::TransportClosed(
                "DeepSeek Harness runtime is not running".to_owned(),
            ));
        };
        let timeout = timeout_ms.or(self.shared.runtime.request_timeout_ms);
        let params = match params {
            Some(Value::Object(object)) => object,
            _ => Map::new(),
        };
        let result = match timeout {
            None => transport.request(method, params, None).await,
            Some(timeout) => {
                // The cancellation token makes the timeout an abandonment: the
                // transport drops its pending entry, so repeated bounded
                // requests against a hung method retain no per-call state.
                let abandon = CancellationToken::new();
                let waiting = transport.request(method, params, Some(abandon.clone()));
                tokio::select! {
                    result = waiting => result,
                    _ = sleep(Duration::from_millis(timeout)) => {
                        abandon.cancel();
                        let stderr = {
                            let state = self.shared.state.lock().expect("client poisoned");
                            if state.stderr_tail.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    "; stderr tail:\n{}",
                                    state.stderr_tail.iter().cloned().collect::<Vec<_>>().join("\n")
                                )
                            }
                        };
                        return Err(SdkClientError::RequestTimeout(format!(
                            "{method} timed out after {timeout}ms waiting for {}{stderr}",
                            self.shared.runtime.description
                        )));
                    }
                }
            }
        };
        match result {
            Ok(value) => Ok(value),
            Err(failure) => {
                if failure.code.is_some() {
                    return Err(SdkClientError::Response {
                        code: failure.code,
                        message: failure.message,
                        data: failure.data,
                    });
                }
                // Transport-level failures gain process context: exit code +
                // stderr tail.
                self.shared.settle_streams().await;
                Err(self.shared.closed_error(&failure.message))
            }
        }
    }

    /// Subscribe to server notifications. After close or runtime death the
    /// handle is born failed — there is no producer left, so `next()` rejects
    /// instead of waiting forever.
    pub fn subscribe(&self, filter: Option<NotificationFilter>) -> NotificationSubscription {
        let id = {
            let mut state = self.shared.state.lock().expect("client poisoned");
            let id = state.subscription_serial.to_string();
            state.subscription_serial += 1;
            id
        };
        let shared = Arc::new(SubscriptionShared {
            state: Mutex::new(SubscriptionState {
                queue: VecDeque::new(),
                filter,
                failure: None,
            }),
            version: watch::channel(0u64).0,
        });
        let subscription = NotificationSubscription {
            shared: shared.clone(),
            client: Arc::downgrade(&self.shared),
            id: id.clone(),
        };
        let close_started = self
            .shared
            .close_task
            .lock()
            .expect("close poisoned")
            .is_some();
        let born_failed = close_started || {
            let state = self.shared.state.lock().expect("client poisoned");
            state.exit_outcome.is_some() || state.spawn_error.is_some()
        };
        if born_failed {
            let failure = self.shared.closed_error("DeepSeek Harness runtime closed");
            shared.fail(failure);
            return subscription;
        }
        self.shared
            .state
            .lock()
            .expect("client poisoned")
            .subscriptions
            .insert(id, shared);
        subscription
    }

    /// Subscribe to one session and the descendants discovered from
    /// `subagent.started` lineage edges. The runtime notifies for every
    /// session in its context, so this client applies the scope.
    pub fn subscribe_session_tree(&self, session_id: &str) -> NotificationSubscription {
        let root = session_id.to_owned();
        let weak = Arc::downgrade(&self.shared);
        self.subscribe(Some(Arc::new(move |notification: &HarnessNotification| {
            let params = &notification.params;
            if notification.method == "subagent.started"
                || notification.method == "subagent.finished"
            {
                let parent_id = params.get("parentSessionId").and_then(Value::as_str);
                if let Some(parent_id) = parent_id
                    && let Some(client) = weak.upgrade()
                    && client.is_descendant_of(parent_id, &root)
                {
                    return true;
                }
                return params.get("childSessionId").and_then(Value::as_str) == Some(root.as_str());
            }
            let related = params.get("sessionId").and_then(Value::as_str);
            match related {
                Some(related) => match weak.upgrade() {
                    Some(client) => client.is_descendant_of(related, &root),
                    None => false,
                },
                None => false,
            }
        }) as NotificationFilter))
    }

    /// Shut the runtime down and reap it: a best-effort protocol `shutdown`
    /// bounded by `shutdownTimeoutMs`, then the shared stdin-EOF → SIGTERM →
    /// SIGKILL ladder until the process actually exited. Idempotent.
    pub async fn close(&self) -> Result<(), SdkClientError> {
        let task = {
            let mut slot = self.shared.close_task.lock().expect("close poisoned");
            if let Some(task) = &*slot {
                task.clone()
            } else {
                let client = Self {
                    shared: self.shared.clone(),
                };
                let future: SharedCloseFuture =
                    async move { client.perform_close().await }.boxed().shared();
                *slot = Some(future.clone());
                future
            }
        };
        task.await
    }

    async fn perform_close(&self) -> Result<(), SdkClientError> {
        self.shared
            .abort_user_questions(&SdkClientError::TransportClosed(
                "SDK client is closing".to_owned(),
            ));
        let process = self
            .shared
            .process
            .lock()
            .expect("process poisoned")
            .clone();
        let Some(process) = process else {
            return Ok(());
        };
        let shutdown_timeout = self.shared.runtime.shutdown_timeout_ms.unwrap_or(1_000);
        if let Err(error) = self.request("shutdown", None, Some(shutdown_timeout)).await {
            // Diagnostic only: the dispose ladder below is the authoritative
            // teardown for a runtime that cannot answer shutdown anymore.
            self.shared
                .append_stderr([format!("shutdown request failed: {}", error.message())]);
        }
        let outcome = dispose_runtime_process(
            &process,
            DisposeGraces {
                dispose_eof_grace_ms: self.shared.runtime.dispose_eof_grace_ms.unwrap_or(6_000),
                dispose_grace_ms: self.shared.runtime.dispose_grace_ms.unwrap_or(3_000),
            },
            DisposePlatform::current(),
        )
        .await;
        self.shared.close_transport_async().await;
        let failure = self.shared.closed_error("DeepSeek Harness runtime closed");
        self.shared.fail_subscriptions(failure);
        outcome
    }
}

impl Clone for HarnessClient {
    fn clone(&self) -> Self {
        Self {
            shared: self.shared.clone(),
        }
    }
}

impl ClientShared {
    async fn close_transport_async(&self) {
        let slot = self.transport.lock().expect("transport poisoned").take();
        if let Some(transport) = slot
            && let Ok(transport) = Arc::try_unwrap(transport)
        {
            transport.close().await;
        }
        // Outstanding in-flight requests hold their own Arc; the runtime's
        // death EOF fails them through the transport's input-closed path.
    }
}

/// Bridge runtime-to-client requests: user questions plus additional handlers.
async fn handle_runtime_request(
    shared: &Arc<ClientShared>,
    method: String,
    params: Map<String, Value>,
) -> Result<Value, JsonRpcFailure> {
    if method != "user-question/ask" {
        let handler = {
            shared
                .state
                .lock()
                .expect("client poisoned")
                .request_handler
                .clone()
        };
        if let Some(handler) = handler {
            return handler(method, params)
                .await
                .map_err(|message| JsonRpcFailure::response(None, message, None));
        }
        return Err(JsonRpcFailure::response(
            None,
            format!("unknown runtime request: {method}"),
            None,
        ));
    }
    let handler = shared
        .user_question_handler
        .lock()
        .expect("handler poisoned")
        .clone();
    let Some(handler) = handler else {
        return Err(JsonRpcFailure::response(
            None,
            "user-question/ask requires an onUserQuestion callback",
            None,
        ));
    };
    if !is_user_question_request(&Value::Object(params.clone())) {
        return Err(JsonRpcFailure::response(
            None,
            "user-question/ask requires requestId, sessionId, and questions",
            None,
        ));
    }
    let request_id = params
        .get("requestId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    {
        let state = shared.state.lock().expect("client poisoned");
        if state.user_questions.contains_key(&request_id) {
            return Err(JsonRpcFailure::response(
                None,
                "duplicate user-question requestId",
                None,
            ));
        }
    }
    let token = CancellationToken::new();
    let reason = Arc::new(Mutex::new(None::<String>));
    shared
        .state
        .lock()
        .expect("client poisoned")
        .user_questions
        .insert(
            request_id.clone(),
            UserQuestionSlot {
                token: token.clone(),
                reason: reason.clone(),
            },
        );
    let pre_aborted = token.is_cancelled();
    let result = {
        let cancelled = token.clone();
        let reason = reason.clone();
        let handler_future = handler(
            Value::Object(params),
            UserQuestionContext {
                signal: token.clone(),
            },
        );
        tokio::select! {
            outcome = handler_future, if !pre_aborted => outcome.map_err(|message| JsonRpcFailure::response(None, message, None)),
            _ = cancelled.cancelled() => {
                let message = reason
                    .lock()
                    .expect("question reason poisoned")
                    .clone()
                    .unwrap_or_else(|| "SDK runtime cancelled the user question".to_owned());
                Err(JsonRpcFailure::response(None, message, None))
            }
        }
    };
    shared
        .state
        .lock()
        .expect("client poisoned")
        .user_questions
        .remove(&request_id);
    result
}

/// Check the question envelope before handing runtime input to application code.
fn is_user_question_request(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let request_id = object.get("requestId").and_then(Value::as_str);
    let session_id = object.get("sessionId").and_then(Value::as_str);
    let questions = object.get("questions").and_then(Value::as_array);
    match (request_id, session_id, questions) {
        (Some(request_id), Some(_), Some(questions)) => {
            !request_id.is_empty()
                && !questions.is_empty()
                && questions.iter().all(|question| {
                    question.as_object().is_some_and(|question| {
                        question.get("id").and_then(Value::as_str).is_some()
                            && question.get("question").and_then(Value::as_str).is_some()
                    })
                })
        }
        _ => false,
    }
}

/// Compact JSON rendering matching `JSON.stringify`.
pub fn compact_json(value: &Value) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned())
}

/// Whether `value` is a plain JSON object (the wire-boundary shape probe).
pub fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

/// Send routed input for the package's high-level run API.
///
/// Returns the validated prompt receipt or native command execution.
pub async fn query_input(
    client: &HarnessClient,
    session_id: &str,
    input: &QueryInput<'_>,
    time_zone: Option<&str>,
) -> Result<SessionQueryOutcome, SdkClientError> {
    let mut params = Map::new();
    params.insert("sessionId".to_owned(), Value::String(session_id.to_owned()));
    params.insert(
        "contentBlocks".to_owned(),
        Value::Array(normalize_input(input)),
    );
    if let Some(time_zone) = time_zone {
        params.insert("timeZone".to_owned(), Value::String(time_zone.to_owned()));
    }
    let value = client
        .request("session/query", Some(Value::Object(params)), None)
        .await?;
    if let Value::Object(object) = &value {
        if object.get("kind").and_then(Value::as_str) == Some("prompt")
            && let Some(message_id) = object.get("messageId").and_then(Value::as_str)
            && !message_id.is_empty()
        {
            return Ok(SessionQueryOutcome::Prompt {
                message_id: message_id.to_owned(),
            });
        }
        if object.get("kind").and_then(Value::as_str) == Some("command") {
            return Ok(SessionQueryOutcome::Command {
                execution: command_execution(object.get("execution").unwrap_or(&Value::Null))?,
            });
        }
    }
    Err(SdkClientError::Protocol(format!(
        "session/query returned an invalid routing result: {}",
        compact_json(&value)
    )))
}

/// Routed input: prompt or command text, or content blocks.
pub enum QueryInput<'a> {
    /// Bare text input.
    Text(&'a str),
    /// Content blocks sent verbatim.
    Blocks(&'a [Value]),
}

/// Normalize routed input: a string becomes one text block; blocks pass verbatim.
pub fn normalize_input(input: &QueryInput) -> Vec<Value> {
    match input {
        QueryInput::Text(text) => {
            vec![dsh_prelude::serde_json::json!({"type": "text", "text": text})]
        }
        QueryInput::Blocks(blocks) => blocks.to_vec(),
    }
}

/// The validated prompt receipt or native command execution.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionQueryOutcome {
    /// Durable inbox identity of a queued prompt.
    Prompt {
        /// Queued message id.
        message_id: String,
    },
    /// Native command routing outcome.
    Command {
        /// The validated command execution envelope.
        execution: CommandExecution,
    },
}

/// One validated native command execution envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandExecution {
    /// The command identity.
    pub command_id: String,
    /// The handler result.
    pub result: CommandExecutionResult,
}

/// The native handler result of one command.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandExecutionResult {
    /// State-only success, optionally with result text and the source seq.
    Success {
        /// Result text when present.
        text: Option<String>,
        /// Source event sequence when recorded.
        source_event_seq: Option<u64>,
    },
    /// Handler refusal/failure with diagnostic text.
    Error {
        /// The failure text.
        text: String,
    },
}

/// Decode the native handler result returned by session/query.
fn command_execution(value: &Value) -> Result<CommandExecution, SdkClientError> {
    if let Value::Object(object) = value
        && let Some(command_id) = object.get("commandId").and_then(Value::as_str)
        && !command_id.is_empty()
        && let Some(Value::Object(result)) = object.get("result")
    {
        let kind = result.get("kind").and_then(Value::as_str);
        let has_text = result.contains_key("text");
        let text = result.get("text");
        let has_seq = result.contains_key("sourceEventSeq");
        let seq = result.get("sourceEventSeq");
        if kind == Some("success")
            && (!has_text || matches!(text, Some(Value::String(_))))
            && (!has_seq || matches!(seq, Some(Value::Number(number)) if number.as_u64().is_some()))
        {
            let text = match text {
                Some(Value::String(text)) if has_text => Some(text.clone()),
                _ => None,
            };
            let seq = match seq {
                Some(Value::Number(number)) if has_seq => number.as_u64(),
                _ => None,
            };
            return Ok(CommandExecution {
                command_id: command_id.to_owned(),
                result: CommandExecutionResult::Success {
                    text,
                    source_event_seq: seq,
                },
            });
        }
        if kind == Some("error")
            && let Some(Value::String(text)) = text.filter(|_| has_text)
            && !text.trim().is_empty()
        {
            return Ok(CommandExecution {
                command_id: command_id.to_owned(),
                result: CommandExecutionResult::Error { text: text.clone() },
            });
        }
    }
    Err(SdkClientError::Protocol(format!(
        "session/query returned an invalid command result: {}",
        compact_json(value)
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notification(method: &str) -> HarnessNotification {
        HarnessNotification {
            method: method.to_owned(),
            params: Map::new(),
        }
    }

    fn bare_subscription() -> NotificationSubscription {
        let shared = Arc::new(SubscriptionShared {
            state: Mutex::new(SubscriptionState {
                queue: VecDeque::new(),
                filter: None,
                failure: None,
            }),
            version: watch::channel(0u64).0,
        });
        NotificationSubscription {
            shared,
            client: Weak::new(),
            id: "test".into(),
        }
    }

    #[tokio::test]
    async fn death_drains_but_close_drops() {
        let subscription = bare_subscription();
        subscription.push(notification("session.status"));
        subscription
            .shared
            .fail(SdkClientError::TransportClosed("runtime died".into()));
        assert!(subscription.try_next().is_some());
        subscription.push(notification("ignored"));
        assert!(subscription.try_next().is_none());
        let error = subscription.next().await.unwrap_err();
        assert_eq!(error.message(), "runtime died");

        let closed = bare_subscription();
        closed.push(notification("queued"));
        closed.close();
        assert!(closed.try_next().is_none());
        let error = closed.next().await.unwrap_err();
        assert_eq!(error.message(), "notification subscription closed");
    }

    #[tokio::test]
    async fn throwing_filter_is_isolated() {
        let shared = Arc::new(SubscriptionShared {
            state: Mutex::new(SubscriptionState {
                queue: VecDeque::new(),
                filter: Some(Arc::new(|_: &HarnessNotification| {
                    panic!("filter exploded")
                })),
                failure: None,
            }),
            version: watch::channel(0u64).0,
        });
        let broken = NotificationSubscription {
            shared,
            client: Weak::new(),
            id: "broken".into(),
        };
        broken.push(notification("session.event"));
        let error = broken.next().await.unwrap_err();
        assert_eq!(error.message(), "filter exploded");
    }

    #[tokio::test]
    async fn queued_items_resolve_before_failure() {
        let subscription = bare_subscription();
        let waiting = {
            let subscription = &subscription;
            async move { subscription.next().await }
        };
        subscription.push(notification("first"));
        let first = waiting.await.expect("first");
        assert_eq!(first.method, "first");
    }
}
