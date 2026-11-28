//! Client-realm executor for the typed Runtime command protocol.
//!
//! Rust owns the exact session, correlation, allocation, cancellation, serialization, byte-limit,
//! and object-lifetime state machine. Actual JavaScript evaluation is supplied through the narrow
//! `ClientRuntimeEnvironment` realm bridge because the native product intentionally contains no
//! JavaScript runtime; all transport-visible behavior around that bridge is implemented here.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio;

use crate::units::u046a::cdp::{
    ClientRuntimeCommand, ClientRuntimeCompletion, ClientRuntimeError, ClientRuntimeErrorCode,
    ClientRuntimeExceptionDetails, ClientRuntimeFrame, ClientRuntimeOutcome, ClientRuntimeResult,
    INSPECTOR_PROTOCOL_VERSION, RuntimeCallArgument, RuntimeConsoleEvent, RuntimeConsoleType,
    RuntimeExceptionDetails, RuntimeInternalPropertyDescriptor, RuntimePropertyDescriptor,
    RuntimeRemoteObject, RuntimeStackTrace,
};
use crate::units::u046a::ids::{
    ClientRemoteObjectHandle, ClientRuntimeRequestId, ClientRuntimeSessionId,
};
use crate::units::u046a::json::serializable_byte_length;
use crate::units::u062a::objects::{
    ClientJsFunction, ClientJsObject, ClientJsProperty, ClientJsPropertyKind, ClientJsValue,
    ClientObjectAllocation, ClientObjectStore, ClientRuntimeExecutionError,
    ClientRuntimeObjectOptions, is_array_index, prototype_chain,
};
use crate::units::u062b::observation::{RuntimeConsoleBackendEvent, RuntimeExceptionEvent};

const MAX_RUNTIME_ERROR_MESSAGE_LENGTH: usize = 2_048;
const CONSOLE_EVENT_OVERHEAD_BYTES: usize = 4_096;

/// Describe browser-side Runtime execution.
pub fn runtime_bridge_capability(
    origin: String,
) -> crate::units::u046a::cdp::ClientRuntimeCapability {
    crate::units::u046a::cdp::ClientRuntimeCapability { origin }
}

/// Client-side limits injected by the Host deployment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientRuntimeLimits {
    pub max_objects_per_session: usize,
    pub max_properties_per_result: usize,
    pub max_response_bytes: usize,
}

/// Cancellation owner equivalent to an AbortSignal, with deterministic synchronous abort.
#[derive(Clone, Debug)]
pub struct ClientCancellation {
    aborted: Arc<AtomicBool>,
    notify: Arc<tokio::sync::Notify>,
}

impl Default for ClientCancellation {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientCancellation {
    pub fn new() -> Self {
        Self {
            aborted: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    pub async fn notified(&self) {
        if self.is_aborted() {
            return;
        }
        self.notify.notified().await;
    }
}

/// JavaScript exception thrown by user code. This is data, not a transport failure.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientJsThrow {
    pub value: ClientJsValue,
    pub stack_trace: Option<RuntimeStackTrace>,
}

impl ClientJsThrow {
    pub fn new(value: ClientJsValue) -> Self {
        Self {
            value,
            stack_trace: None,
        }
    }
}

/// Realm bridge supplied by the host that owns live JavaScript execution.
#[async_trait]
pub trait ClientRuntimeEnvironment: Send + Sync {
    /// Evaluate source text in the Client realm.
    async fn evaluate(
        &self,
        expression: &str,
        cancellation: ClientCancellation,
    ) -> Result<ClientJsValue, ClientJsThrow>;

    /// Evaluate a function declaration, then invoke it with receiver and arguments.
    async fn call_function(
        &self,
        function_declaration: &str,
        receiver: ClientJsValue,
        arguments: Vec<ClientJsValue>,
        cancellation: ClientCancellation,
    ) -> Result<ClientJsValue, ClientJsThrow>;

    /// Await one possibly promise-like mirrored value.
    async fn await_value(
        &self,
        value: ClientJsValue,
        cancellation: ClientCancellation,
    ) -> Result<ClientJsValue, ClientJsThrow>;

    /// Capture the stack for a mirrored thrown value when the host can do so.
    fn error_stack(&self, _error: &ClientJsValue) -> Option<RuntimeStackTrace> {
        None
    }

