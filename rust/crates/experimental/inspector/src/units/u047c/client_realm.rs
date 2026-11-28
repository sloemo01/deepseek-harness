//! Client realm definition assembled from independent Runtime, Console, and Source backends.

use dsh_prelude::async_trait;
use dsh_prelude::uuid::Uuid;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::units::u046a::ids::{ClientRuntimeSessionId, ClientSourceSessionId, InspectorRealmId};
use crate::units::u046a::protocol::InspectorSourceCapability;
use crate::units::u047b::debugger_types::RuntimeConsoleBackendEvent;
use crate::units::u047b::realm::{
    BackendDisposer, ConsoleBackend, NativeDomainBackend, RealmBackendResult, RealmCapability,
    RuntimeBackend, SourceBackend,
};

use super::client_runtime::{ClientRuntimeBackend, ClientScriptIdentity};
use super::client_sources::ClientSourceBackend;
use super::client_values::client_console_event;
use super::realm_model::{
    CLIENT_RUNTIME_OPERATIONS, ClientRuntimeRouterFacade, ClientRuntimeTarget,
    ClientSourceRouterFacade, InspectorRealm, InspectorRealmCapabilities, InspectorRealmContext,
    InspectorRealmDescriptor, InspectorRealmSession,
};

/// Shared object adapter allowing the exact concrete backend instance to be boxed as a
/// capability while the session close owner retains the same object identity.
struct SharedBackend<T>(Arc<T>);

#[async_trait]
impl<T: RuntimeBackend> RuntimeBackend for SharedBackend<T> {
    async fn enable(&self) -> RealmBackendResult<()> {
        self.0.enable().await
    }
    async fn disable(&self) -> RealmBackendResult<()> {
        self.0.disable().await
    }
    async fn evaluate(
        &self,
        request: &crate::units::u046a::cdp::RuntimeEvaluateRequest,
    ) -> RealmBackendResult<
        crate::units::u046a::cdp::RuntimeCompletion<
            crate::units::u046a::ids::RuntimeBackendObjectHandle,
        >,
    > {
        self.0.evaluate(request).await
    }
    async fn get_properties(
        &self,
        request: &crate::units::u046a::cdp::RuntimeGetPropertiesRequest<
            crate::units::u046a::ids::RuntimeBackendObjectHandle,
        >,
    ) -> RealmBackendResult<
        crate::units::u046a::cdp::RuntimeProperties<
            crate::units::u046a::ids::RuntimeBackendObjectHandle,
        >,
    > {
        self.0.get_properties(request).await
    }
    async fn call_function(
        &self,
        request: &crate::units::u046a::cdp::RuntimeCallFunctionRequest<
            crate::units::u046a::ids::RuntimeBackendObjectHandle,
        >,
    ) -> RealmBackendResult<
        crate::units::u046a::cdp::RuntimeCompletion<
            crate::units::u046a::ids::RuntimeBackendObjectHandle,
        >,
    > {
        self.0.call_function(request).await
    }
    async fn await_promise(
        &self,
        request: &crate::units::u046a::cdp::RuntimeAwaitPromiseRequest<
            crate::units::u046a::ids::RuntimeBackendObjectHandle,
        >,
    ) -> RealmBackendResult<
        crate::units::u046a::cdp::RuntimeCompletion<
            crate::units::u046a::ids::RuntimeBackendObjectHandle,
        >,
    > {
        self.0.await_promise(request).await
    }
    async fn global_lexical_scope_names(
        &self,
        context: Option<&crate::units::u046a::cdp::RuntimeExecutionContext>,
    ) -> RealmBackendResult<Vec<String>> {
        self.0.global_lexical_scope_names(context).await
    }
    async fn release_object(
        &self,
        handle: &crate::units::u046a::ids::RuntimeBackendObjectHandle,
    ) -> RealmBackendResult<()> {
        self.0.release_object(handle).await
    }
    async fn release_object_group(&self, group: &str) -> RealmBackendResult<()> {
        self.0.release_object_group(group).await
    }
}

#[async_trait]
impl<T: ConsoleBackend> ConsoleBackend for SharedBackend<T> {
    fn subscribe(
        &self,
        listener: Box<
            dyn Fn(RuntimeConsoleBackendEvent<crate::units::u046a::ids::RuntimeBackendObjectHandle>)
                + Send
                + Sync,
        >,
    ) -> BackendDisposer {
        self.0.subscribe(listener)
    }
    async fn clear(&self) -> RealmBackendResult<()> {
        self.0.clear().await
    }
}

