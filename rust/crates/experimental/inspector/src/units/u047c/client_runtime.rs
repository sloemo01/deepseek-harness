//! RuntimeBackend over the typed Worker-to-Client transport.

use dsh_prelude::async_trait;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use crate::units::u046a::cdp::{
    ClientRuntimeCommand, ClientRuntimeResult, RuntimeAwaitPromiseRequest, RuntimeCallArgument,
    RuntimeCallFunctionRequest, RuntimeCompletion, RuntimeEvaluateRequest, RuntimeExecutionContext,
    RuntimeGetPropertiesRequest, RuntimeProperties,
};
use crate::units::u046a::ids::{
    ClientRemoteObjectHandle, ClientRuntimeSessionId, RuntimeBackendObjectHandle, RuntimeScriptKey,
};
use crate::units::u047b::realm::{RealmBackendResult, RuntimeBackend};

use super::client_values::{
    client_completion, client_exception, client_handle, client_internal_property, client_property,
};
use super::realm_model::{ClientRuntimeRouterFacade, ClientRuntimeTarget};

/// Allocates one shared script identity namespace for all backends in a Client realm.
pub struct ClientScriptIdentity {
    context_id: i64,
    public_by_local: Mutex<HashMap<RuntimeScriptKey, RuntimeScriptKey>>,
}

impl ClientScriptIdentity {
    pub fn new(context_id: i64) -> Self {
        Self {
            context_id,
            public_by_local: Mutex::new(HashMap::new()),
        }
    }

    /// Convert a Client-local key to the realm's public Runtime script key.
    pub fn to_runtime(&self, local_key: RuntimeScriptKey) -> RuntimeScriptKey {
        let mut mappings = self
            .public_by_local
            .lock()
            .expect("client script identity map poisoned");
        if let Some(existing) = mappings.get(&local_key) {
            return existing.clone();
        }
        let script_key = RuntimeScriptKey::new(format!(
            "client:{}:{}",
            self.context_id.abs(),
            mappings.len() + 1
        ))
        .expect("generated client script keys satisfy the opaque id shape");
        mappings.insert(local_key, script_key.clone());
        script_key
    }
}

/// Adapts one connection-local Client Runtime session to the common backend API.
pub struct ClientRuntimeBackend {
    target: ClientRuntimeTarget,
    session_id: ClientRuntimeSessionId,
    router: Arc<dyn ClientRuntimeRouterFacade>,
    script_ids: Arc<ClientScriptIdentity>,
    closed: AtomicBool,
}

impl ClientRuntimeBackend {
    pub fn new(
        target: ClientRuntimeTarget,
        session_id: ClientRuntimeSessionId,
        router: Arc<dyn ClientRuntimeRouterFacade>,
        script_ids: Arc<ClientScriptIdentity>,
    ) -> Self {
        Self {
            target,
            session_id,
            router,
            script_ids,
            closed: AtomicBool::new(false),
        }
    }

    /// Close this connection's session and reject further requests.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.router
            .close_target_session(&self.target, &self.session_id);
    }

    fn mapper(&self) -> Arc<dyn Fn(RuntimeScriptKey) -> RuntimeScriptKey + Send + Sync> {
        let script_ids = self.script_ids.clone();
        Arc::new(move |key| script_ids.to_runtime(key))
    }

    async fn request(
        &self,
        command: ClientRuntimeCommand,
    ) -> RealmBackendResult<ClientRuntimeResult> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("Client realm session is closed".to_owned());
        }
        self.router
            .request(&self.target, &self.session_id, command)
            .await
    }
}

#[async_trait]
impl RuntimeBackend for ClientRuntimeBackend {
    async fn enable(&self) -> RealmBackendResult<()> {
        Ok(())
    }

    async fn disable(&self) -> RealmBackendResult<()> {
        self.router
            .close_target_session(&self.target, &self.session_id);
        Ok(())
    }

