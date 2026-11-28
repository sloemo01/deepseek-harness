//! Tencent Docs hosted-MCP connector plugin.
//!
//! Port of `packages/connector/tencent-docs/src/index.ts` and `locales.ts`.
//! The plugin contributes one fixed hosted MCP server, one system-prompt
//! naming-guidance section, and — while the optional account registry is
//! available — one localized Plugins-page account registration.
//!
//! Cross-lane facade: Rust Cordis and the final `mcpManager`/`systemPrompt`/
//! `mcpAccounts` service adapters are owned by other lanes. [`TencentDocsHost`]
//! is deliberately narrow: it is exactly the surface this plugin uses. The
//! integrator implements it over the real services, preserving Cordis effect
//! lifetime and the lazy `ctx.inject(['mcpAccounts'], …)` semantics documented
//! on [`TencentDocsHost::inject_mcp_account`]. `MCP_SERVERS_ORDER` mirrors the
//! centrally allocated order only for tests and pure contract construction;
//! production adapters must answer [`TencentDocsHost::mcp_servers_section_order`]
//! from the real system-prompt registry.

mod locales;

pub use locales::{
    ActivationCopy, COPY, DetailCopy, McpAccountCopy, NoticeCopy, ShippedText, SignOutCopy,
};

use serde::{Deserialize, Serialize};

/// Stable Loader identity (`export const name`).
pub const NAME: &str = "tencent-docs";

/// Required services (`export const inject`), in declaration order.
pub const INJECT: [&str; 2] = ["mcpManager", "systemPrompt"];

/// Fixed server name and tool namespace.
pub const SERVER_NAME: &str = "tencent-docs";

/// Fixed OAuth credential key; reinstalling the plugin reuses its saved grant.
pub const CREDENTIAL_KEY: &str = "mcp-client/tencent-docs";

/// Package whose bundle page carries the account section.
pub const PACKAGE_NAME: &str = "@deepseek-ai/dsh-tencent-docs";

/// Model-facing naming and connection guidance, verbatim from the oracle.
pub const GUIDANCE: &str = "Tools named `mcp__tencent-docs__*` come from the Tencent Docs plugin. In user-facing replies, call it the Tencent Docs plugin (腾讯文档插件 in Chinese), not MCP. If no `mcp__tencent-docs__*` tool appears in your tool list, Tencent Docs is not connected yet; ask the user to connect it on the Tencent Docs plugin page in Plugins.";

/// Centrally allocated `SECTION_ORDERS.MCP_SERVERS` value in the TypeScript
/// system-prompt service. See the module documentation before using it outside
/// tests or pure contract construction.
pub const MCP_SERVERS_ORDER: f64 = 3100.0;

/// Tool publication policy for Tencent Docs' hosted server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ToolLoading {
    /// Keep Tencent Docs' tools hidden from each agent until it loads them.
    #[default]
    OnDemand,
    /// Send every Tencent Docs tool in each agent's tool list.
    Eager,
}

/// Tencent Docs MCP endpoint and tool loading for the managed server entry.
///
/// Serde's field names and defaults mirror the exported TypeScript
/// schemastery `Config`: missing `url` and `toolLoading` fields default, and
/// `toolLoading` accepts exactly `eager` or `on-demand`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// Streamable HTTP MCP endpoint.
    #[serde(default = "default_url")]
    pub url: String,
    /// Tool publication policy.
    #[serde(default)]
    pub tool_loading: ToolLoading,
}

fn default_url() -> String {
    "https://docs.qq.com/openapi/mcp".into()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            url: default_url(),
            tool_loading: ToolLoading::OnDemand,
        }
    }
}

/// OAuth input the connector contributes. The MCP client host owns every
/// other OAuth default and validation rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthRegistration {
    pub credential_key: String,
}

/// Exact server object passed to `ctx.mcpManager.register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerRegistration {
    pub transport: String,
    pub url: String,
    pub oauth: OAuthRegistration,
    pub tool_loading: ToolLoading,
}

/// Construct the exact registration object contributed by the plugin.
pub fn server_registration(config: &Config) -> McpServerRegistration {
    McpServerRegistration {
        transport: "streamable-http".into(),
        url: config.url.clone(),
        oauth: OAuthRegistration {
            credential_key: CREDENTIAL_KEY.into(),
        },
        tool_loading: config.tool_loading,
    }
}

