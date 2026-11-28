//! Client test-runtime access, remote, locale, and synced-config support.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_prelude::serde_json::Value as JsonValue;

/// Access decision used by file-upload and reading-mark test doubles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessDecision {
    Allow,
    Deny(String),
}

/// Fail-loud access stub: methods not explicitly configured report the operation.
#[derive(Debug, Default)]
pub struct AccessStub {
    rules: HashMap<String, AccessDecision>,
}

impl AccessStub {
    pub fn allow(&mut self, operation: impl Into<String>) {
        self.rules.insert(operation.into(), AccessDecision::Allow);
    }
    pub fn deny(&mut self, operation: impl Into<String>, message: impl Into<String>) {
        self.rules
            .insert(operation.into(), AccessDecision::Deny(message.into()));
    }
    pub fn check(&self, operation: &str) -> Result<(), String> {
        match self.rules.get(operation) {
            Some(AccessDecision::Allow) => Ok(()),
            Some(AccessDecision::Deny(message)) => Err(message.clone()),
            None => Err(format!("test access stub has no rule for {operation}")),
        }
    }
}

/// Remote carrier facts available to client runtime tests.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientRemoteFacts {
    pub connected: bool,
    pub endpoint: String,
    pub protocol_version: Option<u32>,
}

/// Browser-safe locale environment normalization. Empty values are absent; case is canonicalized.
pub fn normalize_locale_environment(
    language: Option<&str>,
    locale: Option<&str>,
) -> Option<String> {
    let raw = language.or(locale)?.trim();
    if raw.is_empty() {
        return None;
    }
    let mut parts = raw
        .replace('_', "-")
        .split('-')
        .map(str::to_string)
        .collect::<Vec<_>>();
    if parts.is_empty() || parts[0].is_empty() {
        return None;
    }
    parts[0] = parts[0].to_ascii_lowercase();
    for part in parts.iter_mut().skip(1) {
        if part.len() == 2 {
            *part = part.to_ascii_uppercase();
        }
    }
    Some(parts.join("-"))
}

/// Process-wide test locale snapshot, restorable through explicit cloning.
pub fn locale_env_snapshot() -> HashMap<String, String> {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|key| {
            std::env::var(key)
                .ok()
                .map(|value| ((*key).to_string(), value))
        })
        .collect()
}

/// Synchronized client configuration with synchronous read/write consistency.
#[derive(Clone, Default)]
pub struct SyncedConfig {
    value: Arc<RwLock<JsonValue>>,
}

impl SyncedConfig {
    pub fn new(value: JsonValue) -> Self {
        Self {
            value: Arc::new(RwLock::new(value)),
        }
    }
    pub fn get(&self) -> JsonValue {
        self.value.read().unwrap().clone()
    }
    pub fn replace(&self, value: JsonValue) -> JsonValue {
        std::mem::replace(&mut *self.value.write().unwrap(), value)
    }
    pub fn update(&self, update: impl FnOnce(&mut JsonValue)) {
        update(&mut *self.value.write().unwrap())
    }
}

/// Runtime assembly configuration for feature specs; production machinery is
/// mounted by integration owners, while these facts remain test-owned and explicit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientTestRuntimeOptions {
    pub locale: String,
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    #[test]
    fn access_defaults_fail_loud() {
        let mut access = AccessStub::default();
        assert!(access.check("upload").unwrap_err().contains("no rule"));
        access.allow("upload");
        assert!(access.check("upload").is_ok());
    }
    #[test]
    fn locale_normalizes_case() {
        assert_eq!(
            normalize_locale_environment(Some("ZH_cn"), None).as_deref(),
            Some("zh-CN")
        );
    }
    #[test]
    fn synced_config_reads_latest_write() {
        let config = SyncedConfig::new(json!({"a":1}));
        config.update(|v| v["b"] = json!(2));
        assert_eq!(config.get()["b"], 2);
    }
}