#[async_trait]
impl<T: SourceBackend> SourceBackend for SharedBackend<T> {
    async fn list_scripts(
        &self,
    ) -> RealmBackendResult<Vec<crate::units::u046a::cdp::RuntimeScript>> {
        self.0.list_scripts().await
    }
    async fn get_script_source(
        &self,
        script_key: &crate::units::u046a::ids::RuntimeScriptKey,
    ) -> RealmBackendResult<String> {
        self.0.get_script_source(script_key).await
    }
    async fn get_source_map(
        &self,
        script_key: &crate::units::u046a::ids::RuntimeScriptKey,
    ) -> RealmBackendResult<Option<String>> {
        self.0.get_source_map(script_key).await
    }
    fn subscribe(
        &self,
        listener: Box<dyn Fn(crate::units::u046a::cdp::RuntimeScript) + Send + Sync>,
    ) -> BackendDisposer {
        self.0.subscribe(listener)
    }
}

/// Adapts session-local Client Console events to common Runtime values.
pub struct ClientConsoleBackend {
    target: ClientRuntimeTarget,
    session_id: ClientRuntimeSessionId,
    router: Arc<dyn ClientRuntimeRouterFacade>,
    script_ids: Arc<ClientScriptIdentity>,
    disposers: Arc<Mutex<BTreeMap<u64, Option<BackendDisposer>>>>,
    next_disposer: Mutex<u64>,
}

impl ClientConsoleBackend {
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
            disposers: Arc::new(Mutex::new(BTreeMap::new())),
            next_disposer: Mutex::new(1),
        }
    }

    /// Disable every active Console subscription for this connection.
    pub fn close(&self) {
        let disposers: Vec<Option<BackendDisposer>> = {
            let mut table = self
                .disposers
                .lock()
                .expect("client console disposers poisoned");
            let ordered = table.values_mut().map(Option::take).collect();
            table.clear();
            ordered
        };
        for disposer in disposers {
            if let Some(dispose) = disposer {
                dispose();
            }
        }
    }
}

#[async_trait]
impl ConsoleBackend for ClientConsoleBackend {
    fn subscribe(
        &self,
        listener: Box<
            dyn Fn(RuntimeConsoleBackendEvent<crate::units::u046a::ids::RuntimeBackendObjectHandle>)
                + Send
                + Sync,
        >,
    ) -> BackendDisposer {
        let script_ids = self.script_ids.clone();
        let mapper = move |key| script_ids.to_runtime(key);
        let dispose = self
            .router
            .subscribe_console(
                &self.target,
                &self.session_id,
                Box::new(move |event| {
                    listener(client_console_event(&event, &mapper));
                }),
            )
            .unwrap_or_else(|error| panic!("{error}"));
        let id = {
            let mut next = self
                .next_disposer
                .lock()
                .expect("client console disposer ids poisoned");
            let id = *next;
            *next += 1;
            id
        };
        self.disposers
            .lock()
            .expect("client console disposers poisoned")
            .insert(id, Some(dispose));
        let disposers = self.disposers.clone();
        Box::new(move || {
            let disposer = disposers
                .lock()
                .expect("client console disposers poisoned")
                .remove(&id)
                .flatten();
            if let Some(dispose) = disposer {
                dispose();
            }
        })
    }

    async fn clear(&self) -> RealmBackendResult<()> {
        Ok(())
    }
}

/// Typed bridge services used by all Client realm backend adapters.
pub struct ClientRealmBridge {
    pub target: ClientRuntimeTarget,
    pub runtime: Arc<dyn ClientRuntimeRouterFacade>,
    pub sources: Arc<dyn ClientSourceRouterFacade>,
}

/// Bind one Client source generation to the Worker bridge services that can address it.
pub fn create_client_realm_bridge(
    target: ClientRuntimeTarget,
    runtime: Arc<dyn ClientRuntimeRouterFacade>,
    sources: Arc<dyn ClientSourceRouterFacade>,
) -> ClientRealmBridge {
    ClientRealmBridge {
        target,
        runtime,
        sources,
    }
}

/// Active Client realm exposed through the common Worker realm model.
pub struct ClientInspectorRealm {
    descriptor: InspectorRealmDescriptor,
    context: InspectorRealmContext,
    capabilities: InspectorRealmCapabilities,
    script_ids: Arc<ClientScriptIdentity>,
    bridge: ClientRealmBridge,
}

