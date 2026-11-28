//! Per-DevTools Debugger and source routing across Host and Client realms.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::join_all;
use dsh_prelude::serde::Serialize;
use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::{RuntimeRemoteObject, RuntimeScript, RuntimeStackTrace};
use crate::units::u046a::ids::RuntimeBackendObjectHandle;
use crate::units::u046a::ids::RuntimeScriptKey;
use crate::units::u062b::dom_session::{CdpRequest, CdpTransport};

/// Native CDP fallback owned by a Host realm.
#[async_trait]
pub trait NativeDomainBackendControl: Send + Sync {
    async fn request(
        &self,
        method: &str,
        params: Map<String, Value>,
    ) -> Result<Map<String, Value>, String>;
}

/// Realm source catalog backend.
#[async_trait]
pub trait DebuggerSourceBackendControl: Send + Sync {
    async fn list_scripts(&self) -> Result<Vec<RuntimeScript>, String>;
    async fn get_script_source(&self, script_key: &RuntimeScriptKey) -> Result<String, String>;
}

/// Active debugger backend operations used by this domain.
#[async_trait]
pub trait DebuggerBackendControl: Send + Sync {
    async fn enable(
        &self,
        max_scripts_cache_size: Option<f64>,
    ) -> Result<Map<String, Value>, String>;
    async fn disable(&self) -> Result<Map<String, Value>, String>;
    async fn pause(&self) -> Result<Map<String, Value>, String>;
    async fn resume(&self, terminate_on_resume: Option<bool>)
    -> Result<Map<String, Value>, String>;
    async fn evaluate_on_call_frame(
        &self,
        request: &RuntimeCallFrameEvaluationRequest,
    ) -> Result<Map<String, Value>, String>;
}

/// One source location independent of a CDP ScriptId allocation policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeDebuggerLocation {
    pub script_key: RuntimeScriptKey,
    pub line_number: u64,
    pub column_number: Option<u64>,
}

/// One lexical scope attached to a paused call frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeDebuggerScope {
    pub kind: String,
    pub object: RuntimeRemoteObject<RuntimeBackendObjectHandle>,
    pub name: Option<String>,
    pub start_location: Option<RuntimeDebuggerLocation>,
    pub end_location: Option<RuntimeDebuggerLocation>,
}

/// One paused JavaScript call frame.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeDebuggerCallFrame {
    pub call_frame_id: String,
    pub function_name: String,
    pub function_location: Option<RuntimeDebuggerLocation>,
    pub location: RuntimeDebuggerLocation,
    pub url: String,
    pub scope_chain: Vec<RuntimeDebuggerScope>,
    pub this_object: RuntimeRemoteObject<RuntimeBackendObjectHandle>,
    pub return_value: Option<RuntimeRemoteObject<RuntimeBackendObjectHandle>>,
}

/// Debugger lifecycle notification emitted by a realm backend.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeDebuggerEvent {
    Paused {
        call_frames: Vec<RuntimeDebuggerCallFrame>,
        reason: String,
        data: Option<Value>,
        hit_breakpoints: Option<Vec<String>>,
        async_stack_trace: Option<RuntimeStackTrace>,
    },
    Resumed,
    BreakpointResolved {
        breakpoint_id: String,
        location: RuntimeDebuggerLocation,
    },
}

/// Engine-independent evaluation request for one paused call frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuntimeCallFrameEvaluationRequest {
    pub call_frame_id: String,
    pub expression: String,
    pub object_group: Option<String>,
    pub include_command_line_api: Option<bool>,
    pub silent: Option<bool>,
    pub return_by_value: Option<bool>,
    pub generate_preview: Option<bool>,
    pub throw_on_side_effect: Option<bool>,
    pub timeout_ms: Option<f64>,
}

/// Optional native script-cache limit requested while enabling Debugger.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RuntimeDebuggerEnableRequest {
    pub max_scripts_cache_size: Option<f64>,
}

/// Realm capability pair: either a backend or an exact unsupported reason.
#[derive(Clone)]
pub struct RealmCapability<T> {
    pub backend: Option<T>,
    pub unsupported_reason: Option<String>,
}

impl<T> RealmCapability<T> {
    pub fn supported(backend: T) -> Self {
        Self {
            backend: Some(backend),
            unsupported_reason: None,
        }
    }

    pub fn unsupported(reason: impl Into<String>) -> Self {
        Self {
            backend: None,
            unsupported_reason: Some(reason.into()),
        }
    }
}

