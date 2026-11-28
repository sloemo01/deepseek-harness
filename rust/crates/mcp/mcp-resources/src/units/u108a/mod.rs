use async_trait::async_trait;
use dsh_fs_fs::units::u113a::tool_facade::{Tool, ToolContext, ToolError, ToolSchema};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Weak},
};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ScopeId(pub String);

pub enum ResourceRequest<'a> {
    List { cursor: Option<&'a str> },
    ListTemplates { cursor: Option<&'a str> },
    Read { uri: &'a str },
}

impl ResourceRequest<'_> {
    pub fn method(&self) -> &'static str {
        match self {
            Self::List { .. } => "resources/list",
            Self::ListTemplates { .. } => "resources/templates/list",
            Self::Read { .. } => "resources/read",
        }
    }

    pub fn params(&self) -> Value {
        match self {
            Self::List { cursor } | Self::ListTemplates { cursor } => {
                cursor.map_or_else(|| json!({}), |cursor| json!({"cursor":cursor}))
            }
            Self::Read { uri } => json!({"uri":uri}),
        }
    }
}

#[async_trait]
pub trait ResourceProvider: Send + Sync {
    async fn request(
        &self,
        request: ResourceRequest<'_>,
        context: &ToolContext,
    ) -> Result<Value, ToolError>;
}

type Providers = BTreeMap<String, Arc<dyn ResourceProvider>>;
type Layers = BTreeMap<Option<ScopeId>, Providers>;

#[derive(Clone, Default)]
pub struct ResourceRuntime(Arc<Mutex<Layers>>);

pub struct Registration {
    layers: Weak<Mutex<Layers>>,
    scope: Option<ScopeId>,
    name: String,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let Some(layers) = self.layers.upgrade() else {
            return;
        };
        let mut layers = layers.lock().expect("MCP resource registry");
        if let Some(layer) = layers.get_mut(&self.scope) {
            layer.remove(&self.name);
            if layer.is_empty() {
                layers.remove(&self.scope);
            }
        }
    }
}

impl ResourceRuntime {
    pub fn register(
        &self,
        scope: Option<ScopeId>,
        name: String,
        provider: Arc<dyn ResourceProvider>,
    ) -> Result<Registration, ToolError> {
        let mut layers = self.0.lock().expect("MCP resource registry");
        let layer = layers.entry(scope.clone()).or_default();
        if layer.contains_key(&name) {
            return Err(ToolError::new(
                "McpLocalError",
                "MCP_TOOL_REGISTRATION_FAILED",
                format!("MCP resource server \"{name}\" is already registered in this scope"),
            ));
        }
        layer.insert(name.clone(), provider);
        Ok(Registration {
            layers: Arc::downgrade(&self.0),
            scope,
            name,
        })
    }

    pub fn tools(&self, scope: Option<&ScopeId>) -> Vec<Arc<dyn Tool>> {
        if self.server_names(scope).is_empty() {
            return Vec::new();
        }
        [Operation::List, Operation::ListTemplates, Operation::Read]
            .into_iter()
            .map(|operation| {
                Arc::new(ResourceTool {
                    runtime: self.clone(),
                    scope: scope.cloned(),
                    operation,
                }) as Arc<dyn Tool>
            })
            .collect()
    }

    pub fn prompt(&self, scope: Option<&ScopeId>) -> String {
        let names = self.server_names(scope);
        if names.is_empty() {
            return String::new();
        }
        format!(
            "## MCP resource servers\n\nUse list_mcp_resources, list_mcp_resource_templates, or read_mcp_resource with one of these names as the server argument: {}.",
            json!(names)
        )
    }

    fn server_names(&self, scope: Option<&ScopeId>) -> BTreeSet<String> {
        let layers = self.0.lock().expect("MCP resource registry");
        layers
            .get(&None)
            .into_iter()
            .chain(scope.and_then(|scope| layers.get(&Some(scope.clone()))))
            .flat_map(|providers| providers.keys().cloned())
            .collect()
    }

    fn provider(&self, scope: Option<&ScopeId>, name: &str) -> Option<Arc<dyn ResourceProvider>> {
        let layers = self.0.lock().expect("MCP resource registry");
        scope
            .and_then(|scope| {
                layers
                    .get(&Some(scope.clone()))
                    .and_then(|layer| layer.get(name))
            })
            .or_else(|| layers.get(&None).and_then(|layer| layer.get(name)))
            .cloned()
    }
}

enum Operation {
    List,
    ListTemplates,
    Read,
}

struct ResourceTool {
    runtime: ResourceRuntime,
    scope: Option<ScopeId>,
    operation: Operation,
}

