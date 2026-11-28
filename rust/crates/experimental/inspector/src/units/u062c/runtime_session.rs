//! Per-DevTools-session Runtime routing across uniform Host and Client realms.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::futures::future::join_all;
use dsh_prelude::serde_json::{Map, Value, json};

use crate::units::u046a::cdp::{RuntimeCompletion, RuntimeRemoteObject};
use crate::units::u046a::ids::InspectorRealmId;
use crate::units::u046a::protocol::InspectorSourceDescriptor;

use super::cdp_params::{
    CdpCallArgument, CdpExecutionContextSelector, parse_await_promise, parse_call_function,
    parse_evaluate, parse_get_properties, parse_global_lexical_scope_names, parse_release_object,
    parse_release_object_group,
};
use super::object_table::{RuntimeObjectObserver, RuntimeObjectRoute, RuntimeObjectTable};
use super::realm::{
    InspectorRealmContext, InspectorRealmSession, InspectorRealmSessionEvent,
    InspectorRealmSessionSet, RuntimeBackend, RuntimeConsoleBackendEvent, RuntimeExecutionContext,
    routed_argument,
};

/// Parsed CDP request envelope.
#[derive(Clone, Debug, PartialEq)]
pub struct CdpRequest {
    pub id: u64,
    pub method: String,
    pub params: Map<String, Value>,
}

/// Connection receiving CDP responses and notifications.
pub trait CdpTransport: Send + Sync {
    fn send(&self, message: Value);
}

/// Validate a CDP request envelope received from DevTools.
pub fn parse_cdp_request(value: &Value) -> Result<CdpRequest, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "inspector CDP: invalid request".to_owned())?;
    let id = object
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| "inspector CDP: invalid request".to_owned())?;
    let method = object
        .get("method")
        .and_then(Value::as_str)
        .filter(|method| !method.is_empty())
        .ok_or_else(|| "inspector CDP: invalid request".to_owned())?
        .to_owned();
    let params = match object.get("params") {
        None => Map::new(),
        Some(Value::Object(params)) => params.clone(),
        _ => return Err("inspector CDP: invalid request".to_owned()),
    };
    Ok(CdpRequest { id, method, params })
}

/// Build a stable CDP error response.
pub fn cdp_error(id: u64, code: i64, message: &str) -> Value {
    json!({"id": id, "error": {"code": code, "message": message}})
}

/// Runtime router layered over the common per-connection realm sessions.
pub struct RuntimeDomainSession {
    transport: Arc<dyn CdpTransport>,
    realms: Arc<dyn InspectorRealmSessionSet>,
    objects: Mutex<RuntimeObjectTable>,
    announced_contexts: Mutex<HashSet<i64>>,
    console_disposers: Mutex<HashMap<InspectorRealmId, Box<dyn FnOnce() + Send>>>,
    unsubscribe_realms: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    enabled: AtomicBool,
    closed: AtomicBool,
}

