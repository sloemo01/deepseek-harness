//! Scoped MCP resource providers, shared resource tools, and model-safe result projection.
//!
//! Ported from `packages/mcp/mcp-resources/src/{index,tools,render}.ts`.

use async_trait::async_trait;
use dsh_fs_fs::units::u113a::tool_facade::{Tool, ToolContext, ToolError, ToolSchema};
use dsh_prelude::serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    sync::{
        Arc, Mutex, RwLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

/// System-prompt section metadata used when a composition mounts the resource prompt.
pub const SYSTEM_PROMPT_SECTION_NAME: &str = "mcp-resource-servers";
pub const SYSTEM_PROMPT_SECTION_INTERPOLATE: bool = false;
pub const SYSTEM_PROMPT_SECTION_RETIREMENT: &str =
    "The instructions for mcp-resource-servers no longer apply.";

/// Model content block needed by the resource renderer.
///
/// This migration unit only produces text blocks. The integration layer can replace this local
/// structural type with the canonical LLM content union without changing the serialized form.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text { text: String },
}

/// An opaque, identity-compared scope key.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ScopeKey(u64);

impl ScopeKey {
    /// Raw numeric identifier for diagnostics and tracing.
    pub fn id(self) -> u64 {
        self.0
    }
}

/// Parent links for scope keys, owned by one resource runtime.
#[derive(Clone, Debug)]
pub struct ScopeGraph {
    next_key: Arc<AtomicU64>,
    parents: Arc<RwLock<HashMap<ScopeKey, ScopeKey>>>,
}

/// Scope parent binding failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopeBindingError {
    AlreadyBound,
    Cycle,
}

/// Privileged handle that may re-link one bound key.
#[derive(Clone, Debug)]
pub struct ScopeParentBinding {
    graph: ScopeGraph,
    key: ScopeKey,
}

impl ScopeParentBinding {
    /// Re-link the bound key to a different parent with cycle checking.
    pub fn rebind(&self, next_parent: ScopeKey) -> Result<(), ScopeBindingError> {
        self.graph.link_scope_parent(self.key, next_parent)
    }

    /// The bound child scope key.
    pub fn key(&self) -> ScopeKey {
        self.key
    }
}

impl Default for ScopeGraph {
    fn default() -> Self {
        Self::new()
    }
}

fn parent_chain_contains(
    parents: &HashMap<ScopeKey, ScopeKey>,
    key: ScopeKey,
    parent: ScopeKey,
) -> bool {
    let mut cursor = Some(parent);
    while let Some(current) = cursor {
        if current == key {
            return true;
        }
        cursor = parents.get(&current).copied();
    }
    false
}

impl ScopeGraph {
    pub fn new() -> Self {
        Self {
            next_key: Arc::new(AtomicU64::new(1)),
            parents: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Mint a fresh unique key owned by this graph.
    pub fn new_key(&self) -> ScopeKey {
        ScopeKey(self.next_key.fetch_add(1, Ordering::Relaxed))
    }

    fn link_scope_parent(&self, key: ScopeKey, parent: ScopeKey) -> Result<(), ScopeBindingError> {
        let mut parents = self.parents.write().expect("scope graph lock poisoned");
        if parent_chain_contains(&parents, key, parent) {
            return Err(ScopeBindingError::Cycle);
        }
        parents.insert(key, parent);
        Ok(())
    }

    /// Bind `parent` as `key`'s enclosing scope once.
    pub fn bind_scope_parent(
        &self,
        key: ScopeKey,
        parent: ScopeKey,
    ) -> Result<ScopeParentBinding, ScopeBindingError> {
        {
            let mut parents = self.parents.write().expect("scope graph lock poisoned");
            if parents.contains_key(&key) {
                return Err(ScopeBindingError::AlreadyBound);
            }
            if parent_chain_contains(&parents, key, parent) {
                return Err(ScopeBindingError::Cycle);
            }
            parents.insert(key, parent);
        }
        Ok(ScopeParentBinding {
            graph: self.clone(),
            key,
        })
    }

    /// Chain from a key to its root ancestor, nearest-first.
    pub fn scope_chain_of(&self, key: Option<ScopeKey>) -> Vec<ScopeKey> {
        let parents = self.parents.read().expect("scope graph lock poisoned");
        let mut chain = Vec::new();
        let mut cursor = key;
        while let Some(current) = cursor {
            chain.push(current);
            cursor = parents.get(&current).copied();
        }
        chain
    }
}

/// One supported resource operation, with server-owned cursors and URIs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum McpResourceRequest {
    List { cursor: Option<String> },
    ListTemplates { cursor: Option<String> },
    Read { uri: String },
}

impl McpResourceRequest {
    /// MCP protocol method carried by this operation.
    pub fn method(&self) -> &'static str {
        match self {
            Self::List { .. } => "resources/list",
            Self::ListTemplates { .. } => "resources/templates/list",
            Self::Read { .. } => "resources/read",
        }
    }