/// Realm session surface consumed by Debugger routing.
pub struct InspectorRealmSessionControl {
    pub realm_id: String,
    pub label: String,
    pub synthetic_context_id: Option<u64>,
    pub sources: RealmCapability<Arc<dyn DebuggerSourceBackendControl>>,
    pub debugger: RealmCapability<Arc<dyn DebuggerBackendControl>>,
    pub native_domains: RealmCapability<Arc<dyn NativeDomainBackendControl>>,
}

/// Realm set snapshot/subscription surface.
pub trait InspectorRealmSessionSetControl: Send + Sync {
    fn all(&self) -> Vec<Arc<InspectorRealmSessionControl>>;
}

/// Runtime projection surface owned by the Runtime domain migration unit.
#[async_trait]
pub trait RuntimeDebuggerProjection: Send + Sync {
    async fn project_completion(
        &self,
        realm: &InspectorRealmSessionControl,
        completion: Map<String, Value>,
        object_group: &str,
    ) -> Result<Map<String, Value>, String>;
    fn project_remote_object(
        &self,
        realm: &InspectorRealmSessionControl,
        object: &RuntimeRemoteObject<RuntimeBackendObjectHandle>,
        object_group: &str,
    ) -> Value;
    fn release_projected_group(&self, group: &str);
    fn native_parameters(&self, params: &Map<String, Value>) -> Result<Map<String, Value>, String>;
    fn object_route_debugger_unsupported(&self, object_id: &str) -> Option<String>;
}

/// One script and the realm source backend that owns its content.
#[derive(Clone)]
struct DebuggerScriptRoute {
    realm_id: String,
    debugger_unsupported: Option<String>,
    source: Arc<dyn DebuggerSourceBackendControl>,
    script: RuntimeScript,
}

/// Tracks active and retired scripts without exposing source transport ids.
struct DebuggerScriptRegistry {
    routes: HashMap<String, DebuggerScriptRoute>,
    retired_unsupported: HashSet<String>,
}

impl DebuggerScriptRegistry {
    fn new() -> Self {
        Self {
            routes: HashMap::new(),
            retired_unsupported: HashSet::new(),
        }
    }

    fn register(&mut self, route: DebuggerScriptRoute) -> bool {
        let script_id = cdp_script_id(&route.script.script_key);
        let fresh = !self.routes.contains_key(&script_id);
        if let Some(current) = self.routes.get(&script_id) {
            if current.realm_id != route.realm_id {
                // The TypeScript registry throws here. Registration is driven by trusted realm
                // catalogs; keep the existing route rather than silently replacing ownership.
                return false;
            }
        }
        self.routes.insert(script_id, route);
        fresh
    }

    fn resolve(&self, script_id: &str) -> Option<&DebuggerScriptRoute> {
        self.routes.get(script_id)
    }

    fn by_url(&self, url: &str) -> Option<&DebuggerScriptRoute> {
        self.routes.values().find(|route| route.script.url == url)
    }

    fn by_hash(&self, hash: &str) -> Option<&DebuggerScriptRoute> {
        self.routes.values().find(|route| route.script.hash == hash)
    }

    fn by_url_pattern(&self, pattern: &str) -> Option<&DebuggerScriptRoute> {
        let expression = regex::Regex::new(pattern).ok()?;
        self.routes
            .values()
            .find(|route| expression.is_match(&route.script.url))
    }

    fn was_unsupported(&self, script_id: &str) -> bool {
        self.retired_unsupported.contains(script_id)
    }

    fn remove_realm(&mut self, realm_id: &str, debugger_unsupported: Option<&str>) {
        let ids: Vec<_> = self
            .routes
            .iter()
            .filter(|(_, route)| route.realm_id == realm_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.routes.remove(&id);
            if debugger_unsupported.is_some() {
                self.retired_unsupported.insert(id);
            }
        }
    }

    fn clear(&mut self) {
        self.routes.clear();
        self.retired_unsupported.clear();
    }
}

/// Preserve a branded script key as its CDP wire identifier.
pub fn cdp_script_id(script_key: &RuntimeScriptKey) -> String {
    script_key.to_string()
}