/// Exact system-prompt section object passed to `ctx.systemPrompt.section`.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemPromptSection {
    pub name: String,
    pub order: f64,
    pub text: &'static str,
}

/// Construct the naming-guidance section at the order resolved from the real
/// system-prompt service.
pub fn system_prompt_section(order: f64) -> SystemPromptSection {
    SystemPromptSection {
        name: SERVER_NAME.into(),
        order,
        text: GUIDANCE,
    }
}

/// Exact account object passed to `scope.mcpAccounts.register`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAccountRegistration {
    pub server: String,
    pub package_name: String,
    pub copy: McpAccountCopy,
}

/// Construct the Plugins-page account registration with the exact localized copy.
pub fn account_registration() -> McpAccountRegistration {
    McpAccountRegistration {
        server: SERVER_NAME.into(),
        package_name: PACKAGE_NAME.into(),
        copy: COPY,
    }
}

/// Exact Cordis-style registration disposer. Calling it is idempotence-owned
/// by the service adapter, as in TypeScript; this unit only preserves the
/// operation boundaries.
pub type Disposer = Box<dyn FnOnce() + Send>;

/// Error propagated from the host-owned service being adapted.
pub type HostError = Box<dyn std::error::Error + Send + Sync + 'static>;

/// Narrow host surface used by the TypeScript plugin body.
///
/// Production integration obligations:
///
/// - `register_mcp_server` adapts `ctx.mcpManager.register` and propagates
///   its duplicate-name, validation, and disposed-manager failures unchanged.
/// - `mcp_servers_section_order` adapts
///   `ctx.systemPrompt.getSectionOrder('MCP_SERVERS')`.
/// - `register_system_prompt_section` adapts `ctx.systemPrompt.section`.
/// - `inject_mcp_account` adapts the lazy `ctx.inject(['mcpAccounts'], …)`
///   child fiber: the registration occurs when that optional service is
///   available and is withdrawn when the injected fiber or plugin unloads.
///   Registration failures inside that child fiber do not fail this plugin's
///   activation, exactly as the unawaited TypeScript `ctx.inject` fiber does
///   not throw through `apply`. The returned disposer owns the injection
///   fiber, even if the service never appears.
pub trait TencentDocsHost {
    fn register_mcp_server(
        &mut self,
        server: &str,
        registration: McpServerRegistration,
    ) -> Result<Disposer, HostError>;

    fn mcp_servers_section_order(&self) -> f64;

    fn register_system_prompt_section(
        &mut self,
        section: SystemPromptSection,
    ) -> Result<Disposer, HostError>;

    fn inject_mcp_account(&mut self, registration: McpAccountRegistration) -> Disposer;
}

/// Live Tencent Docs plugin registrations.
///
/// Destruction and [`TencentDocsPlugin::dispose`] withdraw registrations in
/// reverse contribution order, matching Cordis effect teardown: account
/// injection, system-prompt section, then MCP server.
pub struct TencentDocsPlugin {
    server: Option<Disposer>,
    prompt: Option<Disposer>,
    account_injection: Option<Disposer>,
}

impl TencentDocsPlugin {
    /// Withdraw every live registration in Cordis teardown order.
    pub fn dispose(mut self) {
        self.dispose_effects();
    }

    fn dispose_effects(&mut self) {
        if let Some(dispose) = self.account_injection.take() {
            dispose();
        }
        if let Some(dispose) = self.prompt.take() {
            dispose();
        }
        if let Some(dispose) = self.server.take() {
            dispose();
        }
    }
}

impl Drop for TencentDocsPlugin {
    fn drop(&mut self) {
        self.dispose_effects();
    }
}