    /// Protocol parameters, omitting an absent cursor exactly as the TypeScript request object does.
    pub fn params(&self) -> Value {
        match self {
            Self::List { cursor } | Self::ListTemplates { cursor } => cursor
                .as_ref()
                .map_or_else(|| json!({}), |cursor| json!({"cursor": cursor})),
            Self::Read { uri } => json!({"uri": uri}),
        }
    }
}

/// One configured server's resource access, owned by its MCP connection plugin.
///
/// Implementations must settle concurrent requests independently; the shared tools are
/// concurrency-safe and do not serialize calls to one provider.
#[async_trait]
pub trait McpResourceProvider: Send + Sync {
    /// Run one operation against a live connection generation.
    async fn request(
        &self,
        request: McpResourceRequest,
        context: &ToolContext,
    ) -> Result<Value, ToolError>;
}

/// Caller-aware resource operation used by the shared tools.
///
/// This is the Rust trait form of the TypeScript `RequestResource` callback. Implementations
/// resolve `server` for the calling execution before dispatching the request.
#[async_trait]
pub trait RequestResource: Send + Sync {
    async fn request(
        &self,
        server: &str,
        request: McpResourceRequest,
        context: &ToolContext,
    ) -> Result<Value, ToolError>;
}

type Providers = BTreeMap<String, Arc<dyn McpResourceProvider>>;
type Layers = BTreeMap<Option<ScopeKey>, Providers>;

/// Duplicate registration failure with the source package's exact diagnostic text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourceRegistrationError {
    server: String,
}

impl ResourceRegistrationError {
    fn new(server: String) -> Self {
        Self { server }
    }

    /// Configured server name that was already present in the exact scope.
    pub fn server(&self) -> &str {
        &self.server
    }
}

impl fmt::Display for ResourceRegistrationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "MCP resource server \"{}\" is already registered in this scope",
            self.server
        )
    }
}

impl std::error::Error for ResourceRegistrationError {}

/// Scoped resource access plus the three tools shared by configured MCP servers.
///
/// The runtime owns one scope graph. Global providers use `None`; scoped providers use the
/// owning scope key and are visible to that key's descendants according to the graph.
#[derive(Clone)]
pub struct McpResourceRuntime {
    graph: ScopeGraph,
    layers: Arc<Mutex<Layers>>,
}

impl Default for McpResourceRuntime {
    fn default() -> Self {
        Self::with_scope_graph(ScopeGraph::new())
    }
}

/// RAII handle for one exact provider registration.
///
/// Dropping the handle withdraws only that registration. Re-registering the same name after
/// disposal is permitted.
#[derive(Debug)]
pub struct Registration {
    layers: Weak<Mutex<Layers>>,
    scope: Option<ScopeKey>,
    server: String,
}

impl Registration {
    /// Withdraw this registration now. The method consumes the RAII handle explicitly.
    pub fn dispose(self) {}
}