/// Owns Debugger lifecycle, shared script projection, and Host-native fallback.
pub struct DebuggerDomainSession {
    scripts: DebuggerScriptRegistry,
    call_frame_realms: HashMap<String, String>,
    native: Arc<dyn NativeDomainBackendControl>,
    realms: Arc<dyn InspectorRealmSessionSetControl>,
    runtime: Arc<dyn RuntimeDebuggerProjection>,
    transport: Arc<dyn CdpTransport>,
    debugger_enable_request: RuntimeDebuggerEnableRequest,
    enabled: bool,
    closed: bool,
}

impl DebuggerDomainSession {
    pub fn new(
        transport: Arc<dyn CdpTransport>,
        realms: Arc<dyn InspectorRealmSessionSetControl>,
        runtime: Arc<dyn RuntimeDebuggerProjection>,
    ) -> Result<Self, String> {
        let native = realms
            .all()
            .into_iter()
            .find_map(|realm| realm.native_domains.backend.clone())
            .ok_or_else(|| "Inspector has no native Host debugger transport".to_owned())?;
        Ok(Self {
            scripts: DebuggerScriptRegistry::new(),
            call_frame_realms: HashMap::new(),
            native,
            realms,
            runtime,
            transport,
            debugger_enable_request: RuntimeDebuggerEnableRequest::default(),
            enabled: false,
            closed: false,
        })
    }

    /// Handle one Debugger request, including Client read-only source operations.
    pub async fn handle(&mut self, request: &CdpRequest) -> bool {
        if !request.method.starts_with("Debugger.") {
            return false;
        }
        let result = match request.method.as_str() {
            "Debugger.enable" => self.enable(&request.params).await,
            "Debugger.disable" => {
                if let Err(error) = exact_keys(&request.params, &[]) {
                    Err(error)
                } else {
                    self.disable().await
                }
            }
            "Debugger.getScriptSource" => self.get_script_source(&request.params).await,
            "Debugger.searchInContent" => self.search_in_content(&request.params).await,
            "Debugger.evaluateOnCallFrame" => self.evaluate_on_call_frame(&request.params).await,
            "Debugger.pause" => {
                if let Err(error) = exact_keys(&request.params, &[]) {
                    Err(error)
                } else {
                    self.pause().await
                }
            }
            "Debugger.resume" => self.resume(&request.params).await,
            _ => self.forward_native(request).await,
        };
        match result {
            Ok(result) => self
                .transport
                .send_result(&request.id, Value::Object(result)),
            Err(error) => self.transport.send_error(&request.id, &error),
        }
        true
    }

    /// Project and forward one backend debugger lifecycle event.
    pub fn handle_realm_debugger_event(
        &mut self,
        realm: &Arc<InspectorRealmSessionControl>,
        event: RuntimeDebuggerEvent,
    ) {
        if self.closed || !self.enabled {
            return;
        }
        match event {
            RuntimeDebuggerEvent::Paused {
                call_frames,
                reason,
                data,
                hit_breakpoints,
                async_stack_trace,
            } => {
                for frame in &call_frames {
                    self.call_frame_realms
                        .insert(frame.call_frame_id.clone(), realm.realm_id.clone());
                }
                let frames: Vec<Value> = call_frames
                    .iter()
                    .map(|frame| self.project_call_frame(realm, frame))
                    .collect();
                let mut params = Map::new();
                params.insert("callFrames".to_owned(), Value::Array(frames));
                params.insert("reason".to_owned(), reason.into());
                if let Some(data) = data {
                    params.insert("data".to_owned(), data);
                }
                if let Some(hit_breakpoints) = hit_breakpoints {
                    params.insert(
                        "hitBreakpoints".to_owned(),
                        Value::Array(hit_breakpoints.into_iter().map(Value::from).collect()),
                    );
                }
                if let Some(stack_trace) = async_stack_trace {
                    params.insert(
                        "asyncStackTrace".to_owned(),
                        project_stack_trace(&stack_trace),
                    );
                }
                self.transport
                    .send_event("Debugger.paused", Value::Object(params));
            }
            RuntimeDebuggerEvent::Resumed => {
                self.call_frame_realms
                    .retain(|_, owner| owner != &realm.realm_id);
                self.runtime.release_projected_group("backtrace");
                self.transport
                    .send_event("Debugger.resumed", Value::Object(Map::new()));
            }
            RuntimeDebuggerEvent::BreakpointResolved {
                breakpoint_id,
                location,
            } => {
                let mut params = Map::new();
                params.insert("breakpointId".to_owned(), breakpoint_id.into());
                params.insert("location".to_owned(), project_location(&location));
                self.transport
                    .send_event("Debugger.breakpointResolved", Value::Object(params));
            }
        }
    }

