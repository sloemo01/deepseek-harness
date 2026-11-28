//! CDP projection for realm-neutral scripts and debugger events, plus the
//! connection-local routing registry from CDP ScriptId values to source backends.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::units::u046a::cdp::{RuntimeRemoteObject, RuntimeScript, RuntimeStackTrace};
use crate::units::u046a::ids::{RuntimeBackendObjectHandle, RuntimeScriptKey};

use super::debugger_types::{RuntimeDebuggerEvent, RuntimeDebuggerLocation};
use super::realm::{CdpScriptId, SourceBackend};

/// Outbound CDP event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CdpNotification {
    pub method: String,
    pub params: Map<String, Value>,
}

/// Minimal identity/capability facade of a realm session needed by debugger projection.
/// The full lifecycle object is owned by the Worker realm model in `u047c`; supplying
/// this narrow seam keeps projection deterministic and testable without circular lane
/// dependencies.
pub trait DebuggerRealmFacade: Send + Sync {
    /// Stable object identity for one connection-local session incarnation.
    fn session_identity(&self) -> u64;
    /// Numeric execution context when this realm is a synthetic Client context.
    fn synthetic_context_id(&self) -> Option<i64>;
    /// Whether the realm currently has a supported debugger backend.
    fn debugger_supported(&self) -> bool;
}

/// Runtime object projection supplied by the connection-local Runtime domain.
pub trait RuntimeObjectProjector: Send + Sync {
    fn project_remote_object(
        &self,
        realm: &dyn DebuggerRealmFacade,
        object: &RuntimeRemoteObject<RuntimeBackendObjectHandle>,
        group: &str,
    ) -> Value;
}

/// Preserve a branded script key as its CDP wire identifier.
pub fn cdp_script_id(script_key: &RuntimeScriptKey) -> Result<CdpScriptId, String> {
    CdpScriptId::new(script_key.as_str(), "scriptId")
}

fn insert_number<T>(object: &mut Map<String, Value>, key: &str, value: T)
where
    Value: From<T>,
{
    object.insert(key.to_owned(), Value::from(value));
}

/// Project one common script descriptor to `Debugger.scriptParsed`.
pub fn script_parsed_event(
    realm: &dyn DebuggerRealmFacade,
    script: &RuntimeScript,
) -> Result<CdpNotification, String> {
    let mut params = Map::new();
    params.insert(
        "scriptId".to_owned(),
        Value::String(cdp_script_id(&script.script_key)?.into_string()),
    );
    params.insert("url".to_owned(), Value::String(script.url.clone()));
    insert_number(&mut params, "startLine", script.start_line);
    insert_number(&mut params, "startColumn", script.start_column);
    insert_number(&mut params, "endLine", script.end_line);
    insert_number(&mut params, "endColumn", script.end_column);
    let execution_context = script
        .execution_context_id
        .map(|id| Value::from(id))
        .or_else(|| realm.synthetic_context_id().map(Value::from))
        .unwrap_or_else(|| Value::from(0));
    params.insert("executionContextId".to_owned(), execution_context);
    params.insert("hash".to_owned(), Value::String(script.hash.clone()));
    params.insert(
        "buildId".to_owned(),
        Value::String(script.build_id.clone().unwrap_or_default()),
    );
    if let Some(source_map_url) = &script.source_map_url {
        params.insert(
            "sourceMapURL".to_owned(),
            Value::String(source_map_url.clone()),
        );
    }
    if let Some(is_module) = script.is_module {
        params.insert("isModule".to_owned(), Value::Bool(is_module));
    }
    if let Some(length) = script.length {
        insert_number(&mut params, "length", length);
    }
    Ok(CdpNotification {
        method: "Debugger.scriptParsed".to_owned(),
        params,
    })
}