    /// Browser location href used by exception details when no stack frame exists.
    fn current_url(&self) -> Option<String> {
        None
    }
}

/// Deterministic environment useful for native tests and non-JavaScript mirrored realms.
///
/// It supports JSON literal evaluation and property reads through the same executor state machine;
/// production JavaScript semantics require the real realm bridge integration hook.
pub struct StaticClientRuntimeEnvironment {
    globals: HashMap<String, ClientJsValue>,
}

impl StaticClientRuntimeEnvironment {
    pub fn new(globals: HashMap<String, ClientJsValue>) -> Self {
        Self { globals }
    }
}

#[async_trait]
impl ClientRuntimeEnvironment for StaticClientRuntimeEnvironment {
    async fn evaluate(
        &self,
        expression: &str,
        cancellation: ClientCancellation,
    ) -> Result<ClientJsValue, ClientJsThrow> {
        if cancellation.is_aborted() {
            return Err(ClientJsThrow::new(ClientJsValue::Undefined));
        }
        if let Some(value) = self.globals.get(expression) {
            return Ok(value.clone());
        }
        match expression {
            "undefined" => Ok(ClientJsValue::Undefined),
            "null" => Ok(ClientJsValue::Null),
            "true" => Ok(ClientJsValue::Boolean(true)),
            "false" => Ok(ClientJsValue::Boolean(false)),
            "NaN" => Ok(ClientJsValue::Number(f64::NAN)),
            "Infinity" => Ok(ClientJsValue::Number(f64::INFINITY)),
            "-Infinity" => Ok(ClientJsValue::Number(f64::NEG_INFINITY)),
            "-0" => Ok(ClientJsValue::Number(-0.0)),
            text if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 => {
                serde_json::from_str::<String>(text)
                    .map(ClientJsValue::String)
                    .map_err(|_| ClientJsThrow::new(ClientJsValue::Undefined))
            }
            text if text.parse::<f64>().is_ok() => Ok(ClientJsValue::Number(
                text.parse::<f64>().expect("checked above"),
            )),
            _ => Err(ClientJsThrow::new(ClientJsValue::Object(
                std::sync::Arc::new(ClientJsObject {
                    identity: 0,
                    class_name: "SyntaxError".to_owned(),
                    subtype: Some(crate::units::u046a::cdp::RuntimeRemoteObjectSubtype::Error),
                    description: Some(format!("SyntaxError: unsupported expression {expression}")),
                    properties: vec![
                        ClientJsProperty::data(
                            "name",
                            ClientJsValue::String("SyntaxError".to_owned()),
                        ),
                        ClientJsProperty::data(
                            "message",
                            ClientJsValue::String(format!("unsupported expression {expression}")),
                        ),
                    ],
                    prototype: None,
                    semantic_reference: None,
                }),
            ))),
        }
    }

    async fn call_function(
        &self,
        _function_declaration: &str,
        _receiver: ClientJsValue,
        _arguments: Vec<ClientJsValue>,
        _cancellation: ClientCancellation,
    ) -> Result<ClientJsValue, ClientJsThrow> {
        Err(ClientJsThrow::new(ClientJsValue::Undefined))
    }

    async fn await_value(
        &self,
        value: ClientJsValue,
        _cancellation: ClientCancellation,
    ) -> Result<ClientJsValue, ClientJsThrow> {
        Ok(value)
    }
}

struct PendingResponseAllocation {
    session_id: ClientRuntimeSessionId,
    allocation: ClientObjectAllocation,
}

/// Executes Runtime requests while isolating object handles by DevTools session.
pub struct ClientRuntimeExecutor {
    sessions: HashMap<ClientRuntimeSessionId, ClientRuntimeSession>,
    response_allocations: HashMap<ClientRuntimeRequestId, PendingResponseAllocation>,
    limits: ClientRuntimeLimits,
    environment: Arc<dyn ClientRuntimeEnvironment>,
}

impl ClientRuntimeExecutor {
    pub fn new(
        limits: ClientRuntimeLimits,
        environment: Arc<dyn ClientRuntimeEnvironment>,
    ) -> Self {
        Self {
            sessions: HashMap::new(),
            response_allocations: HashMap::new(),
            limits,
            environment,
        }
    }