/// Plugin body (`apply` in the TypeScript oracle).
///
/// Operations occur in the oracle's exact order: MCP server registration,
/// section-order lookup and section registration, then the lazy account
/// injection. If the direct system-prompt contribution fails, the earlier MCP
/// registration is withdrawn before the error is returned, matching plugin
/// activation unwind. The lazy account injection starts unconditionally and
/// its child-fiber outcome does not alter activation.
pub fn apply(
    host: &mut dyn TencentDocsHost,
    config: &Config,
) -> Result<TencentDocsPlugin, HostError> {
    let server = host.register_mcp_server(SERVER_NAME, server_registration(config))?;

    let order = host.mcp_servers_section_order();
    let prompt = match host.register_system_prompt_section(system_prompt_section(order)) {
        Ok(dispose) => dispose,
        Err(error) => {
            server();
            return Err(error);
        }
    };

    let account_injection = host.inject_mcp_account(account_registration());

    Ok(TencentDocsPlugin {
        server: Some(server),
        prompt: Some(prompt),
        account_injection: Some(account_injection),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        fmt,
        sync::{Arc, Mutex},
    };

    #[derive(Debug)]
    struct Failure(&'static str);
    impl fmt::Display for Failure {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }
    impl std::error::Error for Failure {}

    struct FakeHost {
        events: Arc<Mutex<Vec<String>>>,
        fail_server: bool,
        fail_prompt: bool,
    }

    impl FakeHost {
        fn new() -> Self {
            Self {
                events: Arc::new(Mutex::new(Vec::new())),
                fail_server: false,
                fail_prompt: false,
            }
        }

        fn events(&self) -> Arc<Mutex<Vec<String>>> {
            Arc::clone(&self.events)
        }

        fn record(&self, event: impl Into<String>) {
            self.events.lock().unwrap().push(event.into());
        }

        fn disposer(&self, event: &'static str) -> Disposer {
            let events = self.events();
            Box::new(move || {
                events.lock().unwrap().push(event.into());
            })
        }
    }

    impl TencentDocsHost for FakeHost {
        fn register_mcp_server(
            &mut self,
            server: &str,
            registration: McpServerRegistration,
        ) -> Result<Disposer, HostError> {
            assert_eq!(server, SERVER_NAME);
            self.record(format!(
                "register-server:{}:{}:{}",
                registration.transport, registration.url, registration.oauth.credential_key
            ));
            if self.fail_server {
                return Err(Box::new(Failure(
                    "mcp-manager: server \"tencent-docs\" is already configured or registered",
                )));
            }
            Ok(self.disposer("dispose-server"))
        }

        fn mcp_servers_section_order(&self) -> f64 {
            self.record("section-order");
            MCP_SERVERS_ORDER
        }

        fn register_system_prompt_section(
            &mut self,
            section: SystemPromptSection,
        ) -> Result<Disposer, HostError> {
            self.record(format!(
                "register-section:{}:{}:{}",
                section.name, section.order, section.text
            ));
            if self.fail_prompt {
                return Err(Box::new(Failure("prompt registration failed")));
            }
            Ok(self.disposer("dispose-section"))
        }

        fn inject_mcp_account(&mut self, registration: McpAccountRegistration) -> Disposer {
            assert_eq!(registration.server, SERVER_NAME);
            assert_eq!(registration.package_name, PACKAGE_NAME);
            assert_eq!(registration.copy, COPY);
            self.record("inject-account");
            self.disposer("dispose-account")
        }
    }

    #[test]
    fn loader_identity_and_guidance_match_oracle() {
        assert_eq!(NAME, "tencent-docs");
        assert_eq!(INJECT, ["mcpManager", "systemPrompt"]);
        assert_eq!(SERVER_NAME, "tencent-docs");
        assert_eq!(CREDENTIAL_KEY, "mcp-client/tencent-docs");
        assert_eq!(PACKAGE_NAME, "@deepseek-ai/dsh-tencent-docs");
        assert!(GUIDANCE.contains("腾讯文档插件 in Chinese"));
        assert!(GUIDANCE.ends_with("Tencent Docs plugin page in Plugins."));
    }

    #[test]
    fn config_schema_defaults_and_wire_names_match_oracle() {
        let defaults: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.url, "https://docs.qq.com/openapi/mcp");
        assert_eq!(defaults.tool_loading, ToolLoading::OnDemand);

        let eager: Config =
            serde_json::from_str(r#"{"url":"https://example.invalid/mcp","toolLoading":"eager"}"#)
                .unwrap();
        assert_eq!(eager.url, "https://example.invalid/mcp");
        assert_eq!(eager.tool_loading, ToolLoading::Eager);
        assert_eq!(
            serde_json::to_value(&eager).unwrap(),
            json!({"url":"https://example.invalid/mcp","toolLoading":"eager"})
        );
        assert!(serde_json::from_str::<Config>(r#"{"toolLoading":"sometimes"}"#).is_err());
    }

    #[test]
    fn registration_is_exact_nested_oracle_object() {
        let registration = server_registration(&Config::default());
        assert_eq!(
            serde_json::to_value(&registration).unwrap(),
            json!({
                "transport": "streamable-http",
                "url": "https://docs.qq.com/openapi/mcp",
                "oauth": { "credentialKey": "mcp-client/tencent-docs" },
                "toolLoading": "on-demand"
            })
        );

        let eager = server_registration(&Config {
            tool_loading: ToolLoading::Eager,
            ..Config::default()
        });
        assert_eq!(
            serde_json::to_value(&eager).unwrap()["toolLoading"],
            "eager"
        );
    }

    #[test]
    fn prompt_and_account_contracts_are_exact() {
        let section = system_prompt_section(MCP_SERVERS_ORDER);
        assert_eq!(section.name, SERVER_NAME);
        assert_eq!(section.order, 3100.0);
        assert_eq!(section.text, GUIDANCE);

        let account = account_registration();
        assert_eq!(account.server, SERVER_NAME);
        assert_eq!(account.package_name, PACKAGE_NAME);
        assert_eq!(account.copy, COPY);
        let serialized = serde_json::to_value(&account).unwrap();
        assert_eq!(
            serialized["copy"]["detail"]["waitingBrowser"]["en"],
            COPY.detail.waiting_browser.en
        );
        assert_eq!(
            serialized["copy"]["signOut"]["title"]["en"],
            COPY.sign_out.title.en
        );
        assert_eq!(
            serialized["copy"]["notice"]["signedOut"]["en"],
            COPY.notice.signed_out.en
        );
    }

    #[test]
    fn apply_registers_in_oracle_order_and_disposes_in_reverse() {
        let mut host = FakeHost::new();
        let events = host.events();
        let config = Config {
            url: "https://example.invalid/custom-mcp".into(),
            tool_loading: ToolLoading::Eager,
        };

        let plugin = apply(&mut host, &config).unwrap();
        drop(plugin);

        let events = events.lock().unwrap();
        assert_eq!(
            events.as_slice(),
            [
                "register-server:streamable-http:https://example.invalid/custom-mcp:mcp-client/tencent-docs",
                "section-order",
                &format!("register-section:tencent-docs:3100:{GUIDANCE}"),
                "inject-account",
                "dispose-account",
                "dispose-section",
                "dispose-server",
            ]
        );
    }

    #[test]
    fn server_failure_prevents_prompt_and_account_contributions() {
        let mut host = FakeHost::new();
        host.fail_server = true;
        let events = host.events();

        let error = match apply(&mut host, &Config::default()) {
            Ok(_) => panic!("server registration failure must propagate"),
            Err(error) => error,
        };
        assert_eq!(
            error.to_string(),
            "mcp-manager: server \"tencent-docs\" is already configured or registered"
        );
        assert_eq!(
            events.lock().unwrap().as_slice(),
            [
                "register-server:streamable-http:https://docs.qq.com/openapi/mcp:mcp-client/tencent-docs"
            ]
        );
    }

    #[test]
    fn prompt_failure_rolls_back_the_server_registration() {
        let mut host = FakeHost::new();
        host.fail_prompt = true;
        let events = host.events();

        let error = match apply(&mut host, &Config::default()) {
            Ok(_) => panic!("prompt registration failure must propagate"),
            Err(error) => error,
        };
        assert_eq!(error.to_string(), "prompt registration failed");

        let events = events.lock().unwrap();
        assert_eq!(
            events.as_slice(),
            [
                "register-server:streamable-http:https://docs.qq.com/openapi/mcp:mcp-client/tencent-docs",
                "section-order",
                &format!("register-section:tencent-docs:3100:{GUIDANCE}"),
                "dispose-server",
            ]
        );
    }
}
