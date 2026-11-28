//! Tencent Meeting CLI account connector registration contract.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROVIDER: &str = "tencent-meeting";
pub const PACKAGE_NAME: &str = "@deepseek-ai/dsh-tencent-meeting";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_command")]
    pub command: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}
fn default_command() -> String {
    "wemeet".into()
}
fn default_timeout() -> u64 {
    10_000
}
impl Default for Config {
    fn default() -> Self {
        Self {
            command: default_command(),
            timeout_ms: default_timeout(),
        }
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("tencent-meeting: command must be non-empty".into());
        }
        if self.timeout_ms == 0 {
            return Err("tencent-meeting: timeoutMs must be positive".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountIdentity {
    pub id: String,
    pub display_name: Option<String>,
    pub organization: Option<String>,
}

pub fn project_identity(value: &Value) -> Option<AccountIdentity> {
    let object = value.as_object()?;
    let id = ["id", "userId", "openId", "unionId", "email"]
        .iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))?;
    Some(AccountIdentity {
        id: id.into(),
        display_name: ["name", "displayName", "userName"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str))
            .map(str::to_string),
        organization: ["org", "organization", "tenant", "company"]
            .iter()
            .find_map(|key| object.get(*key).and_then(Value::as_str))
            .map(str::to_string),
    })
}

pub const MODEL_GUIDANCE: &str = "Use Tencent Meeting account tools only after confirming the user wants meeting data or scheduling.";