    /// Execute one request and preserve its source, generation, session, and request identities.
    pub async fn execute(
        &mut self,
        frame: &ClientRuntimeFrame,
        cancellation: Option<ClientCancellation>,
        defer_object_commit: bool,
    ) -> ClientRuntimeFrame {
        let ClientRuntimeFrame::Request {
            source_id,
            generation,
            session_id,
            request_id,
            command,
            ..
        } = frame
        else {
            return runtime_error_frame(
                frame_identity(frame),
                ClientRuntimeExecutionError::new(
                    ClientRuntimeErrorCode::InvalidRequest,
                    "Client Runtime executor requires a request frame",
                ),
            );
        };
        let identity = (
            source_id.clone(),
            generation.clone(),
            session_id.clone(),
            request_id.clone(),
        );
        let session = self.sessions.entry(session_id.clone()).or_insert_with(|| {
            ClientRuntimeSession::new(
                self.limits.max_objects_per_session,
                self.limits.max_properties_per_result,
            )
        });
        let allocation = session.begin_allocation();
        let result = session
            .execute(
                command,
                allocation,
                cancellation.clone(),
                self.environment.clone(),
            )
            .await;
        let outcome = match result {
            Ok(result) => {
                if cancellation
                    .as_ref()
                    .is_some_and(ClientCancellation::is_aborted)
                {
                    session.rollback(allocation);
                    Err(ClientRuntimeExecutionError::new(
                        ClientRuntimeErrorCode::Timeout,
                        "Client Runtime request was canceled",
                    ))
                } else {
                    let response = response_frame(
                        &identity,
                        ClientRuntimeOutcome::Ok {
                            ok: true,
                            result: result.clone(),
                        },
                    );
                    if serializable_byte_length(&response) > self.limits.max_response_bytes {
                        session.rollback(allocation);
                        Err(ClientRuntimeExecutionError::new(
                            ClientRuntimeErrorCode::ResultTooLarge,
                            "Client Runtime result exceeds the source-frame byte limit",
                        ))
                    } else if defer_object_commit {
                        if self.response_allocations.contains_key(request_id) {
                            session.rollback(allocation);
                            Err(ClientRuntimeExecutionError::new(
                                ClientRuntimeErrorCode::InvalidRequest,
                                "Client Runtime request id is already pending",
                            ))
                        } else {
                            self.response_allocations.insert(
                                request_id.clone(),
                                PendingResponseAllocation {
                                    session_id: session_id.clone(),
                                    allocation,
                                },
                            );
                            Ok(result)
                        }
                    } else {
                        session.commit_allocation(allocation);
                        Ok(result)
                    }
                }
            }
            Err(error) => {
                session.rollback(allocation);
                Err(error)
            }
        };
        match outcome {
            Ok(result) => response_frame(&identity, ClientRuntimeOutcome::Ok { ok: true, result }),
            Err(error) => response_frame(
                &identity,
                ClientRuntimeOutcome::Err {
                    ok: false,
                    error: runtime_error(&error),
                },
            ),
        }
    }

    /// Commit handles after the Worker accepts one Runtime response.
    pub fn acknowledge(
        &mut self,
        session_id: &ClientRuntimeSessionId,
        request_id: &ClientRuntimeRequestId,
    ) {
        let Some(pending) = self.response_allocations.get(request_id) else {
            return;
        };
        if pending.session_id != *session_id {
            return;
        }
        let allocation = pending.allocation;
        self.response_allocations.remove(request_id);
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.commit_allocation(allocation);
        }
    }

    /// Roll back handles from a canceled or otherwise unaccepted Runtime response.
    pub fn cancel(
        &mut self,
        session_id: &ClientRuntimeSessionId,
        request_id: &ClientRuntimeRequestId,
    ) {
        let Some(pending) = self.response_allocations.get(request_id) else {
            return;
        };
        if pending.session_id != *session_id {
            return;
        }
        let allocation = pending.allocation;
        self.response_allocations.remove(request_id);
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.rollback(allocation);
        }
    }

    /// Release all values retained for one closed DevTools connection.
    pub fn close_session(&mut self, session_id: &ClientRuntimeSessionId) {
        self.response_allocations
            .retain(|_, pending| pending.session_id != *session_id);
        if let Some(mut session) = self.sessions.remove(session_id) {
            session.close();
        }
    }

    /// Release one object group without closing the surrounding Runtime session.
    pub fn release_object_group(&mut self, session_id: &ClientRuntimeSessionId, group: &str) {
        if let Some(session) = self.sessions.get_mut(session_id) {
            session.release_object_group(group);
        }
    }

    /// Serialize one Console call for a specific DevTools Runtime session.
    pub fn console_event(
        &mut self,
        session_id: &ClientRuntimeSessionId,
        kind: RuntimeConsoleType,
        values: &[ClientJsValue],
        timestamp: f64,
        stack_trace: Option<RuntimeStackTrace>,
    ) -> Result<
        Option<RuntimeConsoleBackendEvent<ClientRemoteObjectHandle>>,
        ClientRuntimeExecutionError,
    > {
        let session = self.sessions.entry(session_id.clone()).or_insert_with(|| {
            ClientRuntimeSession::new(
                self.limits.max_objects_per_session,
                self.limits.max_properties_per_result,
            )
        });
        let allocation = session.begin_allocation();
        let result = (|| {
            let arguments = session.serialize_all(values, "console", allocation)?;
            let event = RuntimeConsoleBackendEvent::ConsoleApi(RuntimeConsoleEvent {
                kind,
                arguments,
                timestamp,
                context_id: None,
                stack_trace,
            });
            if serializable_byte_length(&event) + CONSOLE_EVENT_OVERHEAD_BYTES
                > self.limits.max_response_bytes
            {
                return Ok(None);
            }
            Ok(Some(event))
        })();
        match result {
            Ok(Some(event)) => {
                session.commit_allocation(allocation);
                Ok(Some(event))
            }
            Ok(None) => {
                session.rollback(allocation);
                Ok(None)
            }
            Err(error) => {
                session.rollback(allocation);
                Err(error)
            }
        }
    }