    fn project_call_frame(
        &self,
        realm: &Arc<InspectorRealmSessionControl>,
        frame: &RuntimeDebuggerCallFrame,
    ) -> Value {
        let scopes: Vec<Value> = frame
            .scope_chain
            .iter()
            .map(|scope| {
                let mut object = Map::new();
                object.insert("type".to_owned(), scope.kind.clone().into());
                object.insert(
                    "object".to_owned(),
                    self.runtime
                        .project_remote_object(realm, &scope.object, "backtrace"),
                );
                if let Some(name) = &scope.name {
                    object.insert("name".to_owned(), name.clone().into());
                }
                if let Some(location) = &scope.start_location {
                    object.insert("startLocation".to_owned(), project_location(location));
                }
                if let Some(location) = &scope.end_location {
                    object.insert("endLocation".to_owned(), project_location(location));
                }
                Value::Object(object)
            })
            .collect();
        let mut projected = Map::new();
        projected.insert("callFrameId".to_owned(), frame.call_frame_id.clone().into());
        projected.insert(
            "functionName".to_owned(),
            frame.function_name.clone().into(),
        );
        if let Some(location) = &frame.function_location {
            projected.insert("functionLocation".to_owned(), project_location(location));
        }
        projected.insert("location".to_owned(), project_location(&frame.location));
        projected.insert("url".to_owned(), frame.url.clone().into());
        projected.insert("scopeChain".to_owned(), Value::Array(scopes));
        projected.insert(
            "this".to_owned(),
            self.runtime
                .project_remote_object(realm, &frame.this_object, "backtrace"),
        );
        if let Some(return_value) = &frame.return_value {
            projected.insert(
                "returnValue".to_owned(),
                self.runtime
                    .project_remote_object(realm, return_value, "backtrace"),
            );
        }
        Value::Object(projected)
    }