    async fn evaluate(
        &self,
        request: &RuntimeEvaluateRequest,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>> {
        assert_client_evaluation_options(request)?;
        let mut supported = request.clone();
        supported.context = None;
        supported.throw_on_side_effect = None;
        supported.serialization_options = None;
        let result = self
            .request(ClientRuntimeCommand::Evaluate { request: supported })
            .await?;
        let completion = match result {
            ClientRuntimeResult::Evaluate { completion } => completion,
            other => {
                return Err(format!(
                    "Client Runtime returned {} for evaluate",
                    client_runtime_result_op(&other)
                ));
            }
        };
        let mapper = self.mapper();
        Ok(client_completion(&completion, mapper.as_ref()))
    }

    async fn get_properties(
        &self,
        request: &RuntimeGetPropertiesRequest<RuntimeBackendObjectHandle>,
    ) -> RealmBackendResult<RuntimeProperties<RuntimeBackendObjectHandle>> {
        let result = self
            .request(ClientRuntimeCommand::GetProperties {
                request: RuntimeGetPropertiesRequest {
                    handle: client_handle(request.handle.as_str()),
                    own_properties: request.own_properties,
                    accessor_properties_only: request.accessor_properties_only,
                    generate_preview: request.generate_preview,
                    non_indexed_properties_only: request.non_indexed_properties_only,
                },
            })
            .await?;
        let (properties, internal_properties, exception_details) = match result {
            ClientRuntimeResult::GetProperties {
                properties,
                internal_properties,
                exception_details,
            } => (properties, internal_properties, exception_details),
            other => {
                return Err(format!(
                    "Client Runtime returned {} for get-properties",
                    client_runtime_result_op(&other)
                ));
            }
        };
        let mapper = self.mapper();
        Ok(RuntimeProperties {
            properties: properties.iter().map(client_property).collect(),
            internal_properties: internal_properties
                .map(|values| values.iter().map(client_internal_property).collect()),
            private_properties: None,
            exception_details: exception_details
                .as_ref()
                .map(|details| client_exception(details, mapper.as_ref())),
        })
    }

    async fn call_function(
        &self,
        request: &RuntimeCallFunctionRequest<RuntimeBackendObjectHandle>,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>> {
        assert_client_call_options(request)?;
        let command = ClientRuntimeCommand::CallFunction {
            request: crate::units::u046a::cdp::RuntimeCallFunctionRequest {
                function_declaration: request.function_declaration.clone(),
                context: None,
                receiver: request
                    .receiver
                    .as_ref()
                    .map(|handle| client_handle(handle.as_str())),
                arguments: request
                    .arguments
                    .as_ref()
                    .map(|arguments| arguments.iter().map(argument_to_client).collect()),
                object_group: request.object_group.clone(),
                silent: request.silent,
                return_by_value: request.return_by_value,
                generate_preview: request.generate_preview,
                user_gesture: request.user_gesture,
                await_promise: request.await_promise,
                throw_on_side_effect: None,
                serialization_options: None,
            },
        };
        let result = self.request(command).await?;
        let completion = match result {
            ClientRuntimeResult::CallFunction { completion } => completion,
            other => {
                return Err(format!(
                    "Client Runtime returned {} for call-function",
                    client_runtime_result_op(&other)
                ));
            }
        };
        let mapper = self.mapper();
        Ok(client_completion(&completion, mapper.as_ref()))
    }

    async fn await_promise(
        &self,
        request: &RuntimeAwaitPromiseRequest<RuntimeBackendObjectHandle>,
    ) -> RealmBackendResult<RuntimeCompletion<RuntimeBackendObjectHandle>> {
        let result = self
            .request(ClientRuntimeCommand::AwaitPromise {
                request: crate::units::u046a::cdp::RuntimeAwaitPromiseRequest {
                    promise: client_handle(request.promise.as_str()),
                    return_by_value: request.return_by_value,
                    generate_preview: request.generate_preview,
                },
            })
            .await?;
        let completion = match result {
            ClientRuntimeResult::AwaitPromise { completion } => completion,
            other => {
                return Err(format!(
                    "Client Runtime returned {} for await-promise",
                    client_runtime_result_op(&other)
                ));
            }
        };
        let mapper = self.mapper();
        Ok(client_completion(&completion, mapper.as_ref()))
    }

    async fn global_lexical_scope_names(
        &self,
        context: Option<&RuntimeExecutionContext>,
    ) -> RealmBackendResult<Vec<String>> {
        if context.is_some() {
            return Err("Client Runtime does not support native execution contexts".to_owned());
        }
        let result = self
            .request(ClientRuntimeCommand::GlobalLexicalScopeNames)
            .await?;
        match result {
            ClientRuntimeResult::GlobalLexicalScopeNames { names } => Ok(names),
            other => Err(format!(
                "Client Runtime returned {} for global-lexical-scope-names",
                client_runtime_result_op(&other)
            )),
        }
    }

    async fn release_object(&self, handle: &RuntimeBackendObjectHandle) -> RealmBackendResult<()> {
        let result = self
            .request(ClientRuntimeCommand::ReleaseObject {
                handle: client_handle(handle.as_str()),
            })
            .await?;
        match result {
            ClientRuntimeResult::ReleaseObject => Ok(()),
            other => Err(format!(
                "Client Runtime returned {} for release-object",
                client_runtime_result_op(&other)
            )),
        }
    }

    async fn release_object_group(&self, group: &str) -> RealmBackendResult<()> {
        let result = self
            .request(ClientRuntimeCommand::ReleaseObjectGroup {
                object_group: group.to_owned(),
            })
            .await?;
        match result {
            ClientRuntimeResult::ReleaseObjectGroup => Ok(()),
            other => Err(format!(
                "Client Runtime returned {} for release-object-group",
                client_runtime_result_op(&other)
            )),
        }
    }
}

fn argument_to_client(
    value: &RuntimeCallArgument<RuntimeBackendObjectHandle>,
) -> RuntimeCallArgument<ClientRemoteObjectHandle> {
    match value {
        RuntimeCallArgument::Value { value } => RuntimeCallArgument::Value {
            value: value.clone(),
        },
        RuntimeCallArgument::Unserializable { value } => RuntimeCallArgument::Unserializable {
            value: value.clone(),
        },
        RuntimeCallArgument::Object { handle } => RuntimeCallArgument::Object {
            handle: client_handle(handle.as_str()),
        },
        RuntimeCallArgument::Undefined => RuntimeCallArgument::Undefined,
    }
}

fn client_runtime_result_op(result: &ClientRuntimeResult) -> &'static str {
    match result {
        ClientRuntimeResult::Evaluate { .. } => "evaluate",
        ClientRuntimeResult::GetProperties { .. } => "get-properties",
        ClientRuntimeResult::CallFunction { .. } => "call-function",
        ClientRuntimeResult::AwaitPromise { .. } => "await-promise",
        ClientRuntimeResult::ReleaseObject => "release-object",
        ClientRuntimeResult::ReleaseObjectGroup => "release-object-group",
        ClientRuntimeResult::GlobalLexicalScopeNames { .. } => "global-lexical-scope-names",
    }
}

fn assert_client_evaluation_options(request: &RuntimeEvaluateRequest) -> RealmBackendResult<()> {
    if request.context.is_some() {
        return Err("Client Runtime does not support native execution contexts".to_owned());
    }
    if request.throw_on_side_effect == Some(true) {
        return Err("Client Runtime does not support throwOnSideEffect".to_owned());
    }
    if request.serialization_options.is_some() {
        return Err("Client Runtime does not support serializationOptions".to_owned());
    }
    if request.disable_breaks == Some(true) {
        return Err("Client Runtime does not support disableBreaks".to_owned());
    }
    if request.allow_unsafe_eval_blocked_by_csp == Some(true) {
        return Err("Client Runtime cannot bypass the page Content Security Policy".to_owned());
    }
    if request.timeout_ms.is_some() && request.await_promise != Some(true) {
        return Err("Client Runtime supports timeout only when awaitPromise is enabled".to_owned());
    }
    Ok(())
}

fn assert_client_call_options(
    request: &RuntimeCallFunctionRequest<RuntimeBackendObjectHandle>,
) -> RealmBackendResult<()> {
    if request.context.is_some() {
        return Err("Client Runtime does not support native execution contexts".to_owned());
    }
    if request.throw_on_side_effect == Some(true) {
        return Err("Client Runtime does not support throwOnSideEffect".to_owned());
    }
    if request.serialization_options.is_some() {
        return Err("Client Runtime does not support serializationOptions".to_owned());
    }
    if request.user_gesture == Some(true) {
        return Err("Client Runtime does not support userGesture".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_identity_is_stable_and_context_scoped() {
        let identity = ClientScriptIdentity::new(-7);
        let local = RuntimeScriptKey::new("bundle").expect("id");
        let first = identity.to_runtime(local.clone());
        assert_eq!(first.as_str(), "client:7:1");
        assert_eq!(identity.to_runtime(local), first);
        let second = identity.to_runtime(RuntimeScriptKey::new("other").expect("id"));
        assert_eq!(second.as_str(), "client:7:2");
    }

    #[test]
    fn rejects_unsupported_evaluate_options_with_exact_messages() {
        let request = RuntimeEvaluateRequest {
            expression: "1".to_owned(),
            context: None,
            object_group: None,
            include_command_line_api: None,
            silent: None,
            return_by_value: None,
            generate_preview: None,
            user_gesture: None,
            await_promise: None,
            disable_breaks: Some(true),
            repl_mode: None,
            allow_unsafe_eval_blocked_by_csp: None,
            throw_on_side_effect: None,
            serialization_options: None,
            timeout_ms: None,
        };
        assert_eq!(
            assert_client_evaluation_options(&request).expect_err("unsupported"),
            "Client Runtime does not support disableBreaks"
        );
    }
    use crate::units::u046a::cdp::ClientRuntimeCapability;
    use crate::units::u046a::cdp::{
        ClientRuntimeCompletion, RuntimeRemoteObjectDescriptor, RuntimeRemoteObjectType,
    };
    use crate::units::u046a::cordis::CordisRuntimeSourceKind;
    use crate::units::u046a::ids::{InspectorSourceGeneration, InspectorSourceId};
    use crate::units::u046a::protocol::InspectorSourceDescriptor;
    use crate::units::u047b::debugger_types::RuntimeConsoleBackendEvent;
    use crate::units::u047b::realm::BackendDisposer;
    use dsh_prelude::async_trait;

    fn number_completion(value: f64) -> ClientRuntimeCompletion {
        ClientRuntimeCompletion {
            result: crate::units::u046a::cdp::RuntimeRemoteObject {
                descriptor: RuntimeRemoteObjectDescriptor {
                    kind: RuntimeRemoteObjectType::Number,
                    subtype: None,
                    class_name: None,
                    value: Some(dsh_prelude::serde_json::Value::from(value)),
                    unserializable_value: None,
                    description: None,
                    preview: None,
                },
                object: None,
                semantic_reference: None,
            },
            exception_details: None,
        }
    }

    fn source() -> InspectorSourceDescriptor {
        InspectorSourceDescriptor {
            source_id: InspectorSourceId::new("client").expect("id"),
            generation: InspectorSourceGeneration::new("generation").expect("id"),
            kind: CordisRuntimeSourceKind::Client,
            label: "Client".to_owned(),
            time_origin_ms: 0.0,
            capabilities: Vec::new(),
        }
    }

    fn target() -> ClientRuntimeTarget {
        ClientRuntimeTarget {
            context_id: -3,
            unique_context_id: "client:-3".to_owned(),
            source: source(),
            capability: ClientRuntimeCapability {
                origin: "https://client.test".to_owned(),
            },
        }
    }

    struct RecordingRouter {
        commands: Mutex<Vec<ClientRuntimeCommand>>,
        close_calls: Mutex<usize>,
    }

    impl RecordingRouter {
        fn new() -> Self {
            Self {
                commands: Mutex::new(Vec::new()),
                close_calls: Mutex::new(0),
            }
        }
    }

    #[async_trait]
    impl ClientRuntimeRouterFacade for RecordingRouter {
        fn targets(&self) -> Vec<ClientRuntimeTarget> {
            vec![target()]
        }

        fn subscribe_targets(
            &self,
            _listener: Arc<
                dyn Fn(crate::units::u047c::realm_model::ClientRuntimeTargetEvent) + Send + Sync,
            >,
        ) -> BackendDisposer {
            Box::new(|| {})
        }

        async fn request(
            &self,
            _target: &ClientRuntimeTarget,
            _session_id: &ClientRuntimeSessionId,
            command: ClientRuntimeCommand,
        ) -> RealmBackendResult<ClientRuntimeResult> {
            self.commands
                .lock()
                .expect("recorded commands")
                .push(command.clone());
            match command {
                ClientRuntimeCommand::Evaluate { .. } => Ok(ClientRuntimeResult::Evaluate {
                    completion: number_completion(1.0),
                }),
                ClientRuntimeCommand::CallFunction { .. } => {
                    Ok(ClientRuntimeResult::CallFunction {
                        completion: number_completion(1.0),
                    })
                }
                ClientRuntimeCommand::AwaitPromise { .. } => {
                    Ok(ClientRuntimeResult::AwaitPromise {
                        completion: number_completion(1.0),
                    })
                }
                ClientRuntimeCommand::GetProperties { .. } => {
                    Ok(ClientRuntimeResult::GetProperties {
                        properties: Vec::new(),
                        internal_properties: None,
                        exception_details: None,
                    })
                }
                ClientRuntimeCommand::ReleaseObject { .. } => {
                    Ok(ClientRuntimeResult::ReleaseObject)
                }
                ClientRuntimeCommand::ReleaseObjectGroup { .. } => {
                    Ok(ClientRuntimeResult::ReleaseObjectGroup)
                }
                ClientRuntimeCommand::GlobalLexicalScopeNames => {
                    Ok(ClientRuntimeResult::GlobalLexicalScopeNames { names: Vec::new() })
                }
            }
        }

        fn close_target_session(
            &self,
            _target: &ClientRuntimeTarget,
            _session_id: &ClientRuntimeSessionId,
        ) {
            *self.close_calls.lock().expect("close calls") += 1;
        }

        fn subscribe_console(
            &self,
            _target: &ClientRuntimeTarget,
            _session_id: &ClientRuntimeSessionId,
            _listener: Box<
                dyn Fn(RuntimeConsoleBackendEvent<ClientRemoteObjectHandle>) + Send + Sync,
            >,
        ) -> RealmBackendResult<BackendDisposer> {
            Err("unsupported".to_owned())
        }
    }

    fn evaluation_request() -> RuntimeEvaluateRequest {
        RuntimeEvaluateRequest {
            expression: "1".to_owned(),
            context: None,
            object_group: Some("group".to_owned()),
            include_command_line_api: Some(false),
            silent: Some(false),
            return_by_value: Some(true),
            generate_preview: Some(false),
            user_gesture: Some(true),
            await_promise: Some(true),
            disable_breaks: Some(false),
            repl_mode: Some(false),
            allow_unsafe_eval_blocked_by_csp: Some(false),
            throw_on_side_effect: Some(false),
            serialization_options: None,
            timeout_ms: Some(4.0),
        }
    }

    #[dsh_prelude::tokio::test]
    async fn evaluate_preserves_supported_wire_options_and_strips_rejected_shapes() {
        let router = Arc::new(RecordingRouter::new());
        let backend = ClientRuntimeBackend::new(
            target(),
            ClientRuntimeSessionId::new("runtime-session").expect("id"),
            router.clone(),
            Arc::new(ClientScriptIdentity::new(-3)),
        );
        backend
            .evaluate(&evaluation_request())
            .await
            .expect("supported evaluation");
        let commands = router.commands.lock().expect("recorded commands");
        let Some(ClientRuntimeCommand::Evaluate { request }) = commands.first() else {
            panic!("expected evaluate command");
        };
        assert_eq!(request.user_gesture, Some(true));
        assert_eq!(request.timeout_ms, Some(4.0));
        assert_eq!(request.await_promise, Some(true));
        assert_eq!(request.throw_on_side_effect, None);
        assert_eq!(request.serialization_options, None);
        assert_eq!(request.context, None);
    }

    #[dsh_prelude::tokio::test]
    async fn disable_closes_transport_without_marking_backend_closed() {
        let router = Arc::new(RecordingRouter::new());
        let backend = ClientRuntimeBackend::new(
            target(),
            ClientRuntimeSessionId::new("runtime-session").expect("id"),
            router.clone(),
            Arc::new(ClientScriptIdentity::new(-3)),
        );
        backend.disable().await.expect("disable");
        backend
            .evaluate(&evaluation_request())
            .await
            .expect("the oracle leaves post-disable requests open until close");
        backend.close();
        assert_eq!(
            backend
                .evaluate(&evaluation_request())
                .await
                .expect_err("closed"),
            "Client realm session is closed"
        );
        assert_eq!(*router.close_calls.lock().expect("close calls"), 2);
    }
}