    /// Serialize one uncaught Client exception for a DevTools Runtime session.
    pub fn exception_event(
        &mut self,
        session_id: &ClientRuntimeSessionId,
        error: &ClientJsValue,
        timestamp: f64,
        stack_trace: Option<RuntimeStackTrace>,
    ) -> Result<
        Option<RuntimeConsoleBackendEvent<ClientRemoteObjectHandle>>,
        ClientRuntimeExecutionError,
    > {
        let session = self.sessions.entry(session_id.clone()).or_insert_with(|| {
            ClientRuntimeSession::new(
                self.limits.max_objects_per_session,
                self.limits.max_properties_per_result,
            )
        });
        let allocation = session.begin_allocation();
        let result = (|| {
            let details = session.describe_exception(
                error,
                Some("console"),
                stack_trace,
                Some(allocation),
                self.environment.as_ref(),
            )?;
            let event = RuntimeConsoleBackendEvent::Exception(RuntimeExceptionEvent {
                timestamp,
                context_id: None,
                details,
            });
            if serializable_byte_length(&event) + CONSOLE_EVENT_OVERHEAD_BYTES
                > self.limits.max_response_bytes
            {
                return Ok(None);
            }
            Ok(Some(event))
        })();
        match result {
            Ok(Some(event)) => {
                session.commit_allocation(allocation);
                Ok(Some(event))
            }
            Ok(None) => {
                session.rollback(allocation);
                Ok(None)
            }
            Err(error) => {
                session.rollback(allocation);
                Err(error)
            }
        }
    }

    /// Release all sessions when a source generation ends or reconnects.
    pub fn reset(&mut self) {
        self.response_allocations.clear();
        for session in self.sessions.values_mut() {
            session.close();
        }
        self.sessions.clear();
    }

    fn session(&mut self, session_id: &ClientRuntimeSessionId) -> &mut ClientRuntimeSession {
        self.sessions.entry(session_id.clone()).or_insert_with(|| {
            ClientRuntimeSession::new(
                self.limits.max_objects_per_session,
                self.limits.max_properties_per_result,
            )
        })
    }
}

struct ClientRuntimeSession {
    objects: ClientObjectStore,
    max_properties: usize,
}

impl ClientRuntimeSession {
    fn new(max_objects: usize, max_properties: usize) -> Self {
        Self {
            objects: ClientObjectStore::new(max_objects),
            max_properties,
        }
    }

    fn begin_allocation(&mut self) -> ClientObjectAllocation {
        self.objects.begin_allocation()
    }

    fn commit_allocation(&mut self, allocation: ClientObjectAllocation) {
        self.objects.commit_allocation(allocation);
    }

    fn rollback(&mut self, allocation: ClientObjectAllocation) {
        self.objects.rollback(allocation);
    }

    async fn execute(
        &mut self,
        command: &ClientRuntimeCommand,
        allocation: ClientObjectAllocation,
        cancellation: Option<ClientCancellation>,
        environment: Arc<dyn ClientRuntimeEnvironment>,
    ) -> Result<ClientRuntimeResult, ClientRuntimeExecutionError> {
        match command {
            ClientRuntimeCommand::Evaluate { request } => {
                let completion = self
                    .evaluate(request, allocation, cancellation, environment)
                    .await?;
                Ok(ClientRuntimeResult::Evaluate { completion })
            }
            ClientRuntimeCommand::GetProperties { request } => {
                let (properties, internal_properties) = self.get_properties(request, allocation)?;
                Ok(ClientRuntimeResult::GetProperties {
                    properties,
                    internal_properties,
                    exception_details: None,
                })
            }
            ClientRuntimeCommand::CallFunction { request } => {
                let completion = self
                    .call_function(request, allocation, cancellation, environment)
                    .await?;
                Ok(ClientRuntimeResult::CallFunction { completion })
            }
            ClientRuntimeCommand::AwaitPromise { request } => {
                let completion = self
                    .await_promise(request, allocation, cancellation, environment)
                    .await?;
                Ok(ClientRuntimeResult::AwaitPromise { completion })
            }
            ClientRuntimeCommand::ReleaseObject { handle } => {
                self.objects.release(handle);
                Ok(ClientRuntimeResult::ReleaseObject)
            }
            ClientRuntimeCommand::ReleaseObjectGroup { object_group } => {
                self.release_object_group(object_group);
                Ok(ClientRuntimeResult::ReleaseObjectGroup)
            }
            ClientRuntimeCommand::GlobalLexicalScopeNames => {
                Ok(ClientRuntimeResult::GlobalLexicalScopeNames { names: Vec::new() })
            }
        }
    }

    fn close(&mut self) {
        self.objects.clear();
    }

    fn release_object_group(&mut self, group: &str) {
        self.objects.release_group(group);
    }

    fn serialize_all(
        &mut self,
        values: &[ClientJsValue],
        group: &str,
        allocation: ClientObjectAllocation,
    ) -> Result<Vec<crate::units::u046a::cdp::ClientRuntimeRemoteObject>, ClientRuntimeExecutionError>
    {
        values
            .iter()
            .map(|value| {
                self.objects.serialize(
                    value,
                    &ClientRuntimeObjectOptions {
                        group: Some(group.to_owned()),
                        generate_preview: Some(true),
                        return_by_value: None,
                    },
                    Some(allocation),
                )
            })
            .collect()
    }

