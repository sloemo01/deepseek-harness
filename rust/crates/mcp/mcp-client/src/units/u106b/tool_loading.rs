//! On-demand MCP tool loading: prompt catalog plus per-agent scoped registration.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::tool_runtime::{
    AgentFacade, ContentBlock, McpLogger, McpToolLoaderFacade, ScopeFacade, ScopeKey,
    ToolDefinition, ToolDisposer, ToolExecutionError, ToolOutputDefinition, ToolRegistryFacade,
    dedup_preserving_order,
};
use super::tools::public_tool_name;

/// Raw name of the loader tool inside the server's namespace.
pub const LOADER_RAW_NAME: &str = "load_tools";

/// Host services the loader needs from the plugin context. This is the narrow
/// native replacement for `Context` while scoped fibers and the core registry
/// are owned by other lanes.
pub trait McpToolLoaderHost: Send + Sync {
    fn tools(&self) -> Arc<dyn ToolRegistryFacade>;
    fn create_scope(&self, agent: Arc<dyn AgentFacade>) -> Arc<dyn ScopeFacade>;
    fn on_agent_disposed(
        &self,
        callback: Arc<dyn Fn(Arc<dyn AgentFacade>) + Send + Sync>,
    ) -> Arc<dyn Fn() + Send + Sync>;
    fn logger(&self) -> Arc<dyn McpLogger>;
}

struct AgentLoads {
    scope: Arc<dyn ScopeFacade>,
    /// Raw names this agent loaded; a name stays loaded while the server offers it.
    names: BTreeSet<String>,
    /// Live registrations by raw name; empty while no generation is published.
    registered: BTreeMap<String, ToolDisposer>,
}

struct LoaderState {
    offered: BTreeMap<String, ToolDefinition>,
    loads: HashMap<ScopeKey, AgentLoads>,
}

/// Owns one on-demand server's loader tool, prompt catalog, and each agent's
/// loaded tools.
pub struct McpToolLoader {
    pub name: String,
    tool: ToolDefinition,
    server_name: String,
    description_max_length: usize,
    host: Arc<dyn McpToolLoaderHost>,
    state: Arc<Mutex<LoaderState>>,
    _agent_disposal: Arc<dyn Fn() + Send + Sync>,
}

