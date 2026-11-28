//! Hosted Notion MCP registration contract and scoped plugin orchestration.
//!
//! The native MCP manager, system-prompt registry, and optional MCP-account
//! registry are owned by other migration units. This module therefore keeps the
//! exact registration payloads, ordering, rollback, and teardown semantics here
//! behind the narrow facades those integrations implement.

use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;

use super::locales::{COPY, McpAccountCopy};

/// Cordis plugin export `name`.
pub const PLUGIN_NAME: &str = "notion";
/// Cordis plugin export `inject`.
pub const INJECT: [&str; 2] = ["mcpManager", "systemPrompt"];

/// Fixed server name; it fixes the `mcp__notion__*` tool namespace.
pub const SERVER_NAME: &str = "notion";
/// Fixed credential key; reinstallation reuses the same saved OAuth grant.
pub const CREDENTIAL_KEY: &str = "mcp-client/notion";
/// npm package whose bundle page carries the account section.
pub const PACKAGE_NAME: &str = "@deepseek-ai/dsh-notion";
/// System-prompt order key requested from the registry.
pub const MCP_SERVERS_ORDER_KEY: &str = "MCP_SERVERS";
/// Central `SECTION_ORDERS.MCP_SERVERS` value in the TypeScript registry.
pub const MCP_SERVERS_ORDER: f64 = 3100.0;

/// Model-visible naming guidance, byte-for-byte the two concatenated oracle strings.
pub const GUIDANCE: &str = concat!(
    "Tools named `mcp__notion__*` come from the Notion plugin. In user-facing replies, call it the Notion plugin (Notion 插件 in Chinese), not MCP.",
    " If no `mcp__notion__*` tool appears in your tool list, Notion is not connected yet; ask the user to connect it on the Notion plugin page in Plugins."
);

/// Tool visibility mode passed through to the managed MCP entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ToolLoading {
    /// Keep server tools hidden from each agent until the agent loads them.
    #[default]
    OnDemand,
    /// Publish every server tool to every agent.
    Eager,
}

/// Runtime configuration schema for the Notion plugin.
///
/// Serde field names are the exact schemastery wire names. Missing fields use
/// the oracle defaults. Extra input keys do not affect the only two fields the
/// plugin reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Streamable HTTP MCP endpoint; defaults to Notion's hosted server.
    #[serde(default = "default_url")]
    pub url: String,
    /// `on-demand` (default) or `eager` tool publication.
    #[serde(default)]
    pub tool_loading: ToolLoading,
}

fn default_url() -> String {
    "https://mcp.notion.com/mcp".into()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            url: default_url(),
            tool_loading: ToolLoading::OnDemand,
        }
    }
}

/// The only transport this connector contributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Transport {
    StreamableHttp,
}

/// OAuth configuration passed through unresolved to the MCP manager/client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthRegistration {
    pub credential_key: String,
}

/// Exact payload passed to `ctx.mcpManager.register`.
///
/// Deliberately only the fields supplied by this plugin. The MCP manager owns
/// schema completion for its generic entry fields (`command`, `args`,
/// `headers`, timeouts, reconnect policy, and so on).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerRegistration {
    pub transport: Transport,
    pub url: String,
    pub oauth: OAuthRegistration,
    pub tool_loading: ToolLoading,
}

/// Build the exact server registration in `apply`.
pub fn server_registration(config: &Config) -> McpServerRegistration {
    McpServerRegistration {
        transport: Transport::StreamableHttp,
        url: config.url.clone(),
        oauth: OAuthRegistration {
            credential_key: CREDENTIAL_KEY.into(),
        },
        tool_loading: config.tool_loading,
    }
}

/// Exact payload passed to `ctx.systemPrompt.section`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SystemPromptSection {
    pub name: String,
    pub order: f64,
    pub text: &'static str,
}

/// Build the section after the caller resolves `MCP_SERVERS` through the registry.
pub fn system_prompt_section(order: f64) -> SystemPromptSection {
    SystemPromptSection {
        name: SERVER_NAME.into(),
        order,
        text: GUIDANCE,
    }
}

/// Exact payload passed to the deferred `mcpAccounts` registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAccountRegistration {
    pub server: &'static str,
    pub package_name: &'static str,
    pub copy: McpAccountCopy,
}

/// Build the Plugins-page account registration.
pub fn account_registration() -> McpAccountRegistration {
    McpAccountRegistration {
        server: SERVER_NAME,
        package_name: PACKAGE_NAME,
        copy: COPY,
    }
}