#[async_trait]
impl Tool for ResourceTool {
    fn schema(&self) -> ToolSchema {
        let server = json!({"type":"string","description":"Configured MCP server name."});
        let schema = |properties: Value, required: Vec<&str>| {
            json!({
                "type":"object", "properties":properties, "required":required, "additionalProperties":false
            })
        };
        let list = || {
            schema(
                json!({"server":server,"cursor":{"type":"string","description":"Continuation cursor returned by this server."}}),
                vec!["server"],
            )
        };
        let (name, description, input_schema) = match self.operation {
            Operation::List => (
                "list_mcp_resources",
                "List resources available from an MCP server.",
                list(),
            ),
            Operation::ListTemplates => (
                "list_mcp_resource_templates",
                "List parameterized resource URI templates from an MCP server.",
                list(),
            ),
            Operation::Read => (
                "read_mcp_resource",
                "Read an MCP resource by URI from the named server. Use a listed URI or an expanded resource template.",
                schema(
                    json!({"server":server,"uri":{"type":"string","description":"Resource URI to read."}}),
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
        json!({})
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        context.check_cancelled()?;
        let required = |key: &str| {
            input
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::invalid_args(format!("{key} must be a string")))
        };
        let name = required("server")?;
        let cursor = || input.get("cursor").map(|_| required("cursor")).transpose();
        let request = match self.operation {
            Operation::List => ResourceRequest::List { cursor: cursor()? },
            Operation::ListTemplates => ResourceRequest::ListTemplates { cursor: cursor()? },
            Operation::Read => ResourceRequest::Read {
                uri: required("uri")?,
            },
        };
        let provider = self
            .runtime
            .provider(self.scope.as_ref(), name)
            .ok_or_else(|| {
                ToolError::invalid_args(format!(
                    "server: MCP resource server \"{name}\" is unavailable in this agent's scope"
                ))
            })?;
        provider.request(request, context).await
    }
}

pub fn render_resource_result(server: &str, value: &Value) -> String {
    fn replace(key: &str, value: &mut Value) {
        match value {
            Value::String(blob) if key == "blob" => {
                let count = blob.encode_utf16().count();
                *blob = format!(
                    "[binary resource: {count} base64 characters; available to programmatic callers]"
                );
            }
            Value::Object(object) => {
                for (key, item) in object {
                    replace(key, item);
                }
            }
            Value::Array(items) => {
                for item in items {
                    replace("", item);
                }
            }
            _ => {}
        }
    }
    let mut display = value.clone();
    replace("", &mut display);
    format!("MCP server: {server}\n{display}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_fs_fs::units::u113a::tool_facade::CancellationToken;

    struct Provider(&'static str);
    #[async_trait]
    impl ResourceProvider for Provider {
        async fn request(
            &self,
            request: ResourceRequest<'_>,
            context: &ToolContext,
        ) -> Result<Value, ToolError> {
            context.check_cancelled()?;
            Ok(
                json!({"provider":self.0,"method":request.method(),"params":request.params(),"contents":[{"blob":"AAAA"}]}),
            )
        }
    }

    #[tokio::test]
    async fn resolves_only_caller_visible_servers_and_disposes_exact_registration() {
        let runtime = ResourceRuntime::default();
        let scope = ScopeId("one".into());
        let context = ToolContext {
            cwd: Default::default(),
            cancellation: CancellationToken::new(),
        };
        assert!(runtime.tools(None).is_empty());
        let global = runtime
            .register(None, "docs".into(), Arc::new(Provider("global")))
            .unwrap();
        let local = runtime
            .register(
                Some(scope.clone()),
                "docs".into(),
                Arc::new(Provider("local")),
            )
            .unwrap();
        let tools = runtime.tools(Some(&scope));
        assert_eq!(tools.len(), 3);
        assert!(runtime.prompt(Some(&scope)).ends_with("[\"docs\"]."));
        let result = tools[2]
            .execute(json!({"server":"docs","uri":"resource://guide"}), &context)
            .await
            .unwrap();
        assert_eq!(result["params"], json!({"uri":"resource://guide"}));
        assert_eq!(result["provider"], "local");
        assert!(
            render_resource_result("docs", &result).contains(
                "[binary resource: 4 base64 characters; available to programmatic callers]"
            )
        );
        assert_eq!(result["contents"][0]["blob"], "AAAA");
        drop(local);
        let result = tools[0]
            .execute(json!({"server":"docs","cursor":"next"}), &context)
            .await
            .unwrap();
        assert_eq!(result["provider"], "global");
        assert_eq!(result["params"], json!({"cursor":"next"}));
        drop(global);
        assert!(runtime.tools(Some(&scope)).is_empty());
        assert_eq!(
            tools[1]
                .execute(json!({"server":"docs"}), &context)
                .await
                .unwrap_err()
                .code,
            "INVALID_ARGS"
        );
    }
}