    /// Release source and debugger state.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.call_frame_realms.clear();
        self.scripts.clear();
        self.runtime.release_projected_group("backtrace");
    }

    /// Integrate one opened realm after Debugger is already enabled.
    pub async fn enable_realm(
        &mut self,
        realm: &Arc<InspectorRealmSessionControl>,
    ) -> Result<(), String> {
        if let Some(backend) = &realm.debugger.backend {
            backend
                .enable(self.debugger_enable_request.max_scripts_cache_size)
                .await?;
        }
        self.publish_catalog(realm).await
    }

    /// Remove all script and call-frame state owned by a closed realm.
    pub fn remove_realm(&mut self, realm: &Arc<InspectorRealmSessionControl>) {
        self.call_frame_realms
            .retain(|_, owner| owner != &realm.realm_id);
        self.scripts.remove_realm(
            &realm.realm_id,
            realm.debugger.unsupported_reason.as_deref(),
        );
    }

    async fn enable(&mut self, params: &Map<String, Value>) -> Result<Map<String, Value>, String> {
        exact_keys(params, &["maxScriptsCacheSize"])?;
        if self.enabled {
            return Ok(Map::new());
        }
        let max_scripts_cache_size = match params.get("maxScriptsCacheSize") {
            None => None,
            Some(value) => {
                let number = value
                    .as_f64()
                    .filter(|number| number.is_finite() && *number >= 0.0);
                if number.is_none() {
                    return Err(
                        "Debugger.enable maxScriptsCacheSize must be a non-negative number"
                            .to_owned(),
                    );
                }
                number
            }
        };
        self.debugger_enable_request = RuntimeDebuggerEnableRequest {
            max_scripts_cache_size,
        };
        self.enabled = true;
        let realms = self.realms.all();
        let backends: Vec<_> = realms
            .iter()
            .filter_map(|realm| realm.debugger.backend.clone())
            .collect();
        let enable_results = join_all(
            backends
                .iter()
                .map(|backend| backend.enable(max_scripts_cache_size)),
        )
        .await;
        let first_error = enable_results
            .iter()
            .find_map(|result| result.as_ref().err().cloned());
        if first_error.is_none() {
            let catalogs = join_all(realms.iter().map(|realm| {
                let source = realm.sources.backend.clone();
                async move {
                    match source {
                        Some(source) => Some(source.list_scripts().await),
                        None => None,
                    }
                }
            }))
            .await;
            for (realm, catalog) in realms.iter().zip(catalogs) {
                match catalog {
                    Some(Ok(scripts)) => {
                        if let Some(source) = realm.sources.backend.clone() {
                            for script in scripts {
                                self.publish_script(realm, source.clone(), script);
                            }
                        }
                    }
                    Some(Err(error)) => {
                        rollback_enable(realms.as_slice()).await;
                        self.enabled = false;
                        self.debugger_enable_request = RuntimeDebuggerEnableRequest::default();
                        self.scripts.clear();
                        return Err(error);
                    }
                    None => {}
                }
            }
        }
        if let Some(error) = first_error {
            rollback_enable(realms.as_slice()).await;
            self.enabled = false;
            self.debugger_enable_request = RuntimeDebuggerEnableRequest::default();
            self.scripts.clear();
            return Err(error);
        }
        let results: Vec<Map<String, Value>> =
            enable_results.into_iter().filter_map(Result::ok).collect();
        Ok(merge_results(&results))
    }

    async fn disable(&mut self) -> Result<Map<String, Value>, String> {
        self.enabled = false;
        self.debugger_enable_request = RuntimeDebuggerEnableRequest::default();
        self.call_frame_realms.clear();
        self.scripts.clear();
        self.runtime.release_projected_group("backtrace");
        let backends: Vec<_> = self
            .realms
            .all()
            .into_iter()
            .filter_map(|realm| realm.debugger.backend.clone())
            .collect();
        let results = join_all(backends.iter().map(|backend| backend.disable())).await;
        if let Some(error) = results
            .iter()
            .find_map(|result| result.as_ref().err().cloned())
        {
            return Err(error);
        }
        let successful: Vec<_> = results.into_iter().filter_map(Result::ok).collect();
        Ok(merge_results(&successful))
    }

    async fn get_script_source(
        &mut self,
        params: &Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        exact_keys(params, &["scriptId"])?;
        let script_id = params
            .get("scriptId")
            .and_then(Value::as_str)
            .ok_or_else(|| "Debugger.getScriptSource requires scriptId".to_owned())?;
        if let Some(route) = self.scripts.resolve(script_id) {
            let source = route
                .source
                .get_script_source(&route.script.script_key)
                .await?;
            return Ok(object(vec![("scriptSource", source.into())]));
        }
        if self.scripts.was_unsupported(script_id) || script_id.starts_with("client:") {
            return Err("Client script is no longer available".to_owned());
        }
        self.native
            .request("Debugger.getScriptSource", params.clone())
            .await
    }

    async fn search_in_content(
        &mut self,
        params: &Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        exact_keys(params, &["scriptId", "query", "caseSensitive", "isRegex"])?;
        let script_id = params.get("scriptId").and_then(Value::as_str);
        let query = params.get("query").and_then(Value::as_str);
        let (Some(script_id), Some(query)) = (script_id, query) else {
            return Err("Debugger.searchInContent requires scriptId and query".to_owned());
        };
        if let Some(value) = params.get("caseSensitive") {
            if !value.is_boolean() {
                return Err("Debugger.searchInContent caseSensitive must be a boolean".to_owned());
            }
        }
        if let Some(value) = params.get("isRegex") {
            if !value.is_boolean() {
                return Err("Debugger.searchInContent isRegex must be a boolean".to_owned());
            }
        }
        let route = self.scripts.resolve(script_id).cloned();
        let Some(route) = route else {
            if self.scripts.was_unsupported(script_id) || script_id.starts_with("client:") {
                return Err("Client script is no longer available".to_owned());
            }
            return self
                .native
                .request("Debugger.searchInContent", params.clone())
                .await;
        };
        let source = route
            .source
            .get_script_source(&route.script.script_key)
            .await?;
        let result = search_lines(
            &source,
            query,
            params.get("caseSensitive").and_then(Value::as_bool) == Some(true),
            params.get("isRegex").and_then(Value::as_bool) == Some(true),
        )?;
        Ok(object(vec![(
            "result",
            serde_json::to_value(result).unwrap_or(Value::Null),
        )]))
    }

    async fn evaluate_on_call_frame(
        &mut self,
        params: &Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        let parsed = parse_call_frame_evaluation(params)?;
        if parsed.call_frame_id.starts_with("client:") {
            return Err("Client native debugging is unavailable".to_owned());
        }
        let realms = self.realms.all();
        let realm = self
            .call_frame_realms
            .get(&parsed.call_frame_id)
            .and_then(|owner| {
                realms
                    .iter()
                    .find(|realm| realm.realm_id == *owner)
                    .cloned()
            })
            .or_else(|| {
                realms
                    .iter()
                    .find(|realm| realm.debugger.backend.is_some())
                    .cloned()
            })
            .ok_or_else(|| "No active realm supports call-frame evaluation".to_owned())?;
        let object_group = parsed
            .object_group
            .clone()
            .unwrap_or_else(|| "backtrace".to_owned());
        let backend = realm.debugger.backend.clone().ok_or_else(|| {
            realm
                .debugger
                .unsupported_reason
                .clone()
                .unwrap_or_else(|| "Debugger is unsupported".to_owned())
        })?;
        let mut backend_request = parsed.clone();
        backend_request.object_group = Some(object_group.clone());
        let completion = backend.evaluate_on_call_frame(&backend_request).await?;
        self.runtime
            .project_completion(&realm, completion, &object_group)
            .await
    }

    async fn pause(&self) -> Result<Map<String, Value>, String> {
        let supported: Vec<_> = self
            .realms
            .all()
            .into_iter()
            .filter_map(|realm| realm.debugger.backend.clone())
            .collect();
        if supported.is_empty() {
            return Err("Debugger.pause is unsupported by every active realm".to_owned());
        }
        let results = join_all(supported.iter().map(|backend| backend.pause())).await;
        if let Some(error) = results
            .iter()
            .find_map(|result| result.as_ref().err().cloned())
        {
            return Err(error);
        }
        let successful: Vec<_> = results.into_iter().filter_map(Result::ok).collect();
        Ok(merge_results(&successful))
    }

    async fn resume(&self, params: &Map<String, Value>) -> Result<Map<String, Value>, String> {
        exact_keys(params, &["terminateOnResume"])?;
        let terminate = match params.get("terminateOnResume") {
            None => None,
            Some(value) if value.is_boolean() => value.as_bool(),
            Some(_) => return Err("terminateOnResume must be a boolean".to_owned()),
        };
        let supported: Vec<_> = self
            .realms
            .all()
            .into_iter()
            .filter_map(|realm| realm.debugger.backend.clone())
            .collect();
        if supported.is_empty() {
            return Err("Debugger.resume is unsupported by every active realm".to_owned());
        }
        let results = join_all(supported.iter().map(|backend| backend.resume(terminate))).await;
        if let Some(error) = results
            .iter()
            .find_map(|result| result.as_ref().err().cloned())
        {
            return Err(error);
        }
        let successful: Vec<_> = results.into_iter().filter_map(Result::ok).collect();
        Ok(merge_results(&successful))
    }

    async fn forward_native(&self, request: &CdpRequest) -> Result<Map<String, Value>, String> {
        if let Some(unsupported) = self.unsupported_route(&request.params) {
            return Err(unsupported);
        }
        let params = self.runtime.native_parameters(&request.params)?;
        self.native.request(&request.method, params).await
    }

    fn unsupported_route(&self, params: &Map<String, Value>) -> Option<String> {
        if let Some(script_id) = request_script_id(params) {
            if let Some(route) = self.scripts.resolve(script_id) {
                if let Some(reason) = &route.debugger_unsupported {
                    return Some(reason.clone());
                }
            } else if self.scripts.was_unsupported(script_id) {
                return Some("Client script is no longer available".to_owned());
            }
        }
        for (key, lookup) in [
            ("url", "url"),
            ("urlRegex", "urlRegex"),
            ("scriptHash", "scriptHash"),
        ] {
            let Some(value) = params.get(key).and_then(Value::as_str) else {
                continue;
            };
            let route = match lookup {
                "url" => self.scripts.by_url(value),
                "urlRegex" => self.scripts.by_url_pattern(value),
                _ => self.scripts.by_hash(value),
            };
            if let Some(reason) = route.and_then(|route| route.debugger_unsupported.as_ref()) {
                return Some(reason.clone());
            }
        }
        if let Some(object_id) = params.get("objectId").and_then(Value::as_str) {
            if let Some(reason) = self.runtime.object_route_debugger_unsupported(object_id) {
                return Some(reason);
            }
        }
        None
    }

    async fn publish_catalog(
        &mut self,
        realm: &Arc<InspectorRealmSessionControl>,
    ) -> Result<(), String> {
        if !self.enabled || realm.sources.backend.is_none() {
            return Ok(());
        }
        let source = realm.sources.backend.clone().expect("checked above");
        let scripts = source.list_scripts().await?;
        for script in scripts {
            self.publish_script(realm, source.clone(), script);
        }
        Ok(())
    }

    /// Publish one incremental script from a source-backend subscription.
    pub fn publish_realm_script(
        &mut self,
        realm: &Arc<InspectorRealmSessionControl>,
        source: Arc<dyn DebuggerSourceBackendControl>,
        script: RuntimeScript,
    ) {
        self.publish_script(realm, source, script);
    }

    fn publish_script(
        &mut self,
        realm: &Arc<InspectorRealmSessionControl>,
        source: Arc<dyn DebuggerSourceBackendControl>,
        script: RuntimeScript,
    ) {
        if self.closed
            || !self.enabled
            || !self
                .realms
                .all()
                .iter()
                .any(|active| Arc::ptr_eq(active, realm))
        {
            return;
        }
        let route = DebuggerScriptRoute {
            realm_id: realm.realm_id.clone(),
            debugger_unsupported: realm.debugger.unsupported_reason.clone(),
            source,
            script: script.clone(),
        };
        if self.scripts.register(route) {
            self.transport.send_event(
                "Debugger.scriptParsed",
                script_parsed_params(realm.synthetic_context_id, &script),
            );
        }
    }
}

