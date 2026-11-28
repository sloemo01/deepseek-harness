//! Linear hosted-MCP connector plugin contract.
//!
//! Ported from `packages/connector/linear/src/index.ts` and `locales.ts`.
//! The plugin registers one streamable-HTTP MCP server, one system-prompt
//! section, and—while the MCP account registry is available—the account shown
//! on Linear's Plugins page.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, Mutex};

mod copy;

pub use copy::{
    ActivationCopy, COPY, DetailCopy, Language, McpAccountCopy, NoticeCopy, ShippedText,
    SignOutCopy,
};

/// Cordis plugin name exported by the TypeScript module.
pub const NAME: &str = "linear";
/// Required services declared by the TypeScript module.
pub const INJECT: [&str; 2] = ["mcpManager", "systemPrompt"];

// One shared account per Host: a fixed server name keeps tool names stable and
// a fixed credential key lets a reinstalled plugin reuse its saved grant.
pub const SERVER_NAME: &str = "linear";
pub const CREDENTIAL_KEY: &str = "mcp-client/linear";
pub const PACKAGE_NAME: &str = "@deepseek-ai/dsh-linear";
pub const GUIDANCE: &str = "Tools named `mcp__linear__*` come from the Linear plugin. In user-facing replies, call it the Linear plugin (Linear 插件 in Chinese), not MCP. If no `mcp__linear__*` tool appears in your tool list, Linear is not connected yet; ask the user to connect it on the Linear plugin page in Plugins.";
/// Current centrally allocated order for `MCP_SERVERS` in the system prompt.
pub const MCP_SERVERS_SECTION_ORDER: i64 = 3100;

/// `on-demand` (default) keeps Linear's tools hidden from each agent until it
/// loads them; `eager` sends all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ToolLoading {
    Eager,
    #[default]
    OnDemand,
}

/// One configuration-schema issue, formatted like the issue text produced by
/// the TypeScript `schemastery` schema before Cordis wraps it in its validation
/// error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub message: String,
}

impl ConfigError {
    fn new(message: String) -> Self {
        Self { message }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ConfigError {}

/// Linear MCP endpoint and tool loading for the managed server entry.
///
/// Resolution reproduces the TypeScript runtime configuration schema: an
/// omitted or null `url` resolves to Linear's hosted endpoint, and an omitted
/// or null `toolLoading` resolves to `on-demand`. Schemastery also treats a
/// top-level null as an empty object.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Streamable HTTP MCP endpoint; defaults to Linear's hosted server.
    pub url: String,
    pub tool_loading: ToolLoading,
    /// Unknown input members in their original order. Schemastery preserves
    /// them after the schema-owned fields in its resolved object even though
    /// the Linear plugin itself does not read them.
    pub extra: Vec<(String, serde_json::Value)>,
}

fn default_url() -> String {
    "https://mcp.linear.app/mcp".into()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            url: default_url(),
            tool_loading: ToolLoading::OnDemand,
            extra: Vec::new(),
        }
    }
}

fn number_text(number: &serde_json::Number) -> String {
    if let Some(integer) = number.as_i64() {
        integer.to_string()
    } else if let Some(unsigned) = number.as_u64() {
        unsigned.to_string()
    } else if let Some(float) = number.as_f64()
        && float.fract() == 0.0
        && float.abs() <= 9_007_199_254_740_992.0
    {
        format!("{float:.0}")
    } else {
        number.to_string()
    }
}

/// Approximate JavaScript's `String(value)`, which schemastery uses when
/// reporting object and string schema mismatches.
fn loose_json_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "null".into(),
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(number) => number_text(number),
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Array(values) => values
            .iter()
            .map(|value| match value {
                serde_json::Value::Null => String::new(),
                _ => loose_json_text(value),
            })
            .collect::<Vec<_>>()
            .join(","),
        serde_json::Value::Object(_) => "[object Object]".into(),
    }
}

/// Format mismatch text in the style used by schemastery's union schema.
fn union_json_text(value: &serde_json::Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| loose_json_text(value))
}

