use super::client::{CancellationToken, McpError, ToolClient, ToolDefinition};
use super::tool::{McpTool, public_tool_name};
use async_trait::async_trait;
use dsh_fs_fs::units::u113a::tool_facade::{
    Tool, ToolContext, ToolError, ToolSchema, canonical_tool_schema,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};
use tokio::task::JoinHandle;

const LOADER: &str = "load_tools";
type Tools = BTreeMap<String, Arc<McpTool>>;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct AgentId(pub String);

#[derive(Clone, Copy)]
pub enum ToolLoading {
    Eager,
    OnDemand {
        catalog_description_max_length: usize,
    },
}

struct Server {
    client: Arc<dyn ToolClient>,
    loading: ToolLoading,
    offered: Tools,
    loaded: BTreeMap<AgentId, BTreeSet<String>>,
    watcher: Option<JoinHandle<()>>,
    generation: Arc<()>,
    published: bool,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(task) = self.watcher.take() {
            task.abort();
        }
    }
}

#[derive(Default)]
struct State {
    servers: BTreeMap<String, Server>,
    reserved: BTreeSet<String>,
}

#[derive(Clone, Default)]
pub struct Manager {
    state: Arc<Mutex<State>>,
    lifecycle: Arc<tokio::sync::Mutex<()>>,
}

