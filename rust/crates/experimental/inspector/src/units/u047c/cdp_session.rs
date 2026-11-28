//! Per-DevTools-connection CDP dispatcher.
//!
//! Concrete Runtime/Debugger/DOM/Network domain objects are owned by parallel migration
//! units. This module implements the exact routing, response/error envelopes, Client
//! source filtering, asynchronous Cordis-tree response behavior, and close ordering over
//! narrow facades those units can implement without circular ownership.

use dsh_prelude::serde_json::{Map, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use crate::units::u046a::cordis::CordisRuntimeTree;
use crate::units::u046a::ids::InspectorSourceId;
use crate::units::u046b::hub::InspectorSourceView;
use crate::units::u047b::cordis_model::cordis_runtime_source_id;

use super::realm_model::InspectorRealmSessionSet;

/// Parsed client request.
#[derive(Clone, Debug, PartialEq)]
pub struct CdpRequest {
    pub id: u64,
    pub method: String,
    pub params: Map<String, Value>,
}

/// Parse one DevTools request before routing it.
pub fn parse_cdp_request(value: &Value) -> Result<CdpRequest, String> {
    let Some(object) = value.as_object() else {
        return Err("inspector CDP: invalid request".to_owned());
    };
    let id = object.get("id").and_then(Value::as_u64);
    let method = object.get("method").and_then(Value::as_str);
    if id.is_none_or(|id| id > 9_007_199_254_740_991)
        || method.is_none_or(str::is_empty)
        || object
            .get("params")
            .is_some_and(|params| !params.is_object())
    {
        return Err("inspector CDP: invalid request".to_owned());
    }
    Ok(CdpRequest {
        id: id.unwrap_or_default(),
        method: method.unwrap_or_default().to_owned(),
        params: object
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
    })
}

/// Build a stable CDP error response.
pub fn cdp_error(id: u64, code: i64, message: &str) -> Value {
    let mut error = Map::new();
    error.insert("code".to_owned(), Value::from(code));
    error.insert("message".to_owned(), Value::String(message.to_owned()));
    let mut response = Map::new();
    response.insert("id".to_owned(), Value::from(id));
    response.insert("error".to_owned(), Value::Object(error));
    Value::Object(response)
}

fn cdp_response(id: u64, result: Value) -> Value {
    let mut response = Map::new();
    response.insert("id".to_owned(), Value::from(id));
    response.insert("result".to_owned(), result);
    Value::Object(response)
}

/// Serialize the Worker source diagnostic shape without requiring the parallel hub unit
/// to widen its public type derives.
fn source_views_json(sources: &[InspectorSourceView]) -> Value {
    Value::Array(
        sources
            .iter()
            .map(|source| {
                let mut object = Map::new();
                object.insert(
                    "sourceId".to_owned(),
                    Value::String(source.source_id.clone()),
                );
                object.insert(
                    "generation".to_owned(),
                    Value::String(source.generation.clone()),
                );
                object.insert(
                    "kind".to_owned(),
                    serde_json::to_value(source.kind).unwrap_or(Value::Null),
                );
                object.insert("label".to_owned(), Value::String(source.label.clone()));
                object.insert(
                    "capabilities".to_owned(),
                    Value::Array(
                        source
                            .capabilities
                            .iter()
                            .cloned()
                            .map(Value::String)
                            .collect(),
                    ),
                );
                object.insert(
                    "expectedSequence".to_owned(),
                    Value::from(source.expected_sequence),
                );
                object.insert("dropped".to_owned(), Value::from(source.dropped));
                let mut topics = Map::new();
                for (topic, count) in &source.topics {
                    topics.insert(topic.clone(), Value::from(*count));
                }
                object.insert("topics".to_owned(), Value::Object(topics));
                Value::Object(object)
            })
            .collect(),
    )
}

/// A connected DevTools transport.
pub trait CdpTransport: Send + Sync {
    fn send(&self, payload: Value);
    fn close(&self);
}

pub type SharedTransport = Arc<dyn CdpTransport>;

/// Narrow mutable-domain facade. Domain `handle` implementations retain TypeScript's
/// synchronous routing contract; their internal asynchronous operations are owned by the
/// domain and respond through the transport later.
pub trait CdpRoutableDomain: Send {
    fn handle(&mut self, request: &CdpRequest) -> Result<bool, String>;
    fn close(&mut self);
}

/// DOM facade operations consumed before and independently of normal routing.
pub trait CordisDomFacade: CdpRoutableDomain {
    /// Receive the exact untrusted field value (including absence) supplied by CDP.
    /// The concrete DOM domain owns type validation, as in the TypeScript session.
    fn release_object(&mut self, object_id: Option<&Value>);
    fn release_object_group(&mut self, object_group: Option<&Value>);
}

/// Runtime facade native-parameter projection consumed by Host-native routing.
pub trait RuntimeFacade: CdpRoutableDomain {
    fn native_parameters(&self, params: &Map<String, Value>) -> Map<String, Value>;
}

pub trait DebuggerFacade: CdpRoutableDomain {}

pub trait NativeDomainsFacade: Send {
    fn owns(&self, method: &str) -> bool;
    fn handle(&mut self, request: CdpRequest) -> Result<(), String>;
    fn close(&mut self);
}

pub trait NetworkDomainFacade: Send {
    fn handle(
        &mut self,
        method: &str,
        params: Map<String, Value>,
        sink: &dyn Fn(&str, Map<String, Value>),
    ) -> Result<Value, String>;
    fn detach(&mut self);
}

pub trait SourceStatusFacade: Send + Sync {
    fn describe(&self) -> Vec<InspectorSourceView>;
    fn subscribe_status(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn FnOnce() + Send>;
}

pub type CordisTreeFuture = Pin<Box<dyn Future<Output = Result<CordisRuntimeTree, String>> + Send>>;

pub trait CordisRuntimeTreeReaderFacade: Send + Sync {
    fn get_tree(&self) -> CordisTreeFuture;
}

/// Target metadata for scaffold methods owned by the target unit.
pub trait ScaffoldHandler: Send + Sync {
    fn handle(&self, request: &CdpRequest) -> Result<Option<Value>, String>;
}

/// Constructor dependencies already opened for this connection.
pub struct CdpSessionParts {
    pub transport: SharedTransport,
    pub sources: Arc<dyn SourceStatusFacade>,
    pub network: Arc<Mutex<dyn NetworkDomainFacade>>,
    pub dom: Arc<Mutex<dyn CordisDomFacade>>,
    pub scoped_dom: Option<Arc<Mutex<dyn CordisDomFacade>>>,
    pub runtime: Arc<Mutex<dyn RuntimeFacade>>,
    pub debugger: Arc<Mutex<dyn DebuggerFacade>>,
    pub native_domains: Arc<Mutex<dyn NativeDomainsFacade>>,
    pub cordis_trees: Arc<dyn CordisRuntimeTreeReaderFacade>,
    pub scaffold: Arc<dyn ScaffoldHandler>,
    pub realm_sessions: Arc<InspectorRealmSessionSet>,
    pub client_source_id: Option<InspectorSourceId>,
}

/// Per-connection CDP dispatcher with optional Client selection; Host remains visible.
pub struct CdpSession {
    transport: SharedTransport,
    sources: Arc<dyn SourceStatusFacade>,
    network: Arc<Mutex<dyn NetworkDomainFacade>>,
    dom: Arc<Mutex<dyn CordisDomFacade>>,
    scoped_dom: Option<Arc<Mutex<dyn CordisDomFacade>>>,
    runtime: Arc<Mutex<dyn RuntimeFacade>>,
    debugger: Arc<Mutex<dyn DebuggerFacade>>,
    native_domains: Arc<Mutex<dyn NativeDomainsFacade>>,
    cordis_trees: Arc<dyn CordisRuntimeTreeReaderFacade>,
    scaffold: Arc<dyn ScaffoldHandler>,
    realm_sessions: Arc<InspectorRealmSessionSet>,
    client_source_id: Option<InspectorSourceId>,
    diagnostics_enabled: Mutex<bool>,
    unsubscribe_sources: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl CdpSession {
    pub fn new(parts: CdpSessionParts) -> Arc<Self> {
        let session = Arc::new(Self {
            transport: parts.transport,
            sources: parts.sources,
            network: parts.network,
            dom: parts.dom,
            scoped_dom: parts.scoped_dom,
            runtime: parts.runtime,
            debugger: parts.debugger,
            native_domains: parts.native_domains,
            cordis_trees: parts.cordis_trees,
            scaffold: parts.scaffold,
            realm_sessions: parts.realm_sessions,
            client_source_id: parts.client_source_id,
            diagnostics_enabled: Mutex::new(false),
            unsubscribe_sources: Mutex::new(None),
        });
        let weak = Arc::downgrade(&session);
        let unsubscribe = session.sources.subscribe_status(Box::new(move || {
            let Some(session) = weak.upgrade() else {
                return;
            };
            if *session
                .diagnostics_enabled
                .lock()
                .expect("diagnostics state poisoned")
            {
                let mut params = Map::new();
                params.insert(
                    "sources".to_owned(),
                    source_views_json(&session.visible_sources()),
                );
                session.send_event("DSHInspector.sourcesChanged", params);
            }
        }));
        *session
            .unsubscribe_sources
            .lock()
            .expect("source unsubscribe slot poisoned") = Some(unsubscribe);
        session
    }

    /// Validate constructor-time realm/native support exactly as the concrete TypeScript
    /// session does. Integration calls this after creating its session set.
    pub fn validate_host_native_support(realms: &InspectorRealmSessionSet) -> Result<(), String> {
        let host = realms.host()?;
        match &host.native_domains {
            crate::units::u047b::realm::RealmCapability::Unsupported { reason } => {
                Err(reason.clone())
            }
            crate::units::u047b::realm::RealmCapability::Supported { .. } => Ok(()),
        }
    }

    /// Parse and dispatch one raw CDP request. Invalid frames close this client only.
    pub fn receive(self: &Arc<Self>, value: &Value) {
        let request = match parse_cdp_request(value) {
            Ok(request) => request,
            Err(_) => {
                self.transport.close();
                return;
            }
        };
        if let Err(error) = self.dispatch(&request) {
            self.transport.send(cdp_error(request.id, -32000, &error));
        }
    }

    fn dispatch(self: &Arc<Self>, request: &CdpRequest) -> Result<(), String> {
        if request.method == "Runtime.releaseObject" {
            self.dom
                .lock()
                .expect("DOM domain poisoned")
                .release_object(request.params.get("objectId"));
        }
        if request.method == "Runtime.releaseObjectGroup" {
            self.dom
                .lock()
                .expect("DOM domain poisoned")
                .release_object_group(request.params.get("objectGroup"));
        }
        if self
            .dom
            .lock()
            .expect("DOM domain poisoned")
            .handle(request)?
        {
            return Ok(());
        }
        if self
            .runtime
            .lock()
            .expect("Runtime domain poisoned")
            .handle(request)?
        {
            return Ok(());
        }
        if self
            .debugger
            .lock()
            .expect("Debugger domain poisoned")
            .handle(request)?
        {
            return Ok(());
        }
        if self
            .native_domains
            .lock()
            .expect("native domains poisoned")
            .owns(&request.method)
        {
            let native_params = self
                .runtime
                .lock()
                .expect("Runtime domain poisoned")
                .native_parameters(&request.params);
            let mut native_request = request.clone();
            native_request.params = native_params;
            self.native_domains
                .lock()
                .expect("native domains poisoned")
                .handle(native_request)?;
            return Ok(());
        }
        if request.method.starts_with("Network.") {
            let sink = |method: &str, params: Map<String, Value>| self.send_event(method, params);
            let result = self
                .network
                .lock()
                .expect("Network domain poisoned")
                .handle(&request.method, request.params.clone(), &sink)?;
            self.transport.send(cdp_response(request.id, result));
            return Ok(());
        }
        match request.method.as_str() {
            "DSHInspector.enable" => {
                *self
                    .diagnostics_enabled
                    .lock()
                    .expect("diagnostics state poisoned") = true;
                let mut result = Map::new();
                result.insert(
                    "sources".to_owned(),
                    source_views_json(&self.visible_sources()),
                );
                self.transport
                    .send(cdp_response(request.id, Value::Object(result)));
            }
            "DSHInspector.disable" => {
                *self
                    .diagnostics_enabled
                    .lock()
                    .expect("diagnostics state poisoned") = false;
                self.transport
                    .send(cdp_response(request.id, Value::Object(Map::new())));
            }
            "DSHInspector.getSources" => {
                let mut result = Map::new();
                result.insert(
                    "sources".to_owned(),
                    source_views_json(&self.visible_sources()),
                );
                self.transport
                    .send(cdp_response(request.id, Value::Object(result)));
            }
            "DSHInspector.getCordisTree" => {
                let transport = self.transport.clone();
                let session = self.clone();
                let id = request.id;
                let future = self.cordis_trees.get_tree();
                dsh_prelude::tokio::spawn(async move {
                    match future.await {
                        Ok(tree) => {
                            let mut result = Map::new();
                            result.insert(
                                "tree".to_owned(),
                                serde_json::to_value(session.visible_tree(&tree))
                                    .unwrap_or(Value::Null),
                            );
                            transport.send(cdp_response(id, Value::Object(result)));
                        }
                        Err(error) => {
                            transport.send(cdp_error(id, -32000, &error));
                        }
                    }
                });
            }
            _ => {
                if let Some(result) = self.scaffold.handle(request)? {
                    self.transport.send(cdp_response(request.id, result));
                } else {
                    self.transport.send(cdp_error(
                        request.id,
                        -32601,
                        &format!("Method not found: {}", request.method),
                    ));
                }
            }
        }
        Ok(())
    }

    fn visible_sources(&self) -> Vec<InspectorSourceView> {
        self.sources
            .describe()
            .into_iter()
            .filter(|source| {
                self.client_source_id.is_none()
                    || matches!(
                        source.kind,
                        crate::units::u046a::cordis::CordisRuntimeSourceKind::Host
                    )
                    || self
                        .client_source_id
                        .as_ref()
                        .is_some_and(|id| id.as_str() == source.source_id)
            })
            .collect()
    }

    fn visible_tree(&self, tree: &CordisRuntimeTree) -> CordisRuntimeTree {
        let Some(client_source_id) = &self.client_source_id else {
            return tree.clone();
        };
        let Ok(source_id) = cordis_runtime_source_id(client_source_id.as_str()) else {
            return tree.clone();
        };
        let mut filtered = tree.clone();
        filtered
            .clients
            .retain(|client| client.source.source_id == source_id);
        filtered
    }

    /// Push one CDP event.
    pub fn send_event(&self, method: &str, params: Map<String, Value>) {
        let mut event = Map::new();
        event.insert("method".to_owned(), Value::String(method.to_owned()));
        event.insert("params".to_owned(), Value::Object(params));
        self.transport.send(Value::Object(event));
    }

    /// Release every connection-owned V8 and domain resource in the exact TypeScript order.
    pub fn close(&self) {
        if let Some(unsubscribe) = self
            .unsubscribe_sources
            .lock()
            .expect("source unsubscribe slot poisoned")
            .take()
        {
            unsubscribe();
        }
        self.network
            .lock()
            .expect("Network domain poisoned")
            .detach();
        self.dom.lock().expect("DOM domain poisoned").close();
        if let Some(scoped) = &self.scoped_dom {
            scoped.lock().expect("scoped DOM domain poisoned").close();
        }
        self.runtime
            .lock()
            .expect("Runtime domain poisoned")
            .close();
        self.debugger
            .lock()
            .expect("Debugger domain poisoned")
            .close();
        self.native_domains
            .lock()
            .expect("native domains poisoned")
            .close();
        self.realm_sessions.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn parses_cdp_requests_and_rejects_invalid_frames() {
        let request =
            parse_cdp_request(&json!({"id": 1, "method": "Runtime.enable"})).expect("valid");
        assert_eq!(request.id, 1);
        assert!(request.params.is_empty());
        assert!(parse_cdp_request(&json!({"id": -1, "method": "x"})).is_err());
        assert!(parse_cdp_request(&json!({"id": 1, "method": ""})).is_err());
        assert!(
            parse_cdp_request(&json!({"id": 9_007_199_254_740_992_u64, "method": "x"})).is_err()
        );
        assert!(parse_cdp_request(&json!({"id": 1, "method": "x", "params": null})).is_err());
    }

    #[test]
    fn renders_stable_errors() {
        assert_eq!(
            cdp_error(3, -32601, "missing"),
            json!({"id": 3, "error": {"code": -32601, "message": "missing"}})
        );
    }
}