/// One scoped registration removal effect. Calling it twice is not possible in
/// this ownership model; facade implementations make the underlying removal
/// idempotent where the native registry requires that.
pub type RegistrationDisposer = Box<dyn FnOnce() + Send>;

/// Failure of one facade operation while applying the plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyError {
    /// Operation that failed: `mcpManager.register`, `systemPrompt.section`,
    /// or `mcpAccounts injection`.
    pub operation: &'static str,
    /// The underlying registry message, preserved verbatim for callers.
    pub message: String,
}

impl ApplyError {
    pub fn new(operation: &'static str, message: impl Into<String>) -> Self {
        Self {
            operation,
            message: message.into(),
        }
    }
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ApplyError {}

/// Narrow facade of `ctx.mcpManager` for this plugin's single operation.
///
/// Implementations must validate exactly as the MCP manager does. In
/// particular, reuse of the `notion` name or `mcp-client/notion` credential key
/// fails before any prompt contribution is installed.
pub trait McpManagerRegistry {
    fn register_server(
        &self,
        name: &str,
        registration: McpServerRegistration,
    ) -> Result<RegistrationDisposer, ApplyError>;
}

/// Narrow facade of the scoped `ctx.systemPrompt` registry.
pub trait SystemPromptRegistry {
    /// Resolve one centrally allocated order key; `MCP_SERVERS` is 3100 in the
    /// current system-prompt unit.
    fn get_section_order(&self, key: &str) -> f64;
    /// Register one section in the mounting scope.
    fn register_section(
        &self,
        section: SystemPromptSection,
    ) -> Result<RegistrationDisposer, ApplyError>;
}

/// Narrow facade of the optional `ctx.inject(['mcpAccounts'], …)` child fiber.
///
/// Implementations reproduce Cordis injection semantics: if `mcpAccounts` is
/// absent the registration remains pending rather than failing; when the service
/// appears it performs `register` as the scoped effect described as
/// `notion: Plugins page account`. The returned disposer cancels the pending
/// injection or withdraws the registered account when the plugin unloads.
pub trait McpAccountsInjector {
    fn inject_account(
        &self,
        registration: McpAccountRegistration,
    ) -> Result<RegistrationDisposer, ApplyError>;
}

/// The scoped services consumed by the TypeScript `apply` body.
pub trait NotionServices {
    fn mcp_manager(&self) -> &dyn McpManagerRegistry;
    fn system_prompt(&self) -> &dyn SystemPromptRegistry;
    fn mcp_accounts_injector(&self) -> &dyn McpAccountsInjector;
}

/// Effects owned by one successful plugin mount. Dispose newest-first, matching
/// Cordis fiber teardown.
pub struct NotionMount {
    disposers: Vec<RegistrationDisposer>,
}

impl fmt::Debug for NotionMount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotionMount")
            .field("pending", &self.disposers.len())
            .finish()
    }
}

impl NotionMount {
    /// Withdraw every contribution in reverse registration order.
    pub fn dispose(&mut self) {
        while let Some(dispose) = self.disposers.pop() {
            dispose();
        }
    }
}

impl Drop for NotionMount {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn rollback(disposers: &mut Vec<RegistrationDisposer>) {
    while let Some(dispose) = disposers.pop() {
        dispose();
    }
}

/// Exact `apply` control flow: server first, prompt section second, optional
/// Plugins-page account injection last. A failure rolls back already installed
/// contributions newest-first, as a failed Cordis activation does.
pub fn apply(services: &impl NotionServices, config: &Config) -> Result<NotionMount, ApplyError> {
    let mut disposers = Vec::new();
    match services
        .mcp_manager()
        .register_server(SERVER_NAME, server_registration(config))
    {
        Ok(dispose) => disposers.push(dispose),
        Err(error) => return Err(error),
    }

    let order = services
        .system_prompt()
        .get_section_order(MCP_SERVERS_ORDER_KEY);
    match services
        .system_prompt()
        .register_section(system_prompt_section(order))
    {
        Ok(dispose) => disposers.push(dispose),
        Err(error) => {
            rollback(&mut disposers);
            return Err(error);
        }
    }

    match services
        .mcp_accounts_injector()
        .inject_account(account_registration())
    {
        Ok(dispose) => disposers.push(dispose),
        Err(error) => {
            rollback(&mut disposers);
            return Err(error);
        }
    }

    Ok(NotionMount { disposers })
}