impl Manager {
    pub fn with_reserved_names(names: impl IntoIterator<Item = String>) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                reserved: names.into_iter().collect(),
                ..State::default()
            })),
            ..Self::default()
        }
    }

    pub async fn mount(
        &self,
        server: String,
        client: Arc<dyn ToolClient>,
        loading: ToolLoading,
        token: &CancellationToken,
    ) -> Result<(), McpError> {
        let _guard = self.lifecycle.lock().await;
        let mut changes = client.tool_changes();
        let offered = build_tools(&server, &client, loading, client.list_tools(token).await?)?;
        if token.is_cancelled() {
            return Err(McpError::new("ABORTED", "tool call aborted"));
        }
        let (previous, result) = {
            let mut state = self.state.lock().expect("MCP manager registry");
            let mut previous = state.servers.remove(&server);
            if let Some(watcher) = previous.as_ref().and_then(|entry| entry.watcher.as_ref()) {
                watcher.abort();
            }
            let result = check_names(&state, &server, loading, &offered);
            if result.is_ok() {
                let mut loaded = previous
                    .as_mut()
                    .map(|entry| std::mem::take(&mut entry.loaded))
                    .unwrap_or_default();
                retain_offered(&mut loaded, &offered);
                let manager = Arc::downgrade(&self.state);
                let watcher_server = server.clone();
                let watcher_client = client.clone();
                let generation = Arc::new(());
                let watcher_generation = generation.clone();
                let watcher = tokio::spawn(async move {
                    let token = CancellationToken::new();
                    loop {
                        tokio::select! {
                            () = watcher_client.closed() => break,
                            change = changes.changed() => if change.is_err() { break; },
                        }
                        let Ok(list) = watcher_client.list_tools(&token).await else {
                            continue;
                        };
                        let Ok(offered) =
                            build_tools(&watcher_server, &watcher_client, loading, list)
                        else {
                            continue;
                        };
                        let Some(manager) = manager.upgrade() else {
                            break;
                        };
                        let mut state = manager.lock().expect("MCP manager registry");
                        let result = check_names(&state, &watcher_server, loading, &offered);
                        let Some(entry) = state.servers.get_mut(&watcher_server) else {
                            break;
                        };
                        if !Arc::ptr_eq(&entry.generation, &watcher_generation) {
                            return;
                        }
                        if result.is_err() {
                            entry.published = false;
                            drop(state);
                            break;
                        }
                        retain_offered(&mut entry.loaded, &offered);
                        entry.offered = offered;
                    }
                    let current = if let Some(manager) = manager.upgrade() {
                        let mut state = manager.lock().expect("MCP manager registry");
                        if let Some(entry) = state.servers.get_mut(&watcher_server)
                            && Arc::ptr_eq(&entry.generation, &watcher_generation)
                        {
                            entry.published = false;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if current {
                        let _ = watcher_client.close().await;
                    }
                });
                state.servers.insert(
                    server,
                    Server {
                        client: client.clone(),
                        loading,
                        offered,
                        loaded,
                        watcher: Some(watcher),
                        generation,
                        published: true,
                    },
                );
            }
            (previous, result)
        };
        if let Some(previous) = previous
            && !Arc::ptr_eq(&previous.client, &client)
        {
            stop_server(previous).await?;
        }
        if result.is_err() {
            let _ = client.close().await;
        }
        result
    }

    pub async fn unmount(&self, server: &str) -> Result<(), McpError> {
        let _guard = self.lifecycle.lock().await;
        let previous = self
            .state
            .lock()
            .expect("MCP manager registry")
            .servers
            .remove(server);
        if let Some(previous) = previous {
            stop_server(previous).await?;
        }
        Ok(())
    }

    pub fn tools(&self, agent: Option<&AgentId>) -> Vec<Arc<dyn Tool>> {
        let state = self.state.lock().expect("MCP manager registry");
        let mut tools: Vec<Arc<dyn Tool>> = Vec::new();
        for (name, entry) in &state.servers {
            if !entry.published || entry.client.is_closed() {
                continue;
            }
            match entry.loading {
                ToolLoading::Eager => tools.extend(
                    entry
                        .offered
                        .values()
                        .cloned()
                        .map(|tool| tool as Arc<dyn Tool>),
                ),
                ToolLoading::OnDemand { .. } => {
                    tools.push(Arc::new(Loader {
                        manager: Arc::downgrade(&self.state),
                        server: name.clone(),
                        agent: agent.cloned(),
                    }));
                    if let Some(names) = agent.and_then(|agent| entry.loaded.get(agent)) {
                        tools.extend(
                            names
                                .iter()
                                .filter_map(|name| entry.offered.get(name))
                                .cloned()
                                .map(|tool| tool as Arc<dyn Tool>),
                        );
                    }
                }
            }
        }
        tools
    }

    pub fn release_agent(&self, agent: &AgentId) {
        for entry in self
            .state
            .lock()
            .expect("MCP manager registry")
            .servers
            .values_mut()
        {
            entry.loaded.remove(agent);
        }
    }

    pub fn catalog(&self, server: &str) -> String {
        let state = self.state.lock().expect("MCP manager registry");
        let Some(entry) = state.servers.get(server).filter(|entry| {
            entry.published && !entry.client.is_closed() && !entry.offered.is_empty()
        }) else {
            return String::new();
        };
        let ToolLoading::OnDemand {
            catalog_description_max_length: limit,
        } = entry.loading
        else {
            return String::new();
        };
        let loader = public_tool_name(server, LOADER);
        let lines = entry
            .offered
            .iter()
            .map(|(name, tool)| {
                let description = tool.schema().description;
                let line = description
                    .trim()
                    .split('\n')
                    .next()
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if line.is_empty() {
                    return format!("- {name}");
                }
                if line.encode_utf16().count() <= limit {
                    return format!("- {name}: {line}");
                }
                let mut remaining = limit.saturating_sub(3);
                let shortened: String = line
                    .chars()
                    .take_while(|char| {
                        char.len_utf16() <= remaining && {
                            remaining -= char.len_utf16();
                            true
                        }
                    })
                    .collect();
                format!("- {name}: {shortened}...")
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "### On-demand tools from MCP server {server}\n\nThese tools are not in your tool list. Before calling one, load it with {loader}.\n\n{lines}"
        )
    }
}

async fn stop_server(mut server: Server) -> Result<(), McpError> {
    if let Some(task) = server.watcher.take() {
        task.abort();
        let _ = task.await;
    }
    server.client.close().await
}

fn retain_offered(loaded: &mut BTreeMap<AgentId, BTreeSet<String>>, offered: &Tools) {
    for names in loaded.values_mut() {
        names.retain(|name| offered.contains_key(name));
    }
}

fn build_tools(
    server: &str,
    client: &Arc<dyn ToolClient>,
    loading: ToolLoading,
    list: Vec<ToolDefinition>,
) -> Result<Tools, McpError> {
    let loader = public_tool_name(server, LOADER);
    let mut offered = BTreeMap::new();
    let mut public = BTreeSet::new();
    for definition in list {
        let name = public_tool_name(server, &definition.name);
        if matches!(loading, ToolLoading::OnDemand { .. }) && name == loader {
            continue;
        }
        if !public.insert(name.clone()) {
            return Err(registration(format!(
                "mcp-client({server}): server listed tool \"{}\" more than once — invalid tool list",
                definition.name
            )));
        }
        offered.insert(
            definition.name.clone(),
            Arc::new(McpTool::new(name, definition, client.clone())),
        );
    }
    Ok(offered)
}

fn check_names(
    state: &State,
    server: &str,
    loading: ToolLoading,
    offered: &Tools,
) -> Result<(), McpError> {
    let names = match loading {
        ToolLoading::Eager => offered
            .values()
            .map(|tool| tool.schema().name)
            .collect::<Vec<_>>(),
        ToolLoading::OnDemand { .. } => vec![public_tool_name(server, LOADER)],
    };
    for name in names {
        let taken = state.reserved.contains(&name)
            || state.servers.iter().any(|(other, entry)| {
                other != server
                    && entry.published
                    && match entry.loading {
                        ToolLoading::Eager => entry
                            .offered
                            .values()
                            .any(|tool| tool.schema().name == name),
                        ToolLoading::OnDemand { .. } => public_tool_name(other, LOADER) == name,
                    }
            });
        if taken {
            return Err(registration(format!(
                "mcp-client({server}): tool registration failed, no tools registered: {name} is already registered"
            )));
        }
    }
    Ok(())
}

fn registration(message: impl Into<String>) -> McpError {
    McpError::new("MCP_TOOL_REGISTRATION_FAILED", message)
}

struct Loader {
    manager: Weak<Mutex<State>>,
    server: String,
    agent: Option<AgentId>,
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use dsh_mcp_mcp_client::units::u106a::{Client, ClientOptions, StdioSpec};
    use std::path::PathBuf;

    #[tokio::test]
    async fn mounts_only_the_loader_until_the_agent_loads_tools() {
        let fixture = r#"IFS= read -r hello
printf '%s\n' '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}}'
IFS= read -r initialized
IFS= read -r list
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"read","description":"Read   files","inputSchema":{"type":"object"}},{"name":"load_tools","inputSchema":{"type":"object"}}]}}'
while IFS= read -r request; do
  printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"hello"}]}}'