    fn describe_exception(
        &mut self,
        error: &ClientJsValue,
        group: Option<&str>,
        stack_trace: Option<RuntimeStackTrace>,
        allocation: Option<ClientObjectAllocation>,
        environment: &dyn ClientRuntimeEnvironment,
    ) -> Result<ClientRuntimeExceptionDetails, ClientRuntimeExecutionError> {
        let resolved = stack_trace.or_else(|| environment.error_stack(error));
        let first = resolved
            .as_ref()
            .and_then(|stack| stack.call_frames.first());
        let exception = self.objects.serialize(
            error,
            &ClientRuntimeObjectOptions {
                group: group.map(str::to_owned),
                generate_preview: None,
                return_by_value: None,
            },
            allocation,
        )?;
        Ok(RuntimeExceptionDetails {
            text: "Uncaught".to_owned(),
            line_number: first.map(|frame| frame.line_number).unwrap_or(0),
            column_number: first.map(|frame| frame.column_number).unwrap_or(0),
            url: first
                .map(|frame| frame.url.clone())
                .or_else(|| environment.current_url()),
            stack_trace: resolved,
            exception: Some(exception),
        })
    }

    async fn evaluate(
        &mut self,
        request: &crate::units::u046a::cdp::RuntimeEvaluateRequest,
        allocation: ClientObjectAllocation,
        cancellation: Option<ClientCancellation>,
        environment: Arc<dyn ClientRuntimeEnvironment>,
    ) -> Result<ClientRuntimeCompletion, ClientRuntimeExecutionError> {
        let cancel = cancellation.clone().unwrap_or_default();
        let evaluated = environment
            .evaluate(&request.expression, cancel.clone())
            .await;
        let value = match evaluated {
            Ok(value) => value,
            Err(error) => {
                return self.exception(
                    error,
                    request.object_group.as_deref(),
                    allocation,
                    environment.as_ref(),
                );
            }
        };
        let value = if request.await_promise == Some(true) {
            match await_with_cancellation(value, environment.clone(), cancel, request.timeout_ms)
                .await
            {
                Ok(value) => value,
                Err(AwaitFailure::Thrown(error)) => {
                    return self.exception(
                        error,
                        request.object_group.as_deref(),
                        allocation,
                        environment.as_ref(),
                    );
                }
                Err(AwaitFailure::Transport(error)) => return Err(error),
            }
        } else {
            value
        };
        self.completion(
            &value,
            allocation,
            request.object_group.as_deref(),
            request.generate_preview,
            request.return_by_value,
        )
    }

    async fn call_function(
        &mut self,
        request: &crate::units::u046a::cdp::RuntimeCallFunctionRequest<ClientRemoteObjectHandle>,
        allocation: ClientObjectAllocation,
        cancellation: Option<ClientCancellation>,
        environment: Arc<dyn ClientRuntimeEnvironment>,
    ) -> Result<ClientRuntimeCompletion, ClientRuntimeExecutionError> {
        let receiver = match &request.receiver {
            Some(handle) => self.objects.get(handle)?,
            None => {
                ClientJsValue::Object(std::sync::Arc::new(ClientJsObject::plain(0, Vec::new())))
            }
        };
        let inherited_group = match &request.receiver {
            Some(handle) => self.objects.group(handle)?,
            None => None,
        };
        let group = request
            .object_group
            .as_deref()
            .or(inherited_group.as_deref());
        let arguments = request
            .arguments
            .clone()
            .unwrap_or_default()
            .iter()
            .map(|argument| self.resolve_argument(argument))
            .collect::<Result<Vec<_>, _>>()?;
        let cancel = cancellation.clone().unwrap_or_default();
        let value = match environment
            .call_function(
                &request.function_declaration,
                receiver,
                arguments,
                cancel.clone(),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => return self.exception(error, group, allocation, environment.as_ref()),
        };
        let value = if request.await_promise == Some(true) {
            match await_with_cancellation(value, environment.clone(), cancel, None).await {
                Ok(value) => value,
                Err(AwaitFailure::Thrown(error)) => {
                    return self.exception(error, group, allocation, environment.as_ref());
                }
                Err(AwaitFailure::Transport(error)) => return Err(error),
            }
        } else {
            value
        };
        self.completion(
            &value,
            allocation,
            group,
            request.generate_preview,
            request.return_by_value,
        )
    }

    async fn await_promise(
        &mut self,
        request: &crate::units::u046a::cdp::RuntimeAwaitPromiseRequest<ClientRemoteObjectHandle>,
        allocation: ClientObjectAllocation,
        cancellation: Option<ClientCancellation>,
        environment: Arc<dyn ClientRuntimeEnvironment>,
    ) -> Result<ClientRuntimeCompletion, ClientRuntimeExecutionError> {
        let group = self.objects.group(&request.promise)?;
        let promise = self.objects.get(&request.promise)?;
        let cancel = cancellation.clone().unwrap_or_default();
        let value = match await_with_cancellation(promise, environment.clone(), cancel, None).await
        {
            Ok(value) => value,
            Err(AwaitFailure::Thrown(error)) => {
                return self.exception(error, group.as_deref(), allocation, environment.as_ref());
            }
            Err(AwaitFailure::Transport(error)) => return Err(error),
        };
        self.completion(
            &value,
            allocation,
            group.as_deref(),
            request.generate_preview,
            request.return_by_value,
        )
    }