impl RuntimeDomainSession {
    /// Construct the session and subscribe it to realm lifetime events.
    pub fn new(
        transport: Arc<dyn CdpTransport>,
        realms: Arc<dyn InspectorRealmSessionSet>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|weak: &std::sync::Weak<Self>| {
            let listener_weak = weak.clone();
            let unsubscribe = realms.subscribe(Arc::new(move |event| {
                if let Some(session) = listener_weak.upgrade() {
                    session.receive_realm(event);
                }
            }));
            Self {
                transport,
                objects: Mutex::new(RuntimeObjectTable::new(realms.connection_id())),
                realms,
                announced_contexts: Mutex::new(HashSet::new()),
                console_disposers: Mutex::new(HashMap::new()),
                unsubscribe_realms: Mutex::new(Some(unsubscribe)),
                enabled: AtomicBool::new(false),
                closed: AtomicBool::new(false),
            }
        })
    }

    /// Handle methods that require cross-realm Runtime coordination.
    pub fn handle(self: &Arc<Self>, request: CdpRequest) -> bool {
        match request.method.as_str() {
            "Runtime.enable" => {
                let this = self.clone();
                self.respond(request, async move { this.enable_operation().await });
                true
            }
            "Runtime.disable" => {
                let this = self.clone();
                self.respond(request, async move { this.disable_operation().await });
                true
            }
            "Runtime.evaluate" => {
                let this = self.clone();
                let params = request.params.clone();
                self.respond(
                    request,
                    async move { this.evaluate_operation(params).await },
                );
                true
            }
            "Runtime.getProperties" => self.get_properties(request),
            "Runtime.callFunctionOn" => self.call_function(request),
            "Runtime.awaitPromise" => self.await_promise(request),
            "Runtime.releaseObject" => self.release_object(request),
            "Runtime.releaseObjectGroup" => {
                let this = self.clone();
                let params = request.params.clone();
                self.respond(request, async move {
                    this.release_object_group_operation(params).await
                });
                true
            }
            "Runtime.globalLexicalScopeNames" => {
                let this = self.clone();
                let params = request.params.clone();
                self.respond(request, async move {
                    this.global_lexical_scope_names_operation(params).await
                });
                true
            }
            "Runtime.discardConsoleEntries" => {
                let this = self.clone();
                self.respond(request, async move { this.discard_console_entries().await });
                true
            }
            _ => {
                if request.method.starts_with("Runtime.") {
                    if let Some(reason) = self.unsupported_native_route(&request.params) {
                        self.send_error(&request, &reason);
                        return true;
                    }
                }
                false
            }
        }
    }

    /// Release this connection's object routes and realm subscription.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(unsubscribe) = self
            .unsubscribe_realms
            .lock()
            .expect("runtime realm subscription poisoned")
            .take()
        {
            unsubscribe();
        }
        self.dispose_console_subscriptions();
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .clear();
        self.announced_contexts
            .lock()
            .expect("runtime announced contexts poisoned")
            .clear();
    }

    /// Install semantic object recognition shared with the DOM adapter.
    pub fn set_object_observer(&self, observer: RuntimeObjectObserver) {
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .set_observer(observer);
    }

    /// Resolve a connection-local CDP object id for another domain adapter.
    pub fn object_route(&self, object_id: &str) -> Option<RuntimeObjectRoute> {
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .resolve(object_id)
    }

    /// Project a completion produced by another domain through this object table.
    pub fn project_completion(
        &self,
        realm: &Arc<dyn InspectorRealmSession>,
        completion: &RuntimeCompletion,
        group: Option<&str>,
    ) -> Map<String, Value> {
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .completion(realm, completion, group)
    }

    /// Project one Runtime value produced by another domain.
    pub fn project_remote_object(
        &self,
        realm: &Arc<dyn InspectorRealmSession>,
        value: &RuntimeRemoteObject,
        group: Option<&str>,
    ) -> Map<String, Value> {
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .remote(realm, value, group)
    }

    /// Forget connection-local ids retained for another domain's object group.
    pub fn release_projected_group(&self, group: &str) {
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .release_group(group);
    }

    /// Replace common object ids with native backend handles in a Host-only request.
    pub fn native_parameters(
        &self,
        params: &Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        fn visit(
            value: &Value,
            key: Option<&str>,
            session: &RuntimeDomainSession,
        ) -> Result<Value, String> {
            if (key == Some("objectId") || key.is_some_and(|key| key.ends_with("ObjectId")))
                && value.as_str().is_some()
            {
                let object_id = value.as_str().expect("checked above");
                if let Some(route) = session.object_route(object_id) {
                    if let Some(reason) = route.realm.native_domains_unsupported_reason() {
                        return Err(reason);
                    }
                    return Ok(Value::String(route.handle.into_string()));
                }
            }
            match value {
                Value::Array(items) => items
                    .iter()
                    .map(|item| visit(item, None, session))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Value::Array),
                Value::Object(object) => object
                    .iter()
                    .map(|(name, item)| {
                        visit(item, Some(name), session).map(|item| (name.clone(), item))
                    })
                    .collect::<Result<Map<String, Value>, _>>()
                    .map(Value::Object),
                _ => Ok(value.clone()),
            }
        }
        match visit(&Value::Object(params.clone()), None, self)? {
            Value::Object(object) => Ok(object),
            _ => unreachable!(),
        }
    }

    /// Resolve one realm-registry expression to a connection-local object id.
    pub async fn resolve_object(
        &self,
        source: &InspectorSourceDescriptor,
        expression: &str,
        object_group: Option<&str>,
    ) -> Result<Map<String, Value>, String> {
        let realm = self
            .realms
            .by_source(source)
            .ok_or_else(|| "Cordis realm is no longer connected".to_owned())?;
        let completion = runtime_backend(&realm)?
            .evaluate(super::realm::RuntimeEvaluateRequest {
                expression: expression.to_owned(),
                generate_preview: Some(true),
                object_group: object_group.map(str::to_owned),
                ..Default::default()
            })
            .await?;
        if completion.exception_details.is_some() {
            return Err("Cordis object lookup failed".to_owned());
        }
        let mut projected = self
            .objects
            .lock()
            .expect("runtime object table poisoned")
            .completion(&realm, &completion, object_group);
        match projected.remove("result") {
            Some(Value::Object(result)) => Ok(result),
            _ => unreachable!(),
        }
    }

    async fn enable_operation(self: Arc<Self>) -> Result<Map<String, Value>, String> {
        self.enabled.store(true, Ordering::SeqCst);
        let realms = self.realms.all();
        let results = join_all(realms.iter().map(|realm| async move {
            match runtime_backend(realm) {
                Ok(runtime) => runtime.enable().await,
                Err(error) => Err(error),
            }
        }))
        .await;
        if let Some(error) = results.into_iter().find_map(Result::err) {
            self.enabled.store(false, Ordering::SeqCst);
            self.dispose_console_subscriptions();
            self.announced_contexts
                .lock()
                .expect("runtime announced contexts poisoned")
                .clear();
            let _ = join_all(realms.iter().map(|realm| async move {
                match runtime_backend(realm) {
                    Ok(runtime) => runtime.disable().await,
                    Err(error) => Err(error),
                }
            }))
            .await;
            return Err(error);
        }
        for realm in realms {
            self.attach_console(&realm);
            self.announce(&realm);
        }
        Ok(Map::new())
    }

    async fn disable_operation(self: Arc<Self>) -> Result<Map<String, Value>, String> {
        self.dispose_console_subscriptions();
        let results = join_all(self.realms.all().iter().map(|realm| async move {
            match runtime_backend(realm) {
                Ok(runtime) => runtime.disable().await,
                Err(error) => Err(error),
            }
        }))
        .await;
        self.enabled.store(false, Ordering::SeqCst);
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .clear();
        self.announced_contexts
            .lock()
            .expect("runtime announced contexts poisoned")
            .clear();
        if let Some(error) = results.into_iter().find_map(Result::err) {
            return Err(error);
        }
        Ok(Map::new())
    }

    async fn evaluate_operation(
        self: Arc<Self>,
        params: Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        let parsed = parse_evaluate(&params)?;
        let realm = self.realm_from_selector(&parsed.selector, NumericKey::ContextId)?;
        let mut request = parsed.request.clone();
        request.context = self.backend_context(&realm, &parsed.selector, NumericKey::ContextId);
        let completion = runtime_backend(&realm)?.evaluate(request).await?;
        Ok(self
            .objects
            .lock()
            .expect("runtime object table poisoned")
            .completion(&realm, &completion, parsed.request.object_group.as_deref()))
    }

    fn get_properties(self: &Arc<Self>, request: CdpRequest) -> bool {
        let Some(object_id) = request.params.get("objectId").and_then(Value::as_str) else {
            return false;
        };
        let Some(route) = self.object_route(object_id) else {
            return false;
        };
        let params = request.params.clone();
        let this = self.clone();
        self.respond(request, async move {
            let (_, parsed) = parse_get_properties(&params)?;
            let properties = runtime_backend(&route.realm)?
                .get_properties(route.handle.clone(), parsed)
                .await?;
            Ok(this
                .objects
                .lock()
                .expect("runtime object table poisoned")
                .properties(&route.realm, &properties, route.group.as_deref()))
        });
        true
    }

    fn call_function(self: &Arc<Self>, request: CdpRequest) -> bool {
        let object_id = request
            .params
            .get("objectId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let receiver = object_id.as_deref().and_then(|id| self.object_route(id));
        let selector = selector_from_raw(&request.params, NumericKey::ExecutionContextId);
        let selected =
            match self.realm_from_optional_selector(&selector, NumericKey::ExecutionContextId) {
                Ok(selected) => selected,
                Err(error) => {
                    self.send_error(&request, &error);
                    return true;
                }
            };
        if receiver.is_none() && selected.is_none() && object_id.is_some() {
            return false;
        }
        let realm = receiver
            .as_ref()
            .map(|route| route.realm.clone())
            .or_else(|| selected.clone())
            .unwrap_or_else(|| self.realms.host());
        if let (Some(receiver), Some(selected)) = (&receiver, &selected) {
            if receiver.realm.session_key() != selected.session_key() {
                self.send_error(
                    &request,
                    "Runtime.callFunctionOn receiver and execution context belong to different realms",
                );
                return true;
            }
        }
        let params = request.params.clone();
        let this = self.clone();
        self.respond(request, async move {
            let parsed = parse_call_function(&params)?;
            let group = parsed
                .request
                .object_group
                .clone()
                .or_else(|| receiver.as_ref().and_then(|route| route.group.clone()));
            let mut call = parsed.request.clone();
            call.context =
                this.backend_context(&realm, &parsed.selector, NumericKey::ExecutionContextId);
            if let Some(receiver) = &receiver {
                call.receiver = Some(receiver.handle.clone());
            }
            let mut arguments = Vec::with_capacity(parsed.arguments.len());
            for argument in &parsed.arguments {
                arguments.push(this.route_argument(&realm, argument)?);
            }
            call.arguments = Some(arguments);
            let completion = runtime_backend(&realm)?.call_function(call).await?;
            Ok(this
                .objects
                .lock()
                .expect("runtime object table poisoned")
                .completion(&realm, &completion, group.as_deref()))
        });
        true
    }

    fn await_promise(self: &Arc<Self>, request: CdpRequest) -> bool {
        let Some(object_id) = request
            .params
            .get("promiseObjectId")
            .and_then(Value::as_str)
        else {
            return false;
        };
        let Some(route) = self.object_route(object_id) else {
            return false;
        };
        let params = request.params.clone();
        let this = self.clone();
        self.respond(request, async move {
            let (_, parsed) = parse_await_promise(&params)?;
            let completion = runtime_backend(&route.realm)?
                .await_promise(route.handle.clone(), parsed)
                .await?;
            Ok(this
                .objects
                .lock()
                .expect("runtime object table poisoned")
                .completion(&route.realm, &completion, route.group.as_deref()))
        });
        true
    }

    fn release_object(self: &Arc<Self>, request: CdpRequest) -> bool {
        let Some(object_id) = request.params.get("objectId").and_then(Value::as_str) else {
            return false;
        };
        let Some(route) = self.object_route(object_id) else {
            return false;
        };
        let object_id = object_id.to_owned();
        let params = request.params.clone();
        let this = self.clone();
        self.respond(request, async move {
            parse_release_object(&params)?;
            runtime_backend(&route.realm)?
                .release_object(route.handle.clone())
                .await?;
            this.objects
                .lock()
                .expect("runtime object table poisoned")
                .release(&object_id);
            Ok(Map::new())
        });
        true
    }

    async fn release_object_group_operation(
        self: Arc<Self>,
        params: Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        let group = parse_release_object_group(&params)?;
        let realms = self
            .objects
            .lock()
            .expect("runtime object table poisoned")
            .realms_in_group(&group);
        let results = join_all(realms.iter().map(|realm| {
            let group = group.clone();
            async move {
                match runtime_backend(realm) {
                    Ok(runtime) => runtime.release_object_group(group).await,
                    Err(error) => Err(error),
                }
            }
        }))
        .await;
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .release_group(&group);
        if let Some(error) = results.into_iter().find_map(Result::err) {
            return Err(error);
        }
        Ok(Map::new())
    }

    async fn global_lexical_scope_names_operation(
        self: Arc<Self>,
        params: Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        let selector = parse_global_lexical_scope_names(&params)?;
        let realm = self.realm_from_selector(&selector, NumericKey::ExecutionContextId)?;
        let context = self.backend_context(&realm, &selector, NumericKey::ExecutionContextId);
        let names = runtime_backend(&realm)?
            .global_lexical_scope_names(context)
            .await?;
        let mut output = Map::new();
        output.insert("names".to_owned(), json!(names));
        Ok(output)
    }

    async fn discard_console_entries(self: Arc<Self>) -> Result<Map<String, Value>, String> {
        let results = join_all(self.realms.all().into_iter().map(|realm| async move {
            if let Ok(console) = realm.console() {
                console.clear().await?;
            }
            runtime_backend(&realm)?
                .release_object_group("console".to_owned())
                .await
        }))
        .await;
        self.objects
            .lock()
            .expect("runtime object table poisoned")
            .release_group("console");
        if let Some(error) = results.into_iter().find_map(Result::err) {
            return Err(error);
        }
        Ok(Map::new())
    }

    fn realm_from_selector(
        &self,
        selector: &CdpExecutionContextSelector,
        numeric_key: NumericKey,
    ) -> Result<Arc<dyn InspectorRealmSession>, String> {
        Ok(self
            .realm_from_optional_selector(selector, numeric_key)?
            .unwrap_or_else(|| self.realms.host()))
    }

    fn realm_from_optional_selector(
        &self,
        selector: &CdpExecutionContextSelector,
        numeric_key: NumericKey,
    ) -> Result<Option<Arc<dyn InspectorRealmSession>>, String> {
        if let Some(numeric) = match numeric_key {
            NumericKey::ContextId => selector.context_id,
            NumericKey::ExecutionContextId => selector.execution_context_id,
        } {
            if let Some(realm) = self.realms.by_context_id(numeric) {
                return Ok(Some(realm));
            }
            if numeric < 0 {
                return Err("Client execution context is no longer available".to_owned());
            }
            return Ok(Some(self.realms.host()));
        }
        if let Some(unique) = &selector.unique_context_id {
            if let Some(realm) = self.realms.by_unique_context_id(unique) {
                return Ok(Some(realm));
            }
            if unique.starts_with("dsh-client:") {
                return Err("Client execution context is no longer available".to_owned());
            }
            return Ok(Some(self.realms.host()));
        }
        Ok(None)
    }

    fn backend_context(
        &self,
        realm: &Arc<dyn InspectorRealmSession>,
        selector: &CdpExecutionContextSelector,
        numeric_key: NumericKey,
    ) -> Option<RuntimeExecutionContext> {
        if !matches!(realm.context(), InspectorRealmContext::Native) {
            return None;
        }
        let numeric = match numeric_key {
            NumericKey::ContextId => selector.context_id,
            NumericKey::ExecutionContextId => selector.execution_context_id,
        };
        if let Some(id) = numeric {
            return Some(RuntimeExecutionContext::Numeric { id });
        }
        selector
            .unique_context_id
            .clone()
            .map(|id| RuntimeExecutionContext::Unique { id })
    }

    fn route_argument(
        &self,
        realm: &Arc<dyn InspectorRealmSession>,
        argument: &CdpCallArgument,
    ) -> Result<crate::units::u046a::cdp::RuntimeCallArgument, String> {
        if let CdpCallArgument::Object { object_id } = argument {
            let route = self.object_route(object_id).ok_or_else(|| {
                "Runtime.callFunctionOn cannot pass an object between realms".to_owned()
            })?;
            if route.realm.session_key() != realm.session_key() {
                return Err(
                    "Runtime.callFunctionOn cannot pass an object between realms".to_owned(),
                );
            }
            return Ok(routed_argument(argument, route.handle));
        }
        Ok(routed_argument(
            argument,
            crate::units::u046a::ids::RuntimeBackendObjectHandle::new("unused")
                .expect("valid placeholder handle"),
        ))
    }

    fn unsupported_native_route(&self, params: &Map<String, Value>) -> Option<String> {
        for key in ["contextId", "executionContextId"] {
            let Some(context_id) = params.get(key).and_then(Value::as_i64) else {
                continue;
            };
            let realm = self.realms.by_context_id(context_id);
            if let Some(reason) = realm
                .as_ref()
                .and_then(|realm| realm.native_domains_unsupported_reason())
            {
                return Some(reason);
            }
            if context_id < 0 && realm.is_none() {
                return Some("Client execution context is no longer available".to_owned());
            }
        }
        if let Some(unique) = params.get("uniqueContextId").and_then(Value::as_str) {
            let realm = self.realms.by_unique_context_id(unique);
            if let Some(reason) = realm
                .as_ref()
                .and_then(|realm| realm.native_domains_unsupported_reason())
            {
                return Some(reason);
            }
            if unique.starts_with("dsh-client:") && realm.is_none() {
                return Some("Client execution context is no longer available".to_owned());
            }
        }
        for (key, value) in params {
            if !key.ends_with("ObjectId") && key != "objectId" {
                continue;
            }
            let Some(object_id) = value.as_str() else {
                continue;
            };
            if let Some(reason) = self
                .object_route(object_id)
                .and_then(|route| route.realm.native_domains_unsupported_reason())
            {
                return Some(reason);
            }
        }
        None
    }

    fn receive_realm(self: &Arc<Self>, event: InspectorRealmSessionEvent) {
        match event {
            InspectorRealmSessionEvent::Opened { session } => {
                if self.enabled.load(Ordering::SeqCst) {
                    let this = self.clone();
                    let realm = session.clone();
                    dsh_prelude::tokio::spawn(async move {
                        let enabled = match runtime_backend(&realm) {
                            Ok(runtime) => runtime.enable().await,
                            Err(error) => Err(error),
                        };
                        match enabled {
                            Ok(()) => {
                                if this.closed.load(Ordering::SeqCst)
                                    || !this.enabled.load(Ordering::SeqCst)
                                    || !this.realms.all().iter().any(|candidate| {
                                        candidate.session_key() == realm.session_key()
                                    })
                                {
                                    return;
                                }
                                this.attach_console(&realm);
                                this.announce(&realm);
                            }
                            Err(_) => realm.close(),
                        }
                    });
                }
            }
            InspectorRealmSessionEvent::Closed { session } => {
                let realm_id = session.descriptor().realm_id;
                if let Some(dispose) = self
                    .console_disposers
                    .lock()
                    .expect("runtime console disposers poisoned")
                    .remove(&realm_id)
                {
                    dispose();
                }
                self.objects
                    .lock()
                    .expect("runtime object table poisoned")
                    .release_realm(&session);
                self.destroy(&session);
            }
        }
    }

    fn attach_console(self: &Arc<Self>, realm: &Arc<dyn InspectorRealmSession>) {
        let descriptor = realm.descriptor();
        if self
            .console_disposers
            .lock()
            .expect("runtime console disposers poisoned")
            .contains_key(&descriptor.realm_id)
        {
            return;
        }
        let Ok(console) = realm.console() else {
            return;
        };
        let weak = Arc::downgrade(self);
        let listener_realm = realm.clone();
        let dispose = console.subscribe(Arc::new(move |event: RuntimeConsoleBackendEvent| {
            let Some(session) = weak.upgrade() else {
                return;
            };
            if !session.enabled.load(Ordering::SeqCst) {
                return;
            }
            let notification = session
                .objects
                .lock()
                .expect("runtime object table poisoned")
                .console_event(&listener_realm, &event);
            session.transport.send(json!({
                "method": notification.method,
                "params": Value::Object(notification.params),
            }));
        }));
        self.console_disposers
            .lock()
            .expect("runtime console disposers poisoned")
            .insert(descriptor.realm_id, dispose);
    }

    fn announce(&self, realm: &Arc<dyn InspectorRealmSession>) {
        if !self.enabled.load(Ordering::SeqCst) {
            return;
        }
        let InspectorRealmContext::Synthetic {
            id,
            unique_id,
            origin,
        } = realm.context()
        else {
            return;
        };
        let inserted = self
            .announced_contexts
            .lock()
            .expect("runtime announced contexts poisoned")
            .insert(id);
        if !inserted {
            return;
        }
        let descriptor = realm.descriptor();
        self.transport.send(json!({
            "method": "Runtime.executionContextCreated",
            "params": {"context": {
                "id": id,
                "uniqueId": unique_id,
                "origin": origin,
                "name": format!("Client — {}", descriptor.label),
                "auxData": {"isDefault": false, "type": "dsh-client", "sourceId": descriptor.source_id.as_str()},
            }},
        }));
    }

    fn destroy(&self, realm: &Arc<dyn InspectorRealmSession>) {
        let InspectorRealmContext::Synthetic { id, unique_id, .. } = realm.context() else {
            return;
        };
        let removed = self
            .announced_contexts
            .lock()
            .expect("runtime announced contexts poisoned")
            .remove(&id);
        if removed {
            self.transport.send(json!({
                "method": "Runtime.executionContextDestroyed",
                "params": {"executionContextId": id, "executionContextUniqueId": unique_id},
            }));
        }
    }

    fn dispose_console_subscriptions(&self) {
        let disposers: Vec<_> = self
            .console_disposers
            .lock()
            .expect("runtime console disposers poisoned")
            .drain()
            .map(|(_, dispose)| dispose)
            .collect();
        for dispose in disposers {
            dispose();
        }
    }

    fn respond(
        &self,
        request: CdpRequest,
        operation: impl std::future::Future<Output = Result<Map<String, Value>, String>>
        + Send
        + 'static,
    ) {
        let transport = self.transport.clone();
        dsh_prelude::tokio::spawn(async move {
            match operation.await {
                Ok(result) => transport.send(json!({"id": request.id, "result": result})),
                Err(error) => transport.send(cdp_error(request.id, -32000, &error)),
            }
        });
    }

    fn send_error(&self, request: &CdpRequest, message: &str) {
        self.transport.send(cdp_error(request.id, -32000, message));
    }
}

fn runtime_backend(
    realm: &Arc<dyn InspectorRealmSession>,
) -> Result<Arc<dyn RuntimeBackend>, String> {
    realm.runtime()
}

#[derive(Clone, Copy)]
enum NumericKey {
    ContextId,
    ExecutionContextId,
}

fn selector_from_raw(
    params: &Map<String, Value>,
    numeric_key: NumericKey,
) -> CdpExecutionContextSelector {
    let key = match numeric_key {
        NumericKey::ContextId => "contextId",
        NumericKey::ExecutionContextId => "executionContextId",
    };
    let numeric = params.get(key).and_then(Value::as_i64);
    let unique = params
        .get("uniqueContextId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    CdpExecutionContextSelector {
        context_id: match numeric_key {
            NumericKey::ContextId => numeric,
            NumericKey::ExecutionContextId => None,
        },
        execution_context_id: match numeric_key {
            NumericKey::ContextId => None,
            NumericKey::ExecutionContextId => numeric,
        },
        unique_context_id: unique,
    }
}