done"#;
        let cancellation = CancellationToken::new();
        let client = Client::spawn(
            StdioSpec {
                command: "/bin/sh".into(),
                args: vec!["-c".into(), fixture.into()],
                cwd: std::env::current_dir().unwrap(),
                env: BTreeMap::new(),
            },
            ClientOptions {
                request_timeout: std::time::Duration::from_secs(5),
                ..ClientOptions::default()
            },
            &cancellation,
        )
        .await
        .unwrap();
        let manager = Manager::default();
        let agent = AgentId("one".into());
        let other = AgentId("two".into());
        let context = ToolContext {
            cwd: PathBuf::new(),
            cancellation,
        };
        assert!(manager.tools(Some(&agent)).is_empty());
        manager
            .mount(
                "fixture".into(),
                Arc::new(client),
                ToolLoading::OnDemand {
                    catalog_description_max_length: 160,
                },
                &context.cancellation,
            )
            .await
            .unwrap();
        let tools = manager.tools(Some(&agent));
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].schema().name, "mcp__fixture__load_tools");
        assert!(manager.catalog("fixture").ends_with("- read: Read files"));
        assert_eq!(
            tools[0]
                .execute(json!({"tools":["read","unknown"]}), &context)
                .await
                .unwrap_err()
                .code,
            "INVALID_ARGS"
        );
        assert_eq!(manager.tools(Some(&agent)).len(), 1);
        assert_eq!(
            tools[0]
                .execute(json!({"tools":["read","read"]}), &context)
                .await
                .unwrap(),
            "Loaded: mcp__fixture__read."
        );
        assert_eq!(
            tools[0]
                .execute(json!({"tools":["read"]}), &context)
                .await
                .unwrap(),
            "Already loaded: mcp__fixture__read."
        );
        assert_eq!(manager.tools(Some(&other)).len(), 1);
        let tools = manager.tools(Some(&agent));
        assert_eq!(
            tools[1].execute(json!({}), &context).await.unwrap(),
            json!({"content":[{"type":"text","text":"hello"}]})
        );
        manager.release_agent(&agent);
        assert_eq!(manager.tools(Some(&agent)).len(), 1);
        manager.unmount("fixture").await.unwrap();
        assert!(manager.tools(None).is_empty());
        assert!(manager.catalog("fixture").is_empty());
    }
}