/// Project one common debugger event and all nested Runtime objects to CDP.
pub fn debugger_event(
    realm: &dyn DebuggerRealmFacade,
    event: &RuntimeDebuggerEvent<RuntimeBackendObjectHandle>,
    runtime: &dyn RuntimeObjectProjector,
) -> Result<CdpNotification, String> {
    match event {
        RuntimeDebuggerEvent::Paused {
            call_frames,
            reason,
            data,
            hit_breakpoints,
            async_stack_trace,
        } => {
            let mut frames = Vec::with_capacity(call_frames.len());
            for frame in call_frames {
                let mut projected = Map::new();
                projected.insert(
                    "callFrameId".to_owned(),
                    Value::String(frame.call_frame_id.clone()),
                );
                projected.insert(
                    "functionName".to_owned(),
                    Value::String(frame.function_name.clone()),
                );
                if let Some(function_location) = &frame.function_location {
                    projected.insert(
                        "functionLocation".to_owned(),
                        Value::Object(location(function_location)?),
                    );
                }
                projected.insert(
                    "location".to_owned(),
                    Value::Object(location(&frame.location)?),
                );
                projected.insert("url".to_owned(), Value::String(frame.url.clone()));
                let mut scopes = Vec::with_capacity(frame.scope_chain.len());
                for scope in &frame.scope_chain {
                    let mut projected_scope = Map::new();
                    projected_scope.insert("type".to_owned(), Value::String(scope.kind.clone()));
                    projected_scope.insert(
                        "object".to_owned(),
                        runtime.project_remote_object(realm, &scope.object, "backtrace"),
                    );
                    if let Some(name) = &scope.name {
                        projected_scope.insert("name".to_owned(), Value::String(name.clone()));
                    }
                    if let Some(start) = &scope.start_location {
                        projected_scope
                            .insert("startLocation".to_owned(), Value::Object(location(start)?));
                    }
                    if let Some(end) = &scope.end_location {
                        projected_scope
                            .insert("endLocation".to_owned(), Value::Object(location(end)?));
                    }
                    scopes.push(Value::Object(projected_scope));
                }
                projected.insert("scopeChain".to_owned(), Value::Array(scopes));
                projected.insert(
                    "this".to_owned(),
                    runtime.project_remote_object(realm, &frame.this_object, "backtrace"),
                );
                if let Some(return_value) = &frame.return_value {
                    projected.insert(
                        "returnValue".to_owned(),
                        runtime.project_remote_object(realm, return_value, "backtrace"),
                    );
                }
                frames.push(Value::Object(projected));
            }
            let mut params = Map::new();
            params.insert("callFrames".to_owned(), Value::Array(frames));
            params.insert("reason".to_owned(), Value::String(reason.clone()));
            if let Some(data) = data {
                params.insert("data".to_owned(), data.clone());
            }
            if let Some(hit_breakpoints) = hit_breakpoints {
                params.insert(
                    "hitBreakpoints".to_owned(),
                    Value::Array(hit_breakpoints.iter().cloned().map(Value::String).collect()),
                );
            }
            if let Some(async_stack_trace) = async_stack_trace {
                params.insert(
                    "asyncStackTrace".to_owned(),
                    Value::Object(stack_trace(async_stack_trace)?),
                );
            }
            Ok(CdpNotification {
                method: "Debugger.paused".to_owned(),
                params,
            })
        }
        RuntimeDebuggerEvent::Resumed => Ok(CdpNotification {
            method: "Debugger.resumed".to_owned(),
            params: Map::new(),
        }),
        RuntimeDebuggerEvent::BreakpointResolved {
            breakpoint_id,
            location: breakpoint_location,
        } => {
            let mut params = Map::new();
            params.insert(
                "breakpointId".to_owned(),
                Value::String(breakpoint_id.clone()),
            );
            params.insert(
                "location".to_owned(),
                Value::Object(location(breakpoint_location)?),
            );
            Ok(CdpNotification {
                method: "Debugger.breakpointResolved".to_owned(),
                params,
            })
        }
    }
}

fn location(value: &RuntimeDebuggerLocation) -> Result<Map<String, Value>, String> {
    let mut object = Map::new();
    object.insert(
        "scriptId".to_owned(),
        Value::String(cdp_script_id(&value.script_key)?.into_string()),
    );
    insert_number(&mut object, "lineNumber", value.line_number);
    if let Some(column) = value.column_number {
        insert_number(&mut object, "columnNumber", column);
    }
    Ok(object)
}

