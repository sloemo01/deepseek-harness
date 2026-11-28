//! Notion connector plugin migration unit.
//!
//! Port of `packages/connector/notion/src/index.ts` and `locales.ts`: the
//! hosted MCP server registration, model-visible naming guidance, Plugins-page
//! account registration, and every shipped localization.

pub mod locales;
pub mod registration;

pub use locales::{
    ActivationCopy, COPY, DetailCopy, McpAccountCopy, NoticeCopy, ShippedText, SignOutCopy,
};
pub use registration::{
    ApplyError, CREDENTIAL_KEY, Config, GUIDANCE, INJECT, MCP_SERVERS_ORDER, MCP_SERVERS_ORDER_KEY,
    McpAccountRegistration, McpAccountsInjector, McpManagerRegistry, McpServerRegistration,
    NotionMount, NotionServices, OAuthRegistration, PACKAGE_NAME, PLUGIN_NAME,
    RegistrationDisposer, SERVER_NAME, SystemPromptRegistry, SystemPromptSection, ToolLoading,
    Transport, account_registration, apply, server_registration, system_prompt_section,
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Events(Mutex<Vec<String>>);
    impl Events {
        fn push(&self, event: impl Into<String>) {
            self.0.lock().unwrap().push(event.into());
        }
        fn snapshot(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }

    struct FakeManager {
        events: Arc<Events>,
    }
    impl McpManagerRegistry for FakeManager {
        fn register_server(
            &self,
            name: &str,
            registration: McpServerRegistration,
        ) -> Result<registration::RegistrationDisposer, ApplyError> {
            assert_eq!(name, SERVER_NAME);
            assert_eq!(registration.oauth.credential_key, CREDENTIAL_KEY);
            self.events.push("register server");
            let events = self.events.clone();
            Ok(Box::new(move || events.push("dispose server")))
        }
    }

    struct FakePrompt {
        events: Arc<Events>,
        fail: bool,
    }
    impl SystemPromptRegistry for FakePrompt {
        fn get_section_order(&self, key: &str) -> f64 {
            self.events.push(format!("order {key}"));
            MCP_SERVERS_ORDER
        }
        fn register_section(
            &self,
            section: SystemPromptSection,
        ) -> Result<registration::RegistrationDisposer, ApplyError> {
            if self.fail {
                self.events.push("reject section");
                return Err(ApplyError::new("systemPrompt.section", "duplicate section"));
            }
            assert_eq!(section.name, SERVER_NAME);
            assert_eq!(section.order, MCP_SERVERS_ORDER);
            assert_eq!(section.text, GUIDANCE);
            self.events.push("register section");
            let events = self.events.clone();
            Ok(Box::new(move || events.push("dispose section")))
        }
    }

    struct FakeAccounts {
        events: Arc<Events>,
    }
    impl McpAccountsInjector for FakeAccounts {
        fn inject_account(
            &self,
            registration: McpAccountRegistration,
        ) -> Result<registration::RegistrationDisposer, ApplyError> {
            assert_eq!(registration.server, SERVER_NAME);
            assert_eq!(registration.package_name, PACKAGE_NAME);
            assert_eq!(registration.copy, COPY);
            self.events.push("inject account");
            let events = self.events.clone();
            Ok(Box::new(move || events.push("dispose account")))
        }
    }

    struct FakeServices {
        manager: FakeManager,
        prompt: FakePrompt,
        accounts: FakeAccounts,
    }
    impl NotionServices for FakeServices {
        fn mcp_manager(&self) -> &dyn McpManagerRegistry {
            &self.manager
        }
        fn system_prompt(&self) -> &dyn SystemPromptRegistry {
            &self.prompt
        }
        fn mcp_accounts_injector(&self) -> &dyn McpAccountsInjector {
            &self.accounts
        }
    }

    fn fixture(prompt_fails: bool) -> (Arc<Events>, FakeServices) {
        let events = Arc::new(Events::default());
        (
            events.clone(),
            FakeServices {
                manager: FakeManager {
                    events: events.clone(),
                },
                prompt: FakePrompt {
                    events: events.clone(),
                    fail: prompt_fails,
                },
                accounts: FakeAccounts {
                    events: events.clone(),
                },
            },
        )
    }

    #[test]
    fn config_defaults_match_schema_and_wire_names() {
        let config: Config = serde_json::from_value(json!({})).unwrap();
        assert_eq!(config.url, "https://mcp.notion.com/mcp");
        assert_eq!(config.tool_loading, ToolLoading::OnDemand);
        assert_eq!(
            serde_json::to_value(config).unwrap(),
            json!({"url":"https://mcp.notion.com/mcp","toolLoading":"on-demand"})
        );
        assert!(serde_json::from_value::<Config>(json!({"toolLoading":"later"})).is_err());
    }

    #[test]
    fn server_registration_wire_shape_is_exact() {
        let registration = server_registration(&Config::default());
        assert_eq!(
            serde_json::to_value(registration).unwrap(),
            json!({
                "transport":"streamable-http",
                "url":"https://mcp.notion.com/mcp",
                "oauth":{"credentialKey":"mcp-client/notion"},
                "toolLoading":"on-demand"
            })
        );
    }

    #[test]
    fn apply_registers_in_oracle_order_and_disposes_in_reverse() {
        let (events, services) = fixture(false);
        let mut mount = apply(&services, &Config::default()).unwrap();
        assert_eq!(
            events.snapshot(),
            [
                "register server",
                "order MCP_SERVERS",
                "register section",
                "inject account"
            ]
        );
        mount.dispose();
        assert_eq!(
            events.snapshot()[4..],
            ["dispose account", "dispose section", "dispose server"]
        );
    }

    #[test]
    fn prompt_failure_rolls_back_server_before_returning() {
        let (events, services) = fixture(true);
        let error = apply(&services, &Config::default()).unwrap_err();
        assert_eq!(error.operation, "systemPrompt.section");
        assert_eq!(
            events.snapshot(),
            [
                "register server",
                "order MCP_SERVERS",
                "reject section",
                "dispose server"
            ]
        );
    }

    #[test]
    fn account_copy_wire_shape_uses_oracle_camel_case() {
        let value = serde_json::to_value(account_registration()).unwrap();
        assert_eq!(value["server"], json!("notion"));
        assert_eq!(value["packageName"], json!("@deepseek-ai/dsh-notion"));
        assert!(value["copy"]["detail"]["waitingBrowser"].is_object());
        assert!(value["copy"]["signOut"]["title"].is_object());
        assert!(value["copy"]["notice"]["signedOut"].is_object());
    }

    #[test]
    fn loader_identity_and_guidance_match_oracle() {
        assert_eq!(PLUGIN_NAME, "notion");
        assert_eq!(INJECT, ["mcpManager", "systemPrompt"]);
        assert!(GUIDANCE.contains("Notion 插件 in Chinese"));
        assert!(GUIDANCE.ends_with("Notion plugin page in Plugins."));
    }
}