/// CDP Debugger.scriptParsed parameters, matching the oracle projector exactly.
pub fn script_parsed_params(synthetic_context_id: Option<u64>, script: &RuntimeScript) -> Value {
    let mut params = Map::new();
    params.insert(
        "scriptId".to_owned(),
        cdp_script_id(&script.script_key).into(),
    );
    params.insert("url".to_owned(), script.url.clone().into());
    params.insert("startLine".to_owned(), script.start_line.into());
    params.insert("startColumn".to_owned(), script.start_column.into());
    params.insert("endLine".to_owned(), script.end_line.into());
    params.insert("endColumn".to_owned(), script.end_column.into());
    params.insert(
        "executionContextId".to_owned(),
        script
            .execution_context_id
            .or(synthetic_context_id)
            .unwrap_or(0)
            .into(),
    );
    params.insert("hash".to_owned(), script.hash.clone().into());
    params.insert(
        "buildId".to_owned(),
        script.build_id.clone().unwrap_or_default().into(),
    );
    if let Some(source_map_url) = &script.source_map_url {
        params.insert("sourceMapURL".to_owned(), source_map_url.clone().into());
    }
    if let Some(is_module) = script.is_module {
        params.insert("isModule".to_owned(), is_module.into());
    }
    if let Some(length) = script.length {
        params.insert("length".to_owned(), length.into());
    }
    Value::Object(params)
}