fn stack_trace(value: &RuntimeStackTrace) -> Result<Map<String, Value>, String> {
    let mut object = Map::new();
    if let Some(description) = &value.description {
        object.insert("description".to_owned(), Value::String(description.clone()));
    }
    let mut frames = Vec::with_capacity(value.call_frames.len());
    for frame in &value.call_frames {
        let mut projected = Map::new();
        projected.insert(
            "functionName".to_owned(),
            Value::String(frame.function_name.clone()),
        );
        let script_id = match &frame.script_key {
            Some(script_key) => cdp_script_id(script_key)?.into_string(),
            None => "0".to_owned(),
        };
        projected.insert("scriptId".to_owned(), Value::String(script_id));
        projected.insert("url".to_owned(), Value::String(frame.url.clone()));
        insert_number(&mut projected, "lineNumber", frame.line_number);
        insert_number(&mut projected, "columnNumber", frame.column_number);
        frames.push(Value::Object(projected));
    }
    object.insert("callFrames".to_owned(), Value::Array(frames));
    if let Some(parent) = &value.parent {
        object.insert("parent".to_owned(), Value::Object(stack_trace(parent)?));
    }
    Ok(object)
}

/// One script and the realm source backend that owns its content.
pub struct DebuggerScriptRoute {
    pub realm: Arc<dyn DebuggerRealmFacade>,
    pub source: Arc<dyn SourceBackend>,
    pub script: RuntimeScript,
}

/// Tracks active and retired scripts without exposing source transport ids.
pub struct DebuggerScriptRegistry {
    routes: HashMap<CdpScriptId, DebuggerScriptRoute>,
    insertion_order: Vec<CdpScriptId>,
    retired_unsupported: HashSet<CdpScriptId>,
}

impl Default for DebuggerScriptRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl DebuggerScriptRegistry {
    pub fn new() -> Self {
        Self {
            routes: HashMap::new(),
            insertion_order: Vec::new(),
            retired_unsupported: HashSet::new(),
        }
    }

    /// Register one realm script under its globally unique Runtime script key.
    pub fn register(&mut self, route: DebuggerScriptRoute) -> Result<(CdpScriptId, bool), String> {
        let script_id = cdp_script_id(&route.script.script_key)?;
        if let Some(current) = self.routes.get(&script_id) {
            if current.realm.session_identity() != route.realm.session_identity() {
                return Err(format!(
                    "Inspector realms produced the same script key {script_id}"
                ));
            }
        }
        let fresh = !self.routes.contains_key(&script_id);
        if fresh {
            self.insertion_order.push(script_id.clone());
        }
        self.routes.insert(script_id.clone(), route);
        Ok((script_id, fresh))
    }

    /// Resolve an active CDP ScriptId. Invalid identifier text is an error rather
    /// than a cache miss, matching `cdpStringId` in the TypeScript oracle.
    pub fn resolve(&self, script_id: &str) -> Result<Option<&DebuggerScriptRoute>, String> {
        let id = CdpScriptId::new(script_id, "scriptId")?;
        Ok(self.routes.get(&id))
    }

    /// Resolve a script by its exact URL.
    pub fn by_url(&self, url: &str) -> Option<&DebuggerScriptRoute> {
        self.insertion_order
            .iter()
            .filter_map(|id| self.routes.get(id))
            .find(|route| route.script.url == url)
    }

    /// Resolve a script by its exact content hash.
    pub fn by_hash(&self, hash: &str) -> Option<&DebuggerScriptRoute> {
        self.insertion_order
            .iter()
            .filter_map(|id| self.routes.get(id))
            .find(|route| route.script.hash == hash)
    }

    /// Resolve the first script whose URL matches a breakpoint regular-expression facade.
    /// Native JavaScript `RegExp` compilation is engine-owned; the caller supplies the
    /// already-compiled predicate so no incompatible regex dialect is substituted here.
    pub fn by_url_pattern(&self, matches: impl Fn(&str) -> bool) -> Option<&DebuggerScriptRoute> {
        self.insertion_order
            .iter()
            .filter_map(|id| self.routes.get(id))
            .find(|route| matches(route.script.url.as_str()))
    }

    /// Test whether a disconnected script belonged to a realm without active debugging.
    /// Invalid identifier text is an error rather than false, matching `cdpStringId`.
    pub fn was_unsupported(&self, script_id: &str) -> Result<bool, String> {
        let id = CdpScriptId::new(script_id, "scriptId")?;
        Ok(self.retired_unsupported.contains(&id))
    }

