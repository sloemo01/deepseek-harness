//! Hosted MCP connector registration contract.
use serde::{Deserialize, Serialize};

pub const SERVER_NAME: &str = "tencent-docs";
pub const CREDENTIAL_KEY: &str = "mcp-client/tencent-docs";
pub const GUIDANCE: &str = "Tools named `mcp__tencent-docs__*` come from the Tencent Docs plugin. In user-facing replies, call it the Tencent Docs plugin (腾讯文档插件 in Chinese), not MCP. If no `mcp__tencent-docs__*` tool appears in your tool list, Tencent Docs is not connected yet; ask the user to connect it on the Tencent Docs plugin page in Plugins.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ToolLoading {
    #[default]
    OnDemand,
    Eager,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_url")]
    pub url: String,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerRegistration {
    pub transport: String,
    pub url: String,
    pub oauth_credential_key: String,
    pub tool_loading: ToolLoading,
}
pub fn server_registration(config: &Config) -> McpServerRegistration {
    McpServerRegistration {
        transport: "streamable-http".into(),
        url: config.url.clone(),
        oauth_credential_key: CREDENTIAL_KEY.into(),
        tool_loading: config.tool_loading,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemPromptSection {
    pub name: String,
    pub text: &'static str,
}
pub fn system_prompt_section() -> SystemPromptSection {
    SystemPromptSection {
        name: SERVER_NAME.into(),
        text: GUIDANCE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_is_stable() {
        let registration = server_registration(&Config::default());
        assert_eq!(registration.transport, "streamable-http");
        assert_eq!(registration.oauth_credential_key, CREDENTIAL_KEY);
    }
}