/// Parse Debugger.evaluateOnCallFrame without silently accepting unsupported options.
pub fn parse_call_frame_evaluation(
    params: &Map<String, Value>,
) -> Result<RuntimeCallFrameEvaluationRequest, String> {
    exact_keys(
        params,
        &[
            "callFrameId",
            "expression",
            "objectGroup",
            "includeCommandLineAPI",
            "silent",
            "returnByValue",
            "generatePreview",
            "throwOnSideEffect",
            "timeout",
        ],
    )?;
    let call_frame_id = params.get("callFrameId").and_then(Value::as_str);
    let expression = params.get("expression").and_then(Value::as_str);
    let (Some(call_frame_id), Some(expression)) = (call_frame_id, expression) else {
        return Err("Debugger.evaluateOnCallFrame requires callFrameId and expression".to_owned());
    };
    if let Some(timeout) = params.get("timeout") {
        if timeout
            .as_f64()
            .is_none_or(|value| !value.is_finite() || value < 0.0)
        {
            return Err(
                "Debugger.evaluateOnCallFrame timeout must be a non-negative number".to_owned(),
            );
        }
    }
    Ok(RuntimeCallFrameEvaluationRequest {
        call_frame_id: call_frame_id.to_owned(),
        expression: expression.to_owned(),
        object_group: optional_string(params, "objectGroup")?,
        include_command_line_api: optional_boolean(params, "includeCommandLineAPI")?,
        silent: optional_boolean(params, "silent")?,
        return_by_value: optional_boolean(params, "returnByValue")?,
        generate_preview: optional_boolean(params, "generatePreview")?,
        throw_on_side_effect: optional_boolean(params, "throwOnSideEffect")?,
        timeout_ms: params.get("timeout").and_then(Value::as_f64),
    })
}