impl Config {
    /// Resolve a JSON value through the same field names, null/default rules,
    /// enum acceptance, issue text, and unknown-member retention as the
    /// TypeScript schema.
    pub fn parse_json(value: serde_json::Value) -> Result<Self, ConfigError> {
        let object = match value {
            serde_json::Value::Null => serde_json::Map::new(),
            serde_json::Value::Object(object) => object,
            value => {
                return Err(ConfigError::new(format!(
                    "expected object but got {}",
                    loose_json_text(&value)
                )));
            }
        };

        let url = match object.get("url") {
            None | Some(serde_json::Value::Null) => default_url(),
            Some(serde_json::Value::String(url)) => url.clone(),
            Some(value) => {
                return Err(ConfigError::new(format!(
                    "$.url expected string but got {}",
                    loose_json_text(value)
                )));
            }
        };
        let tool_loading = match object.get("toolLoading") {
            None | Some(serde_json::Value::Null) => ToolLoading::OnDemand,
            Some(serde_json::Value::String(value)) if value == "eager" => ToolLoading::Eager,
            Some(serde_json::Value::String(value)) if value == "on-demand" => ToolLoading::OnDemand,
            Some(value) => {
                return Err(ConfigError::new(format!(
                    "$.toolLoading expected \"eager\" | \"on-demand\" but got {}",
                    union_json_text(value)
                )));
            }
        };
        let extra = object
            .into_iter()
            .filter(|(key, _)| key != "url" && key != "toolLoading")
            .collect();
        Ok(Self {
            url,
            tool_loading,
            extra,
        })
    }
}

impl Serialize for Config {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;

        let mut map = serializer.serialize_map(Some(2 + self.extra.len()))?;
        map.serialize_entry("url", &self.url)?;
        map.serialize_entry("toolLoading", &self.tool_loading)?;
        for (key, value) in &self.extra {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Self::parse_json(value).map_err(serde::de::Error::custom)
    }
}

/// The only transport this connector registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpTransport {
    #[serde(rename = "streamable-http")]
    StreamableHttp,
}

/// OAuth settings supplied with the managed server registration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthRegistration {
    pub credential_key: String,
}

/// Exact entry object handed to `ctx.mcpManager.register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerRegistration {
    pub transport: McpTransport,
    pub url: String,
    pub oauth: McpOAuthRegistration,
    pub tool_loading: ToolLoading,
}

/// Build the managed server entry registered for the plugin's lifetime.
pub fn server_registration(config: &Config) -> McpServerRegistration {
    McpServerRegistration {
        transport: McpTransport::StreamableHttp,
        url: config.url.clone(),
        oauth: McpOAuthRegistration {
            credential_key: CREDENTIAL_KEY.into(),
        },
        tool_loading: config.tool_loading,
    }
}

/// Exact section object handed to `ctx.systemPrompt.section`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPromptSection {
    pub name: String,
    pub order: i64,
    pub text: String,
}

/// Build the naming-guidance section at the supplied central order.
pub fn system_prompt_section_at_order(order: i64) -> SystemPromptSection {
    SystemPromptSection {
        name: SERVER_NAME.into(),
        order,
        text: GUIDANCE.into(),
    }
}

/// Build the section at the current `MCP_SERVERS` order.
pub fn system_prompt_section() -> SystemPromptSection {
    system_prompt_section_at_order(MCP_SERVERS_SECTION_ORDER)
}

/// Exact registration object handed to `ctx.mcpAccounts.register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAccountRegistration {
    pub server: String,
    pub package_name: String,
    pub copy: &'static McpAccountCopy,
}

pub fn account_registration() -> McpAccountRegistration {
    McpAccountRegistration {
        server: SERVER_NAME.into(),
        package_name: PACKAGE_NAME.into(),
        copy: &COPY,
    }
}

/// Idempotent registration disposer matching the disposers returned by the
/// TypeScript registries. Clones refer to the same registration; the first
/// disposal runs the callback and later disposal is a no-op.
#[derive(Clone)]
pub struct EffectRegistration {
    disposer: Arc<Mutex<Option<Box<dyn FnOnce() + Send + 'static>>>>,
}

impl EffectRegistration {
    pub fn new(disposer: impl FnOnce() + Send + 'static) -> Self {
        Self {
            disposer: Arc::new(Mutex::new(Some(Box::new(disposer)))),
        }
    }

    pub fn dispose(&self) {
        let disposer = self
            .disposer
            .lock()
            .expect("registration disposer poisoned")
            .take();
        if let Some(disposer) = disposer {
            disposer();
        }
    }
}

impl Drop for EffectRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

impl fmt::Debug for EffectRegistration {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EffectRegistration")
            .finish_non_exhaustive()
    }
}