impl Drop for Registration {
    fn drop(&mut self) {
        let Some(layers) = self.layers.upgrade() else {
            return;
        };
        let mut layers = layers.lock().expect("MCP resource registry lock poisoned");
        if let Some(layer) = layers.get_mut(&self.scope) {
            layer.remove(&self.server);
            if layer.is_empty() {
                layers.remove(&self.scope);
            }
        }
    }
}

impl McpResourceRuntime {
    /// Create a runtime over an existing scope graph so provider visibility follows the same
    /// parent links as the rest of the composition.
    pub fn with_scope_graph(graph: ScopeGraph) -> Self {
        Self {
            graph,
            layers: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// The graph used for caller scope ancestry.
    pub fn scope_graph(&self) -> ScopeGraph {
        self.graph.clone()
    }

    /// Register one server in one exact scope.
    ///
    /// The caller supplies the scope that Cordis derives from the registering context. Duplicate
    /// detection is exact-scope only: a scoped server may shadow an inherited or global server.
    pub fn register(
        &self,
        scope: Option<ScopeKey>,
        server: impl Into<String>,
        provider: Arc<dyn McpResourceProvider>,
    ) -> Result<Registration, ResourceRegistrationError> {
        let server = server.into();
        let mut layers = self
            .layers
            .lock()
            .expect("MCP resource registry lock poisoned");
        let layer = layers.entry(scope).or_default();
        if layer.contains_key(&server) {
            return Err(ResourceRegistrationError::new(server));
        }
        layer.insert(server.clone(), provider);
        Ok(Registration {
            layers: Arc::downgrade(&self.layers),
            scope,
            server,
        })
    }

    /// Shared resource tools visible to a caller in `scope`, or none when no provider is visible.
    pub fn tools(&self, scope: Option<ScopeKey>) -> Vec<Arc<dyn Tool>> {
        self.resource_tools(scope)
            .into_iter()
            .map(|tool| tool as Arc<dyn Tool>)
            .collect()
    }

    /// Shared tools in their concrete form, including the concurrency-safety projection that the
    /// transitional tool facade does not expose as a trait method.
    pub fn resource_tools(&self, scope: Option<ScopeKey>) -> Vec<Arc<ResourceTool>> {
        if self.server_names(scope).is_empty() {
            return Vec::new();
        }
        shared_resource_tools(Arc::new(RuntimeRequester {
            runtime: self.clone(),
            scope,
        }))
    }

    /// Exact system-prompt text contributed for the caller-visible configured server names.
    pub fn prompt(&self, scope: Option<ScopeKey>) -> String {
        let names: Vec<String> = self.server_names(scope).into_iter().collect();
        if names.is_empty() {
            return String::new();
        }
        format!(
            "## MCP resource servers\n\nUse list_mcp_resources, list_mcp_resource_templates, or read_mcp_resource with one of these names as the server argument: {}.",
            serde_json::to_string(&names).expect("server names serialize as JSON")
        )
    }

    /// Sorted unique configured server names visible from `scope`.
    pub fn server_names(&self, scope: Option<ScopeKey>) -> BTreeSet<String> {
        self.merged_providers(scope).keys().cloned().collect()
    }

    /// Resolve the caller-visible provider for `server`, with the nearest scope winning.
    pub fn provider(
        &self,
        scope: Option<ScopeKey>,
        server: &str,
    ) -> Option<Arc<dyn McpResourceProvider>> {
        self.merged_providers(scope).get(server).cloned()
    }

    fn merged_providers(&self, scope: Option<ScopeKey>) -> Providers {
        let layers = self
            .layers
            .lock()
            .expect("MCP resource registry lock poisoned");
        let mut merged = Providers::new();
        if let Some(global) = layers.get(&None) {
            merged.extend(
                global
                    .iter()
                    .map(|(name, provider)| (name.clone(), provider.clone())),
            );
        }
        let mut chain = self.graph.scope_chain_of(scope);
        chain.reverse();
        for key in chain {
            if let Some(layer) = layers.get(&Some(key)) {
                merged.extend(
                    layer
                        .iter()
                        .map(|(name, provider)| (name.clone(), provider.clone())),
                );
            }
        }
        merged
    }
}

fn invalid_arguments(violations: Vec<String>) -> ToolError {
    ToolError::invalid_args(format!("invalid arguments: {}", violations.join("; ")))
}

struct RuntimeRequester {
    runtime: McpResourceRuntime,
    scope: Option<ScopeKey>,
}

#[async_trait]
impl RequestResource for RuntimeRequester {
    async fn request(
        &self,
        server: &str,
        request: McpResourceRequest,
        context: &ToolContext,
    ) -> Result<Value, ToolError> {
        let provider = self.runtime.provider(self.scope, server).ok_or_else(|| {
            invalid_arguments(vec![format!(
                "server: MCP resource server \"{server}\" is unavailable in this agent's scope"
            )])
        })?;
        provider.request(request, context).await
    }
}

#[derive(Clone, Copy)]
enum Operation {
    List,
    ListTemplates,
    Read,
}

fn shared_resource_tools(request: Arc<dyn RequestResource>) -> Vec<Arc<ResourceTool>> {
    [Operation::List, Operation::ListTemplates, Operation::Read]
        .into_iter()
        .map(|operation| {
            Arc::new(ResourceTool {
                request: request.clone(),
                operation,
            })
        })
        .collect()
}

/// One shared resource operation tool.
pub struct ResourceTool {
    request: Arc<dyn RequestResource>,
    operation: Operation,
}

impl ResourceTool {
    /// Resource operations are read-only and safe to run in parallel.
    pub fn is_concurrency_safe(&self, _args: &Value) -> bool {
        true
    }

    /// Render one successful result with the validated server argument from the tool call.
    pub fn render_output(&self, server: &str, value: &Value) -> Vec<ContentBlock> {
        render_resource_result(server, value)
    }
}

#[async_trait]
impl Tool for ResourceTool {
    fn schema(&self) -> ToolSchema {
        let server = json!({"type":"string","description":"Configured MCP server name."});
        let object_schema = |properties: Value, required: Vec<&str>| json!({"type":"object","properties":properties,"required":required});
        let list_properties = || {
            json!({
                "server":server,
                "cursor":{"type":"string","description":"Continuation cursor returned by this server."}
            })
        };
        let (name, description, input_schema) = match self.operation {
            Operation::List => (
                "list_mcp_resources",
                "List resources available from an MCP server.",
                object_schema(list_properties(), vec!["server"]),
            ),
            Operation::ListTemplates => (
                "list_mcp_resource_templates",
                "List parameterized resource URI templates from an MCP server.",
                object_schema(list_properties(), vec!["server"]),
            ),
            Operation::Read => (
                "read_mcp_resource",
                "Read an MCP resource by URI from the named server. Use a listed URI or an expanded resource template.",
                object_schema(
                    json!({
                        "server":server,
                        "uri":{"type":"string","description":"Resource URI to read."}
                    }),
                    vec!["server", "uri"],
                ),
            ),
        };
        ToolSchema {
            name: name.to_owned(),
            description: description.to_owned(),
            input_schema,
        }
    }

    fn output_schema(&self) -> Value {
        // The author-facing `{ type: "json" }` output spec compiles to an unconstrained JSON Schema.
        json!({})
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        context.check_cancelled()?;
        let Some(object) = input.as_object() else {
            return Err(invalid_arguments(vec![
                "\"arguments\" must be an object".to_owned(),
            ]));
        };
        let required: &[&str] = match self.operation {
            Operation::List | Operation::ListTemplates => &["server"],
            Operation::Read => &["server", "uri"],
        };
        let mut violations = Vec::new();
        for key in required {
            if !object.contains_key(*key) {
                violations.push(format!("missing required property \"{key}\""));
            }
        }
        let string_properties: &[&str] = match self.operation {
            Operation::List | Operation::ListTemplates => &["server", "cursor"],
            Operation::Read => &["server", "uri"],
        };
        for key in string_properties {
            if object.get(*key).is_some_and(|value| !value.is_string()) {
                violations.push(format!("\"{key}\" must be a string"));
            }
        }
        if !violations.is_empty() {
            return Err(invalid_arguments(violations));
        }

        let server = object
            .get("server")
            .and_then(Value::as_str)
            .expect("validated server argument")
            .to_owned();
        let cursor = object
            .get("cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let request = match self.operation {
            Operation::List => McpResourceRequest::List { cursor },
            Operation::ListTemplates => McpResourceRequest::ListTemplates { cursor },
            Operation::Read => McpResourceRequest::Read {
                uri: object
                    .get("uri")
                    .and_then(Value::as_str)
                    .expect("validated uri argument")
                    .to_owned(),
            },
        };
        self.request.request(&server, request, context).await
    }
}

/// Registration sink used to adapt the three shared tools to a composition's tool registry.
///
/// Registration handles must remove their tool when dropped, matching Cordis effect disposal.
pub trait ToolRegistrationSink {
    type Registration;
    type Error;

    fn register_tool(&mut self, tool: Arc<dyn Tool>) -> Result<Self::Registration, Self::Error>;
}

/// Collective RAII handle for the three shared resource tool registrations.
#[derive(Debug)]
pub struct ResourceToolsRegistration<R> {
    registrations: Vec<R>,
}

impl<R> ResourceToolsRegistration<R> {
    /// Remove all three tool registrations by dropping their handles.
    pub fn dispose(self) {}

    /// Registration handles in source registration order.
    pub fn registrations(&self) -> &[R] {
        &self.registrations
    }
}

impl<R> Drop for ResourceToolsRegistration<R> {
    fn drop(&mut self) {
        while let Some(registration) = self.registrations.pop() {
            drop(registration);
        }
    }
}

/// Register the three shared resource operations with caller-aware dispatch.
///
/// Registration order is `list_mcp_resources`, `list_mcp_resource_templates`, then
/// `read_mcp_resource`. If any registration fails, previously accepted handles drop before the
/// error returns, so a partial shared-tool set is never published.
pub fn register_resource_tools<R>(
    registry: &mut R,
    request: Arc<dyn RequestResource>,
) -> Result<ResourceToolsRegistration<R::Registration>, R::Error>
where
    R: ToolRegistrationSink,
{
    let mut registrations = Vec::new();
    for tool in shared_resource_tools(request) {
        match registry.register_tool(tool) {
            Ok(registration) => registrations.push(registration),
            Err(error) => {
                while let Some(registration) = registrations.pop() {
                    drop(registration);
                }
                return Err(error);
            }
        }
    }
    Ok(ResourceToolsRegistration { registrations })
}

/// Render resource JSON while retaining raw binary data only for programmatic callers.
///
/// The returned content is exactly one text block. Serialization is compact JSON, as produced by
/// `JSON.stringify`; every string-valued `blob` property is replaced by its base64 length measured
/// in UTF-16 code units, matching JavaScript string length semantics.
pub fn render_resource_result(server: &str, value: &Value) -> Vec<ContentBlock> {
    fn replace_blob_strings(key: &str, value: &mut Value) {
        match value {
            Value::String(blob) if key == "blob" => {
                let count = blob.encode_utf16().count();
                *blob = format!(
                    "[binary resource: {count} base64 characters; available to programmatic callers]"
                );
            }
            Value::Object(object) => {
                for (key, item) in object {
                    replace_blob_strings(key, item);
                }
            }
            Value::Array(items) => {
                for item in items {
                    replace_blob_strings("", item);
                }
            }
            _ => {}
        }
    }

    let mut display = value.clone();
    replace_blob_strings("", &mut display);
    let rendered = serde_json::to_string(&display).expect("JSON values serialize as JSON");
    vec![ContentBlock::Text {
        text: format!("MCP server: {server}\n{rendered}"),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;

    struct Provider(&'static str);

    #[async_trait]
    impl McpResourceProvider for Provider {
        async fn request(
            &self,
            request: McpResourceRequest,
            context: &ToolContext,
        ) -> Result<Value, ToolError> {
            context.check_cancelled()?;
            Ok(json!({
                "provider":self.0,
                "method":request.method(),
                "params":request.params(),
                "contents":[{"blob":"AAAA"}]
            }))
        }
    }

    fn context() -> ToolContext {
        ToolContext {
            cwd: Default::default(),
            cancellation: CancellationToken::new(),
        }
    }

    struct TestRequester;

    #[async_trait]
    impl RequestResource for TestRequester {
        async fn request(
            &self,
            server: &str,
            request: McpResourceRequest,
            _context: &ToolContext,
        ) -> Result<Value, ToolError> {
            Ok(json!({"server":server,"method":request.method(),"params":request.params()}))
        }
    }

    #[derive(Debug, Default)]
    struct RegistryState {
        tools: Vec<String>,
        removed: Vec<String>,
    }

    struct TestRegistry {
        state: Arc<Mutex<RegistryState>>,
        fail_at: Option<String>,
    }

    #[derive(Debug)]
    struct TestToolRegistration {
        state: Weak<Mutex<RegistryState>>,
        name: String,
    }

    impl Drop for TestToolRegistration {
        fn drop(&mut self) {
            let Some(state) = self.state.upgrade() else {
                return;
            };
            let mut state = state.lock().unwrap();
            if let Some(index) = state.tools.iter().position(|name| name == &self.name) {
                state.tools.remove(index);
                state.removed.push(self.name.clone());
            }
        }
    }

    impl ToolRegistrationSink for TestRegistry {
        type Registration = TestToolRegistration;
        type Error = String;

        fn register_tool(&mut self, tool: Arc<dyn Tool>) -> Result<TestToolRegistration, String> {
            let name = tool.schema().name;
            if self.fail_at.as_deref() == Some(&name) {
                return Err("already registered".to_owned());
            }
            let mut state = self.state.lock().unwrap();
            if state.tools.contains(&name) {
                return Err("already registered".to_owned());
            }
            state.tools.push(name.clone());
            Ok(TestToolRegistration {
                state: Arc::downgrade(&self.state),
                name,
            })
        }
    }

    #[tokio::test]
    async fn register_resource_tools_registers_in_order_and_rolls_back_partial_failures() {
        let mut registry = TestRegistry {
            state: Arc::new(Mutex::new(RegistryState::default())),
            fail_at: None,
        };
        let state = registry.state.clone();
        let registration = register_resource_tools(&mut registry, Arc::new(TestRequester)).unwrap();
        assert_eq!(registration.registrations().len(), 3);
        assert_eq!(
            state.lock().unwrap().tools,
            vec![
                "list_mcp_resources",
                "list_mcp_resource_templates",
                "read_mcp_resource"
            ]
        );
        registration.dispose();
        let state_after_disposal = state.lock().unwrap();
        assert!(state_after_disposal.tools.is_empty());
        assert_eq!(
            state_after_disposal.removed,
            vec![
                "read_mcp_resource",
                "list_mcp_resource_templates",
                "list_mcp_resources"
            ]
        );
        drop(state_after_disposal);

        let mut failing = TestRegistry {
            state: Arc::new(Mutex::new(RegistryState::default())),
            fail_at: Some("list_mcp_resource_templates".to_owned()),
        };
        let failing_state = failing.state.clone();
        assert_eq!(
            register_resource_tools(&mut failing, Arc::new(TestRequester)).unwrap_err(),
            "already registered"
        );
        let state = failing_state.lock().unwrap();
        assert!(state.tools.is_empty());
        assert_eq!(state.removed, vec!["list_mcp_resources"]);
    }

    #[tokio::test]
    async fn scoped_providers_shadow_inherited_entries_and_dispose_exactly() {
        let runtime = McpResourceRuntime::default();
        let graph = runtime.scope_graph();
        let owner = graph.new_key();
        let child = graph.new_key();
        let sibling = graph.new_key();
        graph.bind_scope_parent(child, owner).unwrap();
        let context = context();

        assert!(runtime.tools(None).is_empty());
        let global = runtime
            .register(None, "docs", Arc::new(Provider("global")))
            .unwrap();
        let local = runtime
            .register(Some(owner), "docs", Arc::new(Provider("local")))
            .unwrap();
        let private = runtime
            .register(Some(owner), "private", Arc::new(Provider("private")))
            .unwrap();

        assert_eq!(
            runtime
                .server_names(Some(child))
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["docs".to_owned(), "private".to_owned()]
        );
        assert_eq!(
            runtime
                .server_names(Some(sibling))
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["docs".to_owned()]
        );
        assert!(
            runtime
                .prompt(Some(child))
                .ends_with("[\"docs\",\"private\"].")
        );

        let tools = runtime.tools(Some(child));
        assert_eq!(tools.len(), 3);
        let result = tools[2]
            .execute(json!({"server":"docs","uri":"resource://guide"}), &context)
            .await
            .unwrap();
        assert_eq!(result["provider"], "local");
        assert_eq!(result["params"], json!({"uri":"resource://guide"}));

        drop(local);
        let result = tools[0]
            .execute(json!({"server":"docs","cursor":"next"}), &context)
            .await
            .unwrap();
        assert_eq!(result["provider"], "global");
        assert_eq!(result["params"], json!({"cursor":"next"}));

        drop(private);
        assert_eq!(
            runtime
                .server_names(Some(child))
                .into_iter()
                .collect::<Vec<_>>(),
            vec!["docs".to_owned()]
        );
        drop(global);
        assert!(runtime.tools(Some(child)).is_empty());
        assert_eq!(
            tools[1]
                .execute(json!({"server":"docs"}), &context)
                .await
                .unwrap_err()
                .code,
            "INVALID_ARGS"
        );
    }

    #[test]
    fn scope_rebinding_updates_caller_visible_providers() {
        let runtime = McpResourceRuntime::default();
        let graph = runtime.scope_graph();
        let first_parent = graph.new_key();
        let second_parent = graph.new_key();
        let child = graph.new_key();
        let _provider = runtime
            .register(Some(first_parent), "private", Arc::new(Provider("private")))
            .unwrap();
        let binding = graph.bind_scope_parent(child, first_parent).unwrap();
        assert!(runtime.server_names(Some(child)).contains("private"));
        binding.rebind(second_parent).unwrap();
        assert!(!runtime.server_names(Some(child)).contains("private"));
        binding.rebind(first_parent).unwrap();
        assert!(runtime.server_names(Some(child)).contains("private"));
        assert_eq!(
            graph.bind_scope_parent(child, first_parent).unwrap_err(),
            ScopeBindingError::AlreadyBound
        );
        assert_eq!(binding.rebind(child).unwrap_err(), ScopeBindingError::Cycle);
    }

    #[test]
    fn duplicate_detection_is_exact_scope_and_registration_is_reusable_after_disposal() {
        let runtime = McpResourceRuntime::default();
        let owner = runtime.scope_graph().new_key();
        let first = runtime
            .register(Some(owner), "docs", Arc::new(Provider("one")))
            .unwrap();
        let error = runtime
            .register(Some(owner), "docs", Arc::new(Provider("two")))
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "MCP resource server \"docs\" is already registered in this scope"
        );
        assert!(
            runtime
                .register(None, "docs", Arc::new(Provider("global")))
                .is_ok()
        );
        first.dispose();
        assert!(
            runtime
                .register(Some(owner), "docs", Arc::new(Provider("replacement")))
                .is_ok()
        );
    }

    #[tokio::test]
    async fn schemas_and_operation_routing_match_the_type_script_contract() {
        let runtime = McpResourceRuntime::default();
        let _registration = runtime
            .register(None, "docs", Arc::new(Provider("provider")))
            .unwrap();
        let tools = runtime.resource_tools(None);
        assert_eq!(tools.len(), 3);
        assert!(
            tools
                .iter()
                .all(|tool| tool.is_concurrency_safe(&json!({})))
        );
        assert!(tools.iter().all(|tool| tool.output_schema() == json!({})));

        let list_schema = json!({
            "type":"object",
            "properties":{
                "server":{"type":"string","description":"Configured MCP server name."},
                "cursor":{"type":"string","description":"Continuation cursor returned by this server."}
            },
            "required":["server"]
        });
        assert_eq!(tools[0].schema().input_schema, list_schema);
        assert_eq!(tools[1].schema().input_schema, list_schema);
        assert_eq!(
            tools[2].schema().input_schema,
            json!({
                "type":"object",
                "properties":{
                    "server":{"type":"string","description":"Configured MCP server name."},
                    "uri":{"type":"string","description":"Resource URI to read."}
                },
                "required":["server","uri"]
            })
        );

        let context = context();
        let listed = tools[0]
            .execute(
                json!({"server":"docs","cursor":"page-2","extra":{"accepted":true}}),
                &context,
            )
            .await
            .unwrap();
        assert_eq!(listed["method"], "resources/list");
        assert_eq!(listed["params"], json!({"cursor":"page-2"}));
        let templates = tools[1]
            .execute(json!({"server":"docs"}), &context)
            .await
            .unwrap();
        assert_eq!(templates["method"], "resources/templates/list");
        assert_eq!(templates["params"], json!({}));
        let read = tools[2]
            .execute(json!({"server":"docs","uri":"docs://guide"}), &context)
            .await
            .unwrap();
        assert_eq!(read["method"], "resources/read");
        assert_eq!(read["params"], json!({"uri":"docs://guide"}));

        let missing_parameters = tools[2].execute(json!({}), &context).await.unwrap_err();
        assert_eq!(
            missing_parameters.message,
            "invalid arguments: missing required property \"server\"; missing required property \"uri\""
        );
        let wrong_types = tools[0]
            .execute(json!({"server":1,"cursor":null}), &context)
            .await
            .unwrap_err();
        assert_eq!(
            wrong_types.message,
            "invalid arguments: \"server\" must be a string; \"cursor\" must be a string"
        );
        let non_object = tools[0].execute(json!([]), &context).await.unwrap_err();
        assert_eq!(
            non_object.message,
            "invalid arguments: \"arguments\" must be an object"
        );

        let missing = tools[2]
            .execute(json!({"server":"missing","uri":"docs://guide"}), &context)
            .await
            .unwrap_err();
        assert_eq!(missing.name, "ToolArgsError");
        assert_eq!(missing.code, "INVALID_ARGS");
        assert_eq!(
            missing.message,
            "invalid arguments: server: MCP resource server \"missing\" is unavailable in this agent's scope"
        );
    }

    #[test]
    fn render_projects_text_and_replaces_binary_blobs_using_utf16_length() {
        let value = json!({"contents":[
            {"uri":"docs://text","mimeType":"text/plain","text":"Read this guide."},
            {"uri":"docs://binary","mimeType":"application/octet-stream","blob":"AQIDBA=="},
            {"uri":"docs://unicode","mimeType":"application/octet-stream","blob":"🚀"}
        ]});
        let blocks = render_resource_result("docs", &value);
        let expected = "MCP server: docs\n{\"contents\":[{\"uri\":\"docs://text\",\"mimeType\":\"text/plain\",\"text\":\"Read this guide.\"},{\"uri\":\"docs://binary\",\"mimeType\":\"application/octet-stream\",\"blob\":\"[binary resource: 8 base64 characters; available to programmatic callers]\"},{\"uri\":\"docs://unicode\",\"mimeType\":\"application/octet-stream\",\"blob\":\"[binary resource: 2 base64 characters; available to programmatic callers]\"}]}";
        assert_eq!(
            blocks,
            vec![ContentBlock::Text {
                text: expected.to_owned()
            }]
        );
        let serialized = serde_json::to_string(&blocks).unwrap();
        assert_eq!(
            serialized,
            serde_json::to_string(&json!([{ "type":"text", "text":expected }])).unwrap()
        );
        assert!(!serialized.contains("AQIDBA=="));
        assert_eq!(value["contents"][1]["blob"], "AQIDBA==");
    }
}