impl ClientInspectorRealm {
    pub fn new(
        target: ClientRuntimeTarget,
        runtime_router: Arc<dyn ClientRuntimeRouterFacade>,
        source_router: Arc<dyn ClientSourceRouterFacade>,
    ) -> Self {
        let bridge = create_client_realm_bridge(target, runtime_router, source_router);
        let descriptor = InspectorRealmDescriptor {
            realm_id: InspectorRealmId::new(Uuid::new_v4().to_string())
                .expect("UUIDs satisfy the opaque inspector id shape"),
            source_id: bridge.target.source.source_id.clone(),
            generation: bridge.target.source.generation.clone(),
            kind: crate::units::u046a::cordis::CordisRuntimeSourceKind::Client,
            label: bridge.target.source.label.clone(),
        };
        let context = InspectorRealmContext::Synthetic {
            id: bridge.target.context_id,
            unique_id: bridge.target.unique_context_id.clone(),
            origin: bridge.target.capability.origin.clone(),
        };
        let capabilities = InspectorRealmCapabilities {
            runtime: CLIENT_RUNTIME_OPERATIONS
                .iter()
                .map(|operation| (*operation).to_owned())
                .collect(),
            console: if supports(&bridge.target, "client-console") {
                vec![
                    "events".to_owned(),
                    "exceptions".to_owned(),
                    "clear".to_owned(),
                ]
            } else {
                Vec::new()
            },
            sources: if supports(&bridge.target, "client-sources") {
                vec![
                    "catalog".to_owned(),
                    "content".to_owned(),
                    "source-map".to_owned(),
                ]
            } else {
                Vec::new()
            },
            debugger: Vec::new(),
        };
        let script_ids = Arc::new(ClientScriptIdentity::new(bridge.target.context_id));
        Self {
            descriptor,
            context,
            capabilities,
            script_ids,
            bridge,
        }
    }

    /// Active source generation represented by this realm.
    pub fn target(&self) -> &ClientRuntimeTarget {
        &self.bridge.target
    }
}

impl InspectorRealm for ClientInspectorRealm {
    fn descriptor(&self) -> &InspectorRealmDescriptor {
        &self.descriptor
    }

    fn context(&self) -> &InspectorRealmContext {
        &self.context
    }

    fn capabilities(&self) -> &InspectorRealmCapabilities {
        &self.capabilities
    }

    /// Open one isolated set of Client backends for a DevTools connection.
    fn open_session(&self) -> InspectorRealmSession {
        let runtime_session_id = ClientRuntimeSessionId::new(Uuid::new_v4().to_string())
            .expect("UUIDs satisfy the opaque inspector id shape");
        let runtime = Arc::new(ClientRuntimeBackend::new(
            self.bridge.target.clone(),
            runtime_session_id.clone(),
            self.bridge.runtime.clone(),
            self.script_ids.clone(),
        ));
        let console = if supports(&self.bridge.target, "client-console") {
            Some(Arc::new(ClientConsoleBackend::new(
                self.bridge.target.clone(),
                runtime_session_id,
                self.bridge.runtime.clone(),
                self.script_ids.clone(),
            )))
        } else {
            None
        };
        let sources = if supports(&self.bridge.target, "client-sources") {
            Some(Arc::new(ClientSourceBackend::new(
                self.bridge.target.clone(),
                ClientSourceSessionId::new(Uuid::new_v4().to_string())
                    .expect("UUIDs satisfy the opaque inspector id shape"),
                self.bridge.sources.clone(),
                self.script_ids.clone(),
            )))
        } else {
            None
        };

        let runtime_capability: RealmCapability<Box<dyn RuntimeBackend>> =
            RealmCapability::supported(Box::new(SharedBackend(runtime.clone())));
        let console_capability: RealmCapability<Box<dyn ConsoleBackend>> = match &console {
            Some(backend) => RealmCapability::supported(Box::new(SharedBackend(backend.clone()))),
            None => RealmCapability::unsupported("Client source does not provide Console events"),
        };
        let sources_capability: RealmCapability<Box<dyn SourceBackend>> = match &sources {
            Some(backend) => RealmCapability::supported(Box::new(SharedBackend(backend.clone()))),
            None => RealmCapability::unsupported("Client source does not provide a script catalog"),
        };
        let runtime_close = runtime.clone();
        let console_close = console.clone();
        let sources_close = sources.clone();
        InspectorRealmSession::new(
            self.descriptor.clone(),
            self.context.clone(),
            runtime_capability,
            console_capability,
            sources_capability,
            client_debugger_capability(),
            RealmCapability::<Box<dyn NativeDomainBackend>>::unsupported(
                "Client realm has no native CDP transport",
            ),
            move || {
                if let Some(console) = &console_close {
                    console.close();
                }
                if let Some(sources) = &sources_close {
                    sources.close();
                }
                runtime_close.close();
            },
        )
    }
}

/// Report the unavailable Client debugger backend.
pub fn client_debugger_capability()
-> RealmCapability<Box<dyn crate::units::u047b::realm::DebuggerBackend>> {
    RealmCapability::unsupported("Client native debugging is unavailable")
}

/// Test whether the source descriptor advertises one optional Client capability.
pub fn supports(target: &ClientRuntimeTarget, capability: &str) -> bool {
    target.source.capabilities.iter().any(|candidate| {
        matches!(
            (candidate, capability),
            (InspectorSourceCapability::ClientConsole, "client-console")
                | (InspectorSourceCapability::ClientSources, "client-sources")
        )
    })
}