    fn resolve_argument(
        &mut self,
        argument: &RuntimeCallArgument<ClientRemoteObjectHandle>,
    ) -> Result<ClientJsValue, ClientRuntimeExecutionError> {
        match argument {
            RuntimeCallArgument::Value { value } => Ok(client_value_from_json(value)),
            RuntimeCallArgument::Object { handle } => self.objects.get(handle),
            RuntimeCallArgument::Undefined => Ok(ClientJsValue::Undefined),
            RuntimeCallArgument::Unserializable { value } => parse_unserializable(value),
        }
    }

    fn exception(
        &mut self,
        thrown: ClientJsThrow,
        group: Option<&str>,
        allocation: ClientObjectAllocation,
        environment: &dyn ClientRuntimeEnvironment,
    ) -> Result<ClientRuntimeCompletion, ClientRuntimeExecutionError> {
        let details = self.describe_exception(
            &thrown.value,
            group,
            thrown.stack_trace,
            Some(allocation),
            environment,
        )?;
        let result = self.objects.serialize(
            &thrown.value,
            &ClientRuntimeObjectOptions {
                group: group.map(str::to_owned),
                generate_preview: None,
                return_by_value: None,
            },
            Some(allocation),
        )?;
        Ok(ClientRuntimeCompletion {
            result,
            exception_details: Some(details),
        })
    }

    fn completion(
        &mut self,
        value: &ClientJsValue,
        allocation: ClientObjectAllocation,
        group: Option<&str>,
        generate_preview: Option<bool>,
        return_by_value: Option<bool>,
    ) -> Result<ClientRuntimeCompletion, ClientRuntimeExecutionError> {
        Ok(ClientRuntimeCompletion {
            result: self.objects.serialize(
                value,
                &ClientRuntimeObjectOptions {
                    group: group.map(str::to_owned),
                    generate_preview,
                    return_by_value,
                },
                Some(allocation),
            )?,
            exception_details: None,
        })
    }

    fn get_properties(
        &mut self,
        request: &crate::units::u046a::cdp::RuntimeGetPropertiesRequest<ClientRemoteObjectHandle>,
        allocation: ClientObjectAllocation,
    ) -> Result<
        (
            Vec<crate::units::u046a::cdp::ClientRuntimePropertyDescriptor>,
            Option<Vec<crate::units::u046a::cdp::ClientRuntimeInternalPropertyDescriptor>>,
        ),
        ClientRuntimeExecutionError,
    > {
        let raw = self.objects.get(&request.handle)?;
        if !raw.is_object_like() {
            return Ok((Vec::new(), None));
        }
        let group = self.objects.group(&request.handle)?;
        let mut properties = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut own = true;
        let mut owners = Vec::new();
        match &raw {
            ClientJsValue::Object(object) => {
                owners.push(object.clone());
                if request.own_properties != Some(true) {
                    owners.extend(prototype_chain(object));
                }
            }
            ClientJsValue::Function(function) => {
                // Function objects are represented by their own property list; their prototype is
                // mirrored explicitly when available.
                let object = Arc_owner_function_object(function);
                owners.push(object);
                if request.own_properties != Some(true) {
                    if let Some(prototype) = &function.prototype {
                        owners.push(prototype.clone());
                        owners.extend(prototype_chain(prototype));
                    }
                }
            }
            ClientJsValue::Symbol { .. } => {}
            _ => {}
        }
        if owners.len() > self.max_properties {
            return Err(ClientRuntimeExecutionError::new(
                ClientRuntimeErrorCode::ResultTooLarge,
                "Client prototype traversal exceeded its configured limit",
            ));
        }
        for owner in owners {
            for property in &owner.properties {
                if !seen.insert(property.name.clone()) {
                    continue;
                }
                if request.non_indexed_properties_only == Some(true)
                    && is_array_index(&property.name)
                {
                    continue;
                }
                let accessor = matches!(property.kind, ClientJsPropertyKind::Accessor { .. });
                if request.accessor_properties_only == Some(true) && !accessor {
                    continue;
                }
                if properties.len() >= self.max_properties {
                    return Err(ClientRuntimeExecutionError::new(
                        ClientRuntimeErrorCode::ResultTooLarge,
                        format!(
                            "Client property result exceeds the configured {}-property limit",
                            self.max_properties
                        ),
                    ));
                }
                properties.push(self.property_descriptor(
                    property,
                    group.as_deref(),
                    own,
                    request.generate_preview == Some(true),
                    allocation,
                )?);
            }
            own = false;
        }
        if request.accessor_properties_only == Some(true) {
            return Ok((properties, None));
        }
        let prototype_value = match &raw {
            ClientJsValue::Object(object) => object
                .prototype
                .clone()
                .map(|prototype| ClientJsValue::Object(prototype)),
            ClientJsValue::Function(function) => function
                .prototype
                .clone()
                .map(|prototype| ClientJsValue::Object(prototype)),
            _ => None,
        };
        let internal_properties = match prototype_value {
            Some(prototype) => Some(vec![RuntimeInternalPropertyDescriptor {
                name: "[[Prototype]]".to_owned(),
                value: Some(self.objects.serialize(
                    &prototype,
                    &ClientRuntimeObjectOptions {
                        group,
                        generate_preview: request.generate_preview,
                        return_by_value: None,
                    },
                    Some(allocation),
                )?),
            }]),
            None => Some(Vec::new()),
        };
        Ok((properties, internal_properties))
    }