impl McpToolLoader {
    /// Define the loader and release each agent's loaded tools with the agent.
    pub fn new(
        host: Arc<dyn McpToolLoaderHost>,
        server_name: impl Into<String>,
        description_max_length: usize,
    ) -> Arc<Self> {
        let server_name = server_name.into();
        let name = public_tool_name(&server_name, LOADER_RAW_NAME);
        let state = Arc::new(Mutex::new(LoaderState {
            offered: BTreeMap::new(),
            loads: HashMap::new(),
        }));
        let tool_name = name.clone();
        let server_for_description = server_name.clone();
        let state_for_execute = state.clone();
        let host_for_execute = host.clone();
        let server_for_execute = server_name.clone();
        let tool = ToolDefinition::new(
            name.clone(),
            format!(
                "Add tools from MCP server {server_for_description} to your tool list. The system prompt lists them under \"On-demand tools from MCP server {server_for_description}\"."
            ),
            json!({
                "tools":{"type":"array","required":true,"items":{"type":"string"},"description":"Tool names exactly as that list shows them."}
            }),
            ToolOutputDefinition {
                schema: json!({"type":"string"}),
                render: Arc::new(|_args, value| {
                    vec![ContentBlock::text(
                        value.as_str().unwrap_or_default().to_owned(),
                    )]
                }),
            },
            Arc::new(move |args, exec| {
                let state = state_for_execute.clone();
                let host = host_for_execute.clone();
                let server = server_for_execute.clone();
                let loader_name = tool_name.clone();
                Box::pin(async move {
                    let requested = args
                        .get("tools")
                        .and_then(Value::as_array)
                        .map(|values| {
                            values
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    load_requested(
                        state,
                        host,
                        server,
                        loader_name,
                        requested,
                        exec.agent.clone(),
                    )
                    .map(Value::String)
                    .map_err(ToolExecutionError::Message)
                })
            }),
            None,
        );
        let state_for_disposal = state.clone();
        let agent_disposal = host.on_agent_disposed(Arc::new(move |agent| {
            let loads = {
                let mut state = state_for_disposal.lock().expect("MCP loader poisoned");
                state.loads.remove(&agent.identity())
            };
            if let Some(loads) = loads {
                loads.scope.dispose();
            }
        }));
        Arc::new(Self {
            name,
            tool,
            server_name,
            description_max_length,
            host,
            state,
            _agent_disposal: agent_disposal,
        })
    }

    /// Number of tools the published generation offers.
    pub fn size(&self) -> usize {
        self.state
            .lock()
            .expect("MCP loader poisoned")
            .offered
            .len()
    }

    /// Render the system prompt catalog for one assembly.
    pub fn catalog(&self, scope: Option<ScopeKey>) -> String {
        let state = self.state.lock().expect("MCP loader poisoned");
        if state.offered.is_empty() {
            return String::new();
        }
        let visible = self
            .host
            .tools()
            .get(&self.name, scope)
            .is_some_and(|definition| definition.same_definition(&self.tool));
        if !visible {
            return String::new();
        }
        let mut rows = state.offered.iter().collect::<Vec<_>>();
        rows.sort_by(|(left, _), (right, _)| compare_utf16(left, right));
        let tools = rows
            .into_iter()
            .map(|(name, definition)| {
                let summary = catalog_summary(&definition.description, self.description_max_length);
                if summary.is_empty() {
                    format!("- {name}")
                } else {
                    format!("- {name}: {summary}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        [
            format!("### On-demand tools from MCP server {}", self.server_name),
            format!(
                "These tools are not in your tool list. Before calling one, load it with {}.",
                self.name
            ),
            tools,
        ]
        .join("\n\n")
    }

    /// Register one loaded tool for one agent; a failure drops only that tool for that agent.
    fn register_loaded(
        &self,
        state: &mut LoaderState,
        key: ScopeKey,
        name: &str,
        definition: &ToolDefinition,
    ) {
        let Some(loads) = state.loads.get_mut(&key) else {
            return;
        };
        match loads.scope.tools().register(definition.clone()) {
            Ok(disposer) => {
                loads.registered.insert(name.to_owned(), disposer);
            }
            Err(error) => {
                loads.names.remove(name);
                self.host.logger().error(&format!(
                    "mcp-client({}): could not restore loaded tool \"{}\" for an agent: {}",
                    self.server_name, name, error
                ));
            }
        }
    }
}

impl McpToolLoaderFacade for McpToolLoader {
    fn name(&self) -> &str {
        &self.name
    }

    /// Publish one generation: register the loader, then re-register each agent's
    /// loaded tools the generation still offers.
    fn publish(&self, tools: BTreeMap<String, ToolDefinition>) -> Result<ToolDisposer, String> {
        let unregister = self.host.tools().register(self.tool.clone())?;
        {
            let mut state = self.state.lock().expect("MCP loader poisoned");
            state.offered = tools.clone();
            let keys = state.loads.keys().copied().collect::<Vec<_>>();
            for key in keys {
                let names = state
                    .loads
                    .get(&key)
                    .map(|loads| loads.names.iter().cloned().collect::<Vec<_>>())
                    .unwrap_or_default();
                for name in names {
                    let Some(definition) = state.offered.get(&name).cloned() else {
                        if let Some(loads) = state.loads.get_mut(&key) {
                            loads.names.remove(&name);
                        }
                        continue;
                    };
                    self.register_loaded(&mut state, key, &name, &definition);
                }
            }
        }
        let state = self.state.clone();
        let once = AtomicBool::new(false);
        Ok(Arc::new(move || {
            if once.swap(true, Ordering::SeqCst) {
                return;
            }
            unregister();
            let mut state = state.lock().expect("MCP loader poisoned");
            state.offered.clear();
            for loads in state.loads.values_mut() {
                for disposer in loads.registered.values() {
                    disposer();
                }
                loads.registered.clear();
            }
        }))
    }
}

fn load_requested(
    state: Arc<Mutex<LoaderState>>,
    host: Arc<dyn McpToolLoaderHost>,
    server_name: String,
    loader_name: String,
    requested: Vec<String>,
    agent: Option<Arc<dyn AgentFacade>>,
) -> Result<String, String> {
    let Some(agent) = agent else {
        return Err(format!("{loader_name} requires an agent"));
    };
    if requested.is_empty() {
        return Err(format!("{loader_name} requires at least one tool name"));
    }
    let unknown = {
        let state = state.lock().expect("MCP loader poisoned");
        requested
            .iter()
            .filter(|name| !state.offered.contains_key(*name))
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
    };
    if !unknown.is_empty() {
        return Err(format!(
            "MCP server {server_name} does not offer {}; use names from its on-demand tool list",
            unknown.join(", ")
        ));
    }
    let key = agent.identity();
    {
        let mut state = state.lock().expect("MCP loader poisoned");
        if !state.loads.contains_key(&key) {
            state.loads.insert(
                key,
                AgentLoads {
                    scope: host.create_scope(agent.clone()),
                    names: BTreeSet::new(),
                    registered: BTreeMap::new(),
                },
            );
        }
    }
    let mut loaded = Vec::new();
    let mut present = Vec::new();
    for name in dedup_preserving_order(&requested) {
        let (definition, already) = {
            let state = state.lock().expect("MCP loader poisoned");
            let definition = state
                .offered
                .get(&name)
                .cloned()
                .expect("validated requested names are offered");
            let already = state
                .loads
                .get(&key)
                .is_some_and(|loads| loads.registered.contains_key(&name));
            (definition, already)
        };
        if already {
            present.push(definition.name.clone());
            continue;
        }
        let scope = {
            let state = state.lock().expect("MCP loader poisoned");
            state
                .loads
                .get(&key)
                .map(|loads| loads.scope.clone())
                .expect("agent load state inserted")
        };
        let disposer = scope
            .tools()
            .register(definition.clone())
            .map_err(|error| error)?;
        let mut state = state.lock().expect("MCP loader poisoned");
        let loads = state.loads.get_mut(&key).expect("agent load state exists");
        loads.registered.insert(name.clone(), disposer);
        loads.names.insert(name);
        loaded.push(definition.name.clone());
    }
    Ok([
        (!loaded.is_empty()).then(|| format!("Loaded: {}.", loaded.join(", "))),
        (!present.is_empty()).then(|| format!("Already loaded: {}.", present.join(", "))),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n"))
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// First description line with whitespace collapsed, capped at UTF-16 length
/// exactly like `truncateWithoutSplittingSurrogatePair`.
pub fn catalog_summary(description: &str, max_length: usize) -> String {
    let first = description.trim().lines().next().unwrap_or("");
    let mut whitespace = false;
    let mut line = String::new();
    for ch in first.chars() {
        if ch.is_whitespace() {
            whitespace = true;
        } else {
            if whitespace && !line.is_empty() {
                line.push(' ');
            }
            whitespace = false;
            line.push(ch);
        }
    }
    let line = line.trim();
    if utf16_len(line) <= max_length {
        return line.to_owned();
    }
    let budget = max_length.saturating_sub(3);
    let mut units = 0usize;
    let mut prefix = String::new();
    for ch in line.chars() {
        let width = ch.len_utf16();
        if units + width > budget {
            break;
        }
        units += width;
        prefix.push(ch);
    }
    format!("{prefix}...")
}

fn compare_utf16(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_collapse_whitespace_and_never_split_utf16_pairs() {
        assert_eq!(
            catalog_summary("  Search   the workspace.\nmore", 24),
            "Search the workspace."
        );
        let astral = format!("{}💣xx", "a".repeat(10));
        let summary = catalog_summary(&astral, 13);
        assert!(summary.ends_with("..."));
        assert!(!summary.trim_end_matches('.').ends_with('\u{fffd}'));
    }
}