/// Prompt-section order names used by this connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptSectionOrderName {
    McpServers,
}

/// Narrow port of the MCP manager registration surface used by the plugin.
pub trait McpManagerPort: Send + Sync {
    fn register(
        &self,
        name: &str,
        registration: McpServerRegistration,
    ) -> Result<EffectRegistration, String>;
}

/// Narrow port of the system-prompt registry used by the plugin.
pub trait SystemPromptPort: Send + Sync {
    fn get_section_order(&self, name: PromptSectionOrderName) -> i64;
    fn section(&self, section: SystemPromptSection) -> Result<EffectRegistration, String>;
}

/// Narrow port of the optional MCP account registry used by the plugin.
pub trait McpAccountsPort: Send + Sync {
    fn register(&self, registration: McpAccountRegistration) -> Result<EffectRegistration, String>;
}

/// Service references available when the connector is applied.
pub struct LinearServices<'a> {
    pub mcp_manager: &'a dyn McpManagerPort,
    pub system_prompt: &'a dyn SystemPromptPort,
    /// `mcpAccounts` is deliberately optional in the source plugin. When it is
    /// absent here, use [`LinearActivation::attach_accounts`] once the registry
    /// becomes available; detach it again if that service is replaced.
    pub mcp_accounts: Option<&'a dyn McpAccountsPort>,
}

/// Which registration operation failed while applying or attaching the plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOperation {
    McpManagerRegister,
    SystemPromptSection,
    McpAccountsRegister,
}

/// Registration failure with the underlying registry diagnostic preserved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyError {
    pub operation: ApplyOperation,
    pub message: String,
}

impl ApplyError {
    fn new(operation: ApplyOperation, message: String) -> Self {
        Self { operation, message }
    }
}

impl fmt::Display for ApplyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ApplyError {}

/// Live Linear plugin registrations. Dropping the activation withdraws the
/// optional account first, then the prompt section, then the MCP server—the
/// reverse of registration order, matching Cordis effect teardown.
#[derive(Debug)]
pub struct LinearActivation {
    effects: Vec<EffectRegistration>,
    account: Option<EffectRegistration>,
    account_error: Option<ApplyError>,
}