    fn property_descriptor(
        &mut self,
        property: &ClientJsProperty,
        group: Option<&str>,
        own: bool,
        generate_preview: bool,
        allocation: ClientObjectAllocation,
    ) -> Result<RuntimePropertyDescriptor<ClientRemoteObjectHandle>, ClientRuntimeExecutionError>
    {
        let serialize_options = ClientRuntimeObjectOptions {
            group: group.map(str::to_owned),
            generate_preview: Some(generate_preview),
            return_by_value: None,
        };
        let symbol = property
            .symbol
            .as_ref()
            .map(|description| {
                self.objects.serialize(
                    &ClientJsValue::Symbol {
                        description: Some(description.clone()),
                    },
                    &ClientRuntimeObjectOptions {
                        group: group.map(str::to_owned),
                        generate_preview: None,
                        return_by_value: None,
                    },
                    Some(allocation),
                )
            })
            .transpose()?;
        let mut descriptor = RuntimePropertyDescriptor {
            name: property.name.clone(),
            value: None,
            writable: None,
            get: None,
            set: None,
            configurable: property.configurable,
            enumerable: property.enumerable,
            was_thrown: None,
            is_own: Some(own),
            symbol,
        };
        match &property.kind {
            ClientJsPropertyKind::Data { value, writable } => {
                descriptor.value = Some(self.objects.serialize(
                    value,
                    &serialize_options,
                    Some(allocation),
                )?);
                descriptor.writable = Some(*writable);
            }
            ClientJsPropertyKind::Accessor { get, set } => {
                if let Some(get) = get {
                    descriptor.get = Some(self.objects.serialize(
                        &ClientJsValue::Function(get.clone()),
                        &serialize_options,
                        Some(allocation),
                    )?);
                }
                if let Some(set) = set {
                    descriptor.set = Some(self.objects.serialize(
                        &ClientJsValue::Function(set.clone()),
                        &serialize_options,
                        Some(allocation),
                    )?);
                }
            }
        }
        Ok(descriptor)
    }
}

fn Arc_owner_function_object(function: &ClientJsFunction) -> std::sync::Arc<ClientJsObject> {
    std::sync::Arc::new(ClientJsObject {
        identity: 0,
        class_name: if function.name.is_empty() {
            "Function".to_owned()
        } else {
            function.name.clone()
        },
        subtype: None,
        description: Some(function.source.clone()),
        properties: function.properties.clone(),
        prototype: function.prototype.clone(),
        semantic_reference: function.semantic_reference.clone(),
    })
}

enum AwaitFailure {
    Thrown(ClientJsThrow),
    Transport(ClientRuntimeExecutionError),
}

async fn await_with_cancellation(
    value: ClientJsValue,
    environment: Arc<dyn ClientRuntimeEnvironment>,
    cancellation: ClientCancellation,
    timeout_ms: Option<f64>,
) -> Result<ClientJsValue, AwaitFailure> {
    if cancellation.is_aborted() {
        return Err(AwaitFailure::Transport(ClientRuntimeExecutionError::new(
            ClientRuntimeErrorCode::Timeout,
            "Client Runtime request was canceled",
        )));
    }
    let awaiter = environment.await_value(value, cancellation.clone());
    tokio::pin!(awaiter);
    tokio::select! {
        result = &mut awaiter => result.map_err(AwaitFailure::Thrown),
        _ = cancellation.notified() => Err(AwaitFailure::Transport(ClientRuntimeExecutionError::new(
            ClientRuntimeErrorCode::Timeout,
            "Client Runtime request was canceled",
        ))),
        _ = async {
            if let Some(milliseconds) = timeout_ms {
                tokio::time::sleep(Duration::from_millis(milliseconds.max(0.0) as u64)).await;
            } else {
                std::future::pending::<()>().await;
            }
        } => Err(AwaitFailure::Transport(ClientRuntimeExecutionError::new(
            ClientRuntimeErrorCode::Timeout,
            format!("Client evaluation exceeded {}ms", timeout_ms.unwrap_or_default()),
        ))),
    }
}