/// Find a ScriptId carried directly or by a Debugger location parameter.
pub fn request_script_id(params: &Map<String, Value>) -> Option<&str> {
    if let Some(script_id) = params.get("scriptId").and_then(Value::as_str) {
        return Some(script_id);
    }
    for key in ["location", "start", "end"] {
        if let Some(script_id) = params
            .get(key)
            .and_then(Value::as_object)
            .and_then(|object| object.get("scriptId"))
            .and_then(Value::as_str)
        {
            return Some(script_id);
        }
    }
    None
}

/// Exact line-oriented Debugger.searchInContent behavior.
pub fn search_lines(
    source: &str,
    query: &str,
    case_sensitive: bool,
    is_regex: bool,
) -> Result<Vec<SearchMatch>, String> {
    let expression = if is_regex {
        Some(
            regex::RegexBuilder::new(query)
                .case_insensitive(!case_sensitive)
                .build()
                .map_err(|error| error.to_string())?,
        )
    } else {
        None
    };
    let expected = if case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    };
    let mut result = Vec::new();
    for (line_number, line_content) in source.split('\n').enumerate() {
        let matches = if let Some(expression) = &expression {
            expression.is_match(line_content)
        } else if case_sensitive {
            line_content.contains(&expected)
        } else {
            line_content.to_lowercase().contains(&expected)
        };
        if matches {
            result.push(SearchMatch {
                line_number: line_number as u64,
                line_content: line_content.to_owned(),
            });
        }
    }
    Ok(result)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMatch {
    pub line_number: u64,
    pub line_content: String,
}

fn project_location(location: &RuntimeDebuggerLocation) -> Value {
    let mut projected = Map::new();
    projected.insert(
        "scriptId".to_owned(),
        cdp_script_id(&location.script_key).into(),
    );
    projected.insert("lineNumber".to_owned(), location.line_number.into());
    if let Some(column_number) = location.column_number {
        projected.insert("columnNumber".to_owned(), column_number.into());
    }
    Value::Object(projected)
}

fn project_stack_trace(trace: &RuntimeStackTrace) -> Value {
    let mut projected = Map::new();
    if let Some(description) = &trace.description {
        projected.insert("description".to_owned(), description.clone().into());
    }
    projected.insert(
        "callFrames".to_owned(),
        Value::Array(
            trace
                .call_frames
                .iter()
                .map(|frame| {
                    let mut value = Map::new();
                    value.insert(
                        "functionName".to_owned(),
                        frame.function_name.clone().into(),
                    );
                    value.insert(
                        "scriptId".to_owned(),
                        frame
                            .script_key
                            .as_ref()
                            .map(cdp_script_id)
                            .unwrap_or_else(|| "0".to_owned())
                            .into(),
                    );
                    value.insert("url".to_owned(), frame.url.clone().into());
                    value.insert("lineNumber".to_owned(), frame.line_number.into());
                    value.insert("columnNumber".to_owned(), frame.column_number.into());
                    Value::Object(value)
                })
                .collect(),
        ),
    );
    if let Some(parent) = &trace.parent {
        projected.insert("parent".to_owned(), project_stack_trace(parent));
    }
    Value::Object(projected)
}

async fn rollback_enable(realms: &[Arc<InspectorRealmSessionControl>]) {
    let backends: Vec<_> = realms
        .iter()
        .filter_map(|realm| realm.debugger.backend.clone())
        .collect();
    let _ = join_all(backends.iter().map(|backend| backend.disable())).await;
}

fn merge_results(results: &[Map<String, Value>]) -> Map<String, Value> {
    let mut merged = Map::new();
    for result in results {
        for (key, value) in result {
            merged.insert(key.clone(), value.clone());
        }
    }
    merged
}

fn exact_keys(params: &Map<String, Value>, keys: &[&str]) -> Result<(), String> {
    for key in params.keys() {
        if !keys.contains(&key.as_str()) {
            return Err(format!("Unexpected parameter {key}"));
        }
    }
    Ok(())
}

fn optional_string(params: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match params.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn optional_boolean(params: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match params.get(key) {
        None => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

fn object(entries: Vec<(&str, Value)>) -> Map<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}