impl LinearActivation {
    /// Attach the Plugins-page account while the optional account registry is
    /// running. Calling this again while already attached is idempotent. Like a
    /// failed Cordis dependency fiber, a failed account attachment remains
    /// failed for the rest of this activation instead of retrying silently.
    pub fn attach_accounts(&mut self, registry: &dyn McpAccountsPort) -> Result<(), ApplyError> {
        if self.account.is_some() {
            return Ok(());
        }
        if let Some(error) = &self.account_error {
            return Err(error.clone());
        }
        let registration = registry
            .register(account_registration())
            .map_err(|message| ApplyError::new(ApplyOperation::McpAccountsRegister, message));
        match registration {
            Ok(registration) => {
                self.account = Some(registration);
                Ok(())
            }
            Err(error) => {
                self.account_error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Withdraw the account registration. Integration calls this before
    /// replacing the account-registry service, after which `attach_accounts`
    /// may attach the replacement service if the prior attachment did not fail.
    pub fn detach_accounts(&mut self) {
        self.account = None;
    }

    pub fn has_account(&self) -> bool {
        self.account.is_some()
    }

    /// Failure of the independent `ctx.inject(['mcpAccounts'], …)` child
    /// activation, if account registration failed.
    pub fn account_error(&self) -> Option<&ApplyError> {
        self.account_error.as_ref()
    }
}

impl Drop for LinearActivation {
    fn drop(&mut self) {
        self.account = None;
        while let Some(effect) = self.effects.pop() {
            drop(effect);
        }
    }
}

/**
 * Register the Linear server, its naming guidance, and, when the account
 * registry is already running, its Plugins-page account.
 *
 * If prompt registration fails after server registration succeeded, the server
 * registration is rolled back before the error is returned, matching Cordis
 * disposal of effects acquired by a failed plugin activation. Account
 * registration belongs to the independent injected child activation: its
 * failure is retained on [`LinearActivation`] but does not withdraw the server
 * or prompt registration.
 */
pub fn apply(
    services: &LinearServices<'_>,
    config: &Config,
) -> Result<LinearActivation, ApplyError> {
    let mut effects = Vec::new();
    let server = services
        .mcp_manager
        .register(SERVER_NAME, server_registration(config))
        .map_err(|message| ApplyError::new(ApplyOperation::McpManagerRegister, message))?;
    effects.push(server);

    let order = services
        .system_prompt
        .get_section_order(PromptSectionOrderName::McpServers);
    let section = match services
        .system_prompt
        .section(system_prompt_section_at_order(order))
    {
        Ok(section) => section,
        Err(message) => {
            while let Some(effect) = effects.pop() {
                drop(effect);
            }
            return Err(ApplyError::new(
                ApplyOperation::SystemPromptSection,
                message,
            ));
        }
    };
    effects.push(section);

    let mut activation = LinearActivation {
        effects,
        account: None,
        account_error: None,
    };
    if let Some(accounts) = services.mcp_accounts {
        // `ctx.inject` starts an independent child fiber. Its failure is
        // observable through that fiber, not by failing the parent Linear
        // activation after the server and prompt have been registered.
        let _ = activation.attach_accounts(accounts);
    }
    Ok(activation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[test]
    fn config_defaults_match_the_typescript_schema() {
        let config = Config::parse_json(json!({})).unwrap();
        assert_eq!(config.url, "https://mcp.linear.app/mcp");
        assert_eq!(config.tool_loading, ToolLoading::OnDemand);
        assert_eq!(
            serde_json::to_value(config).unwrap(),
            json!({"url":"https://mcp.linear.app/mcp","toolLoading":"on-demand"})
        );
    }

    #[test]
    fn config_accepts_eager_and_rejects_unknown_loading() {
        let config =
            Config::parse_json(json!({"url":"https://loopback.invalid/mcp","toolLoading":"eager"}))
                .unwrap();
        assert_eq!(config.tool_loading, ToolLoading::Eager);
        assert_eq!(
            Config::parse_json(json!({"toolLoading":"automatic"}))
                .unwrap_err()
                .message,
            "$.toolLoading expected \"eager\" | \"on-demand\" but got \"automatic\""
        );
        assert_eq!(
            Config::parse_json(json!({"url":1})).unwrap_err().message,
            "$.url expected string but got 1"
        );
    }

    #[test]
    fn config_nulls_follow_schemastery_default_semantics() {
        assert_eq!(Config::parse_json(json!(null)).unwrap(), Config::default());
        assert_eq!(
            Config::parse_json(json!({"url":null,"toolLoading":null})).unwrap(),
            Config::default()
        );
        assert_eq!(
            serde_json::from_value::<Config>(json!(null)).unwrap(),
            Config::default()
        );
    }

    #[test]
    fn config_preserves_unknown_members_after_schema_owned_fields() {
        let config = Config::parse_json(
            json!({"z":1,"url":"https://loopback.invalid/mcp","a":{"nested":true},"toolLoading":"eager"}),
        )
        .unwrap();
        assert_eq!(
            config.extra,
            [
                ("z".to_string(), json!(1)),
                ("a".to_string(), json!({"nested":true}))
            ]
        );
        assert_eq!(
            serde_json::to_string(&config).unwrap(),
            "{\"url\":\"https://loopback.invalid/mcp\",\"toolLoading\":\"eager\",\"z\":1,\"a\":{\"nested\":true}}"
        );
    }

    #[test]
    fn config_issue_text_matches_schemastery_shapes() {
        assert_eq!(
            Config::parse_json(json!("x")).unwrap_err().message,
            "expected object but got x"
        );
        assert_eq!(
            Config::parse_json(json!([1])).unwrap_err().message,
            "expected object but got 1"
        );
        assert_eq!(
            Config::parse_json(json!({"url":[]})).unwrap_err().message,
            "$.url expected string but got "
        );
        assert_eq!(
            Config::parse_json(json!({"url":{}})).unwrap_err().message,
            "$.url expected string but got [object Object]"
        );
        assert_eq!(
            Config::parse_json(json!({"toolLoading":[1,"x",null,{"a":1}]}))
                .unwrap_err()
                .message,
            "$.toolLoading expected \"eager\" | \"on-demand\" but got [1,\"x\",null,{\"a\":1}]"
        );
    }

    #[test]
    fn server_registration_wire_shape_is_exact() {
        let registration = server_registration(&Config::default());
        assert_eq!(
            serde_json::to_value(registration).unwrap(),
            json!({
                "transport":"streamable-http",
                "url":"https://mcp.linear.app/mcp",
                "oauth":{"credentialKey":"mcp-client/linear"},
                "toolLoading":"on-demand"
            })
        );
    }

    #[test]
    fn prompt_section_preserves_name_order_and_guidance() {
        let section = system_prompt_section();
        assert_eq!(section.name, "linear");
        assert_eq!(section.order, 3100);
        assert_eq!(section.text, GUIDANCE);
    }

    #[test]
    fn copy_is_complete_and_verbatim_at_representative_leaves() {
        let leaves = [
            COPY.title,
            COPY.connect,
            COPY.activation.title,
            COPY.activation.body,
            COPY.detail.disconnected,
            COPY.detail.waiting_browser,
            COPY.detail.authorizing,
            COPY.detail.connecting,
            COPY.detail.connected,
            COPY.detail.rejected,
            COPY.detail.scope,
            COPY.sign_out.title,
            COPY.sign_out.body,
            COPY.notice.connected,
            COPY.notice.signed_out,
        ];
        for leaf in leaves {
            assert!(leaf.values().iter().all(|text| !text.is_empty()));
        }
        assert_eq!(COPY.title.text(Language::En), "Linear account");
        assert_eq!(COPY.title.text(Language::Zh), "Linear 账号");
        assert_eq!(COPY.connect.text(Language::Ja), "Linear を接続");
        assert_eq!(COPY.notice.connected.text(Language::Pt), "Linear conectado");
        assert_eq!(Language::from_code("fr"), Some(Language::Fr));
        assert_eq!(Language::from_code("fr-FR"), None);

        let serialized = serde_json::to_value(COPY).unwrap();
        assert_eq!(serialized["signOut"]["title"]["en"], "Sign out of Linear?");
        assert_eq!(
            serialized["detail"]["waitingBrowser"]["en"],
            "The Linear authorization page is open. Confirm in Linear, then come back here to see the result."
        );
        assert_eq!(
            serialized["notice"]["signedOut"]["en"],
            "Signed out of Linear"
        );
        assert!(serialized.get("sign_out").is_none());
        assert!(serialized["detail"].get("waiting_browser").is_none());
    }

    #[test]
    fn account_registration_wire_shape_is_exact() {
        let registration = serde_json::to_value(account_registration()).unwrap();
        assert_eq!(registration["server"], "linear");
        assert_eq!(registration["packageName"], PACKAGE_NAME);
        assert_eq!(registration["copy"]["title"]["zh"], "Linear 账号");
        assert_eq!(registration["copy"]["connect"]["en"], "Connect Linear");
        assert!(registration.get("package_name").is_none());
    }

    #[derive(Default)]
    struct Fixture {
        events: Arc<Mutex<Vec<String>>>,
        fail_server: bool,
        fail_prompt: bool,
        fail_account: bool,
    }

    impl Fixture {
        fn events(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
        fn record(&self, event: &str) {
            self.events.lock().unwrap().push(event.into());
        }
        fn disposable(&self, event: &'static str) -> EffectRegistration {
            let events = self.events.clone();
            EffectRegistration::new(move || {
                events.lock().unwrap().push(event.into());
            })
        }
    }

    impl McpManagerPort for Fixture {
        fn register(
            &self,
            name: &str,
            registration: McpServerRegistration,
        ) -> Result<EffectRegistration, String> {
            assert_eq!(name, SERVER_NAME);
            assert_eq!(registration.oauth.credential_key, CREDENTIAL_KEY);
            if self.fail_server {
                return Err("server \"linear\" is already configured or registered".into());
            }
            self.record("register:server");
            Ok(self.disposable("dispose:server"))
        }
    }

    impl SystemPromptPort for Fixture {
        fn get_section_order(&self, name: PromptSectionOrderName) -> i64 {
            assert_eq!(name, PromptSectionOrderName::McpServers);
            MCP_SERVERS_SECTION_ORDER
        }
        fn section(&self, section: SystemPromptSection) -> Result<EffectRegistration, String> {
            assert_eq!(section.text, GUIDANCE);
            if self.fail_prompt {
                return Err("prompt registry failed".into());
            }
            self.record("register:prompt");
            Ok(self.disposable("dispose:prompt"))
        }
    }

    impl McpAccountsPort for Fixture {
        fn register(
            &self,
            registration: McpAccountRegistration,
        ) -> Result<EffectRegistration, String> {
            assert_eq!(registration.server, SERVER_NAME);
            assert_eq!(registration.package_name, PACKAGE_NAME);
            assert_eq!(registration.copy.title.en, "Linear account");
            if self.fail_account {
                return Err("account registry failed".into());
            }
            self.record("register:account");
            Ok(self.disposable("dispose:account"))
        }
    }

    #[test]
    fn apply_registers_all_surfaces_and_disposes_in_reverse_order() {
        let fixture = Fixture::default();
        let services = LinearServices {
            mcp_manager: &fixture,
            system_prompt: &fixture,
            mcp_accounts: Some(&fixture),
        };
        let activation = apply(&services, &Config::default()).unwrap();
        assert!(activation.has_account());
        assert_eq!(
            fixture.events(),
            ["register:server", "register:prompt", "register:account"]
        );
        drop(activation);
        assert_eq!(
            fixture.events(),
            [
                "register:server",
                "register:prompt",
                "register:account",
                "dispose:account",
                "dispose:prompt",
                "dispose:server"
            ]
        );
    }

    #[test]
    fn account_registry_can_attach_after_apply_and_detach_for_service_replacement() {
        let fixture = Fixture::default();
        let services = LinearServices {
            mcp_manager: &fixture,
            system_prompt: &fixture,
            mcp_accounts: None,
        };
        let mut activation = apply(&services, &Config::default()).unwrap();
        assert!(!activation.has_account());
        activation.attach_accounts(&fixture).unwrap();
        activation.attach_accounts(&fixture).unwrap();
        assert_eq!(
            fixture.events(),
            ["register:server", "register:prompt", "register:account"]
        );
        activation.detach_accounts();
        assert!(!activation.has_account());
        activation.attach_accounts(&fixture).unwrap();
        assert_eq!(
            fixture.events(),
            [
                "register:server",
                "register:prompt",
                "register:account",
                "dispose:account",
                "register:account"
            ]
        );
    }

    #[test]
    fn account_failure_is_independent_and_does_not_retry_within_activation() {
        let fixture = Fixture {
            fail_account: true,
            ..Fixture::default()
        };
        let services = LinearServices {
            mcp_manager: &fixture,
            system_prompt: &fixture,
            mcp_accounts: Some(&fixture),
        };
        let mut activation = apply(&services, &Config::default()).unwrap();
        assert!(!activation.has_account());
        let error = activation.account_error().unwrap().clone();
        assert_eq!(error.operation, ApplyOperation::McpAccountsRegister);
        assert_eq!(error.message, "account registry failed");
        assert_eq!(activation.attach_accounts(&fixture).unwrap_err(), error);
        activation.detach_accounts();
        assert_eq!(activation.attach_accounts(&fixture).unwrap_err(), error);
        drop(activation);
        assert_eq!(
            fixture.events(),
            [
                "register:server",
                "register:prompt",
                "dispose:prompt",
                "dispose:server"
            ]
        );
    }

    #[test]
    fn server_failure_prevents_prompt_and_account_registration() {
        let fixture = Fixture {
            fail_server: true,
            ..Fixture::default()
        };
        let services = LinearServices {
            mcp_manager: &fixture,
            system_prompt: &fixture,
            mcp_accounts: Some(&fixture),
        };
        let error = apply(&services, &Config::default()).unwrap_err();
        assert_eq!(error.operation, ApplyOperation::McpManagerRegister);
        assert_eq!(
            error.message,
            "server \"linear\" is already configured or registered"
        );
        assert!(fixture.events().is_empty());
    }

    #[test]
    fn prompt_failure_rolls_back_server_registration() {
        let fixture = Fixture {
            fail_prompt: true,
            ..Fixture::default()
        };
        let services = LinearServices {
            mcp_manager: &fixture,
            system_prompt: &fixture,
            mcp_accounts: None,
        };
        let error = apply(&services, &Config::default()).unwrap_err();
        assert_eq!(error.operation, ApplyOperation::SystemPromptSection);
        assert_eq!(error.message, "prompt registry failed");
        assert_eq!(fixture.events(), ["register:server", "dispose:server"]);
    }

    #[test]
    fn registration_disposer_is_idempotent_across_clones() {
        let events = Arc::new(Mutex::new(0usize));
        let count = events.clone();
        let registration = EffectRegistration::new(move || {
            *count.lock().unwrap() += 1;
        });
        let clone = registration.clone();
        registration.dispose();
        clone.dispose();
        drop(registration);
        drop(clone);
        assert_eq!(*events.lock().unwrap(), 1);
    }
}