#[async_trait]
impl Tool for Loader {
    fn schema(&self) -> ToolSchema {
        let server = &self.server;
        canonical_tool_schema(
            public_tool_name(server, LOADER),
            format!(
                "Add tools from MCP server {server} to your tool list. The system prompt lists them under \"On-demand tools from MCP server {server}\"."
            ),
            json!({"type":"object","properties":{"tools":{"type":"array","items":{"type":"string"},
                "description":"Tool names exactly as that list shows them."}},"required":["tools"],"additionalProperties":false}),
        )
    }

    fn output_schema(&self) -> Value {
        json!({"type":"string"})
    }

    async fn execute(&self, input: Value, context: &ToolContext) -> Result<Value, ToolError> {
        context.check_cancelled()?;
        let name = public_tool_name(&self.server, LOADER);
        let agent = self
            .agent
            .as_ref()
            .ok_or_else(|| ToolError::invalid_args(format!("{name} requires an agent")))?;
        let requested = input
            .get("tools")
            .and_then(Value::as_array)
            .ok_or_else(|| ToolError::invalid_args("tools must be an array"))?;
        if requested.is_empty() {
            return Err(ToolError::invalid_args(format!(
                "{name} requires at least one tool name"
            )));
        }
        let requested = requested
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| ToolError::invalid_args("tool names must be strings"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let unavailable = || {
            ToolError::new(
                "McpToolError",
                "MCP_SERVER_UNAVAILABLE",
                "MCP server is disconnected",
            )
        };
        let manager = self.manager.upgrade().ok_or_else(unavailable)?;
        let mut state = manager.lock().expect("MCP manager registry");
        let entry = state
            .servers
            .get_mut(&self.server)
            .filter(|entry| {
                entry.published
                    && !entry.client.is_closed()
                    && matches!(entry.loading, ToolLoading::OnDemand { .. })
            })
            .ok_or_else(unavailable)?;
        let unknown: Vec<_> = requested
            .iter()
            .filter(|name| !entry.offered.contains_key(**name))
            .map(|name| format!("\"{name}\""))
            .collect();
        if !unknown.is_empty() {
            return Err(ToolError::invalid_args(format!(
                "MCP server {} does not offer {}; use names from its on-demand tool list",
                self.server,
                unknown.join(", ")
            )));
        }
        let loaded = entry.loaded.entry(agent.clone()).or_default();
        let mut unique = BTreeSet::new();
        let (mut added, mut present) = (Vec::new(), Vec::new());
        for name in requested.into_iter().filter(|name| unique.insert(*name)) {
            let full = public_tool_name(&self.server, name);
            if loaded.insert(name.to_owned()) {
                added.push(full);
            } else {
                present.push(full);
            }
        }
        let mut lines = Vec::new();
        if !added.is_empty() {
            lines.push(format!("Loaded: {}.", added.join(", ")));
        }
        if !present.is_empty() {
            lines.push(format!("Already loaded: {}.", present.join(", ")));
        }
        Ok(Value::String(lines.join("\n")))
    }
}