    /// Forget scripts for one closed realm while retaining their unsupported identity.
    pub fn remove_realm(&mut self, realm: &Arc<dyn DebuggerRealmFacade>) {
        let keys: Vec<CdpScriptId> = self
            .routes
            .iter()
            .filter(|(_, route)| route.realm.session_identity() == realm.session_identity())
            .map(|(id, _)| id.clone())
            .collect();
        for script_id in keys {
            self.routes.remove(&script_id);
            self.insertion_order.retain(|id| id != &script_id);
            if !realm.debugger_supported() {
                self.retired_unsupported.insert(script_id);
            }
        }
    }

    /// Forget all active and retired script routes.
    pub fn clear(&mut self) {
        self.routes.clear();
        self.insertion_order.clear();
        self.retired_unsupported.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u046a::ids::RuntimeScriptKey;

    struct Realm(u64, Option<i64>, bool);

    impl DebuggerRealmFacade for Realm {
        fn session_identity(&self) -> u64 {
            self.0
        }

        fn synthetic_context_id(&self) -> Option<i64> {
            self.1
        }

        fn debugger_supported(&self) -> bool {
            self.2
        }
    }

    #[allow(dead_code)]
    struct Projector;

    impl RuntimeObjectProjector for Projector {
        fn project_remote_object(
            &self,
            _realm: &dyn DebuggerRealmFacade,
            object: &RuntimeRemoteObject<RuntimeBackendObjectHandle>,
            _group: &str,
        ) -> Value {
            serde_json::json!({"type": object.descriptor.kind})
        }
    }

    fn script(key: &str) -> RuntimeScript {
        RuntimeScript {
            script_key: RuntimeScriptKey::new(key).expect("id"),
            url: "https://test/script.js".to_owned(),
            hash: "hash".to_owned(),
            build_id: None,
            source_map_url: None,
            start_line: 0,
            start_column: 0,
            end_line: 1,
            end_column: 0,
            execution_context_id: None,
            is_module: None,
            length: None,
        }
    }

    #[test]
    fn projects_script_parsed_with_synthetic_context_fallback() {
        let realm = Realm(1, Some(-2), true);
        let event = script_parsed_event(&realm, &script("script-1")).expect("projection");
        assert_eq!(event.method, "Debugger.scriptParsed");
        assert_eq!(
            event.params.get("executionContextId"),
            Some(&Value::from(-2))
        );
        assert_eq!(
            event.params.get("buildId"),
            Some(&Value::String(String::new()))
        );
    }

    #[test]
    fn script_registry_rejects_cross_realm_key_collisions() {
        let realm_a: Arc<dyn DebuggerRealmFacade> = Arc::new(Realm(1, None, true));
        let realm_b: Arc<dyn DebuggerRealmFacade> = Arc::new(Realm(2, None, true));
        let source: Arc<dyn SourceBackend> = Arc::new(NoSource);
        let mut registry = DebuggerScriptRegistry::new();
        registry
            .register(DebuggerScriptRoute {
                realm: realm_a,
                source: source.clone(),
                script: script("same"),
            })
            .expect("first registration");
        assert!(
            registry
                .register(DebuggerScriptRoute {
                    realm: realm_b,
                    source,
                    script: script("same"),
                })
                .expect_err("collision")
                .contains("same script key")
        );
    }

    struct NoSource;

    #[dsh_prelude::async_trait]
    impl SourceBackend for NoSource {
        async fn list_scripts(
            &self,
        ) -> super::super::realm::RealmBackendResult<Vec<RuntimeScript>> {
            Ok(Vec::new())
        }

        async fn get_script_source(
            &self,
            _script_key: &RuntimeScriptKey,
        ) -> super::super::realm::RealmBackendResult<String> {
            Err("unsupported".to_owned())
        }

        async fn get_source_map(
            &self,
            _script_key: &RuntimeScriptKey,
        ) -> super::super::realm::RealmBackendResult<Option<String>> {
            Ok(None)
        }

        fn subscribe(
            &self,
            _listener: Box<dyn Fn(RuntimeScript) + Send + Sync>,
        ) -> super::super::realm::BackendDisposer {
            Box::new(|| {})
        }
    }
}