fn response_frame(
    identity: &(
        crate::units::u046a::ids::InspectorSourceId,
        crate::units::u046a::ids::InspectorSourceGeneration,
        ClientRuntimeSessionId,
        ClientRuntimeRequestId,
    ),
    outcome: ClientRuntimeOutcome,
) -> ClientRuntimeFrame {
    ClientRuntimeFrame::Response {
        v: INSPECTOR_PROTOCOL_VERSION,
        source_id: identity.0.clone(),
        generation: identity.1.clone(),
        session_id: identity.2.clone(),
        request_id: identity.3.clone(),
        outcome,
    }
}

fn runtime_error(error: &ClientRuntimeExecutionError) -> ClientRuntimeError {
    ClientRuntimeError {
        code: error.code.clone(),
        message: error
            .message
            .chars()
            .take(MAX_RUNTIME_ERROR_MESSAGE_LENGTH)
            .collect(),
    }
}

fn runtime_error_frame(
    identity: (
        crate::units::u046a::ids::InspectorSourceId,
        crate::units::u046a::ids::InspectorSourceGeneration,
        ClientRuntimeSessionId,
        ClientRuntimeRequestId,
    ),
    error: ClientRuntimeExecutionError,
) -> ClientRuntimeFrame {
    response_frame(
        &identity,
        ClientRuntimeOutcome::Err {
            ok: false,
            error: runtime_error(&error),
        },
    )
}

fn frame_identity(
    frame: &ClientRuntimeFrame,
) -> (
    crate::units::u046a::ids::InspectorSourceId,
    crate::units::u046a::ids::InspectorSourceGeneration,
    ClientRuntimeSessionId,
    ClientRuntimeRequestId,
) {
    match frame {
        ClientRuntimeFrame::Request {
            source_id,
            generation,
            session_id,
            request_id,
            ..
        }
        | ClientRuntimeFrame::Cancel {
            source_id,
            generation,
            session_id,
            request_id,
            ..
        }
        | ClientRuntimeFrame::Response {
            source_id,
            generation,
            session_id,
            request_id,
            ..
        }
        | ClientRuntimeFrame::ResponseAcknowledged {
            source_id,
            generation,
            session_id,
            request_id,
            ..
        } => (
            source_id.clone(),
            generation.clone(),
            session_id.clone(),
            request_id.clone(),
        ),
        ClientRuntimeFrame::SessionClosed {
            source_id,
            generation,
            session_id,
            ..
        } => (
            source_id.clone(),
            generation.clone(),
            session_id.clone(),
            ClientRuntimeRequestId::new("invalid-request").expect("static valid id"),
        ),
    }
}

/// Parse JavaScript's unserializable primitive spellings used by Runtime call arguments.
pub fn parse_unserializable(value: &str) -> Result<ClientJsValue, ClientRuntimeExecutionError> {
    match value {
        "NaN" => return Ok(ClientJsValue::Number(f64::NAN)),
        "Infinity" => return Ok(ClientJsValue::Number(f64::INFINITY)),
        "-Infinity" => return Ok(ClientJsValue::Number(f64::NEG_INFINITY)),
        "-0" => return Ok(ClientJsValue::Number(-0.0)),
        _ => {}
    }
    if let Some(digits) = value.strip_suffix('n') {
        let unsigned = digits.strip_prefix('-').unwrap_or(digits);
        let canonical = unsigned == "0"
            || (!unsigned.starts_with('0') && unsigned.bytes().all(|byte| byte.is_ascii_digit()));
        if !unsigned.is_empty() && canonical {
            return Ok(ClientJsValue::BigInt(digits.to_owned()));
        }
    }
    Err(ClientRuntimeExecutionError::new(
        ClientRuntimeErrorCode::InvalidRequest,
        format!(
            "Unsupported unserializable value {}",
            Value::String(value.to_owned())
        ),
    ))
}

/// Convert JSON call arguments into mirror values.
pub fn client_value_from_json(value: &Value) -> ClientJsValue {
    match value {
        Value::Null => ClientJsValue::Null,
        Value::Bool(boolean) => ClientJsValue::Boolean(*boolean),
        Value::Number(number) => ClientJsValue::Number(number.as_f64().unwrap_or(f64::NAN)),
        Value::String(text) => ClientJsValue::String(text.clone()),
        Value::Array(items) => {
            let properties = items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    ClientJsProperty::data(index.to_string(), client_value_from_json(item))
                })
                .chain(std::iter::once(ClientJsProperty::data(
                    "length",
                    ClientJsValue::Number(items.len() as f64),
                )))
                .collect();
            ClientJsValue::Object(std::sync::Arc::new(ClientJsObject {
                identity: 0,
                class_name: "Array".to_owned(),
                subtype: Some(crate::units::u046a::cdp::RuntimeRemoteObjectSubtype::Array),
                description: None,
                properties,
                prototype: None,
                semantic_reference: None,
            }))
        }
        Value::Object(object) => ClientJsValue::Object(std::sync::Arc::new(ClientJsObject::plain(
            0,
            object
                .iter()
                .map(|(key, value)| {
                    ClientJsProperty::data(key.clone(), client_value_from_json(value))
                })
                .collect(),
        ))),
    }
}
