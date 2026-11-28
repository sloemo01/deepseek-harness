use std::collections::HashMap;

use dsh_prelude::{
    anyhow::Result,
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::Value,
};

/// Redacted credential lookup result; never carries the literal.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CredentialInfo {
    pub configured: bool,
    pub writable: bool,
    pub source: Option<String>,
    pub masked: Option<String>,
}

/// The adapter-owned authentication path used when no credential ref is configured.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct NativeAuth {
    pub env: Vec<String>,
    pub oauth: bool,
}

/// Live route identity and presentation name from the adapter registry.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct RegisteredProvider {
    pub id: String,
    pub name: String,
}

/// One configurable-provider declaration, whether active or dormant.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ConfigurableProvider {
    pub provider: String,
    pub display_name: String,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
    pub declared: Option<bool>,
    #[serde(rename = "defaultBaseURL")]
    pub default_base_url: Option<String>,
    #[serde(rename = "baseURLEnv")]
    pub base_url_env: Option<Vec<String>>,
    pub native_auth: Option<NativeAuth>,
    pub error: Option<String>,
}

/// One redacted setting's presence, not its value.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SettingsSecret {
    pub path: Vec<String>,
    pub set: bool,
}

fn present_value<'de, D: dsh_prelude::serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// A redacted revision of one live settings namespace.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsNamespaceView {
    pub auto_generate: bool,
    pub ns: String,
    pub schema: Value,
    pub value: Value,
    #[serde(default, deserialize_with = "present_value")]
    pub base: Option<Value>,
    #[serde(default, deserialize_with = "present_value")]
    pub user: Option<Value>,
    pub applies: SettingsApplication,
    pub secrets: Vec<SettingsSecret>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SettingsApplication {
    Live,
}

/// Mirror answer held across failed background refreshes.
#[derive(Clone, Debug, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SettingsDescription {
    pub writable: bool,
    pub has_document: bool,
    pub namespaces: Vec<SettingsNamespaceView>,
}

#[derive(Clone, Debug, Default)]
pub struct SettingsMirrorSnapshot {
    pub view: Option<SettingsDescription>,
    pub error: Option<String>,
}

/// Ordered, revision-fenced edits of the stored subtree, never the resolved view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "op", rename_all = "lowercase")]
pub enum SettingsPathOp {
    Set { path: Vec<String>, value: Value },
    Unset { path: Vec<String> },
}

/// Recursively diff one stored object subtree against an edited object draft.
/// Nested objects produce leaf writes while scalar/list replacement remains atomic,
/// matching the oracle editor's minimal `settings.mutate` contract.
pub fn provider_path_ops(
    base: &[String],
    before: Option<&Value>,
    after: &Value,
) -> Vec<SettingsPathOp> {
    let empty = dsh_prelude::serde_json::Map::new();
    let previous = before.and_then(Value::as_object).unwrap_or(&empty);
    let mut ops = Vec::new();
    let Some(current) = after.as_object() else {
        return ops;
    };
    for (key, value) in current {
        let prior = before.and_then(|before| before.as_object()?.get(key));
        if prior == Some(value) {
            continue;
        }
        let mut path = base.to_vec();
        path.push(key.clone());
        if value.is_object() && prior.is_none_or(|prior| prior.is_object()) {
            ops.extend(provider_path_ops(&path, prior, value));
        } else {
            ops.push(SettingsPathOp::Set {
                path,
                value: value.clone(),
            });
        }
    }
    for key in previous.keys() {
        if !current.contains_key(key) {
            let mut path = base.to_vec();
            path.push(key.clone());
            ops.push(SettingsPathOp::Unset { path });
        }
    }
    ops
}

/// Unstored draft interrogation; deliberately not Debug to avoid exposing the key.
#[derive(Default, Serialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelDiscoveryRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(rename = "baseURL", skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
}

/// Optional endpoint facts are preserved in provider order.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DiscoveredModel {
    pub id: String,
    pub name: Option<String>,
    pub context_window: Option<f64>,
    pub max_tokens: Option<f64>,
    pub input_modalities: Option<Vec<String>>,
}

/// Host refusal, distinct from a transport failure (the outer Result).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRefusal {
    pub code: String,
    pub message: String,
}

pub type RemoteAnswer<T> = Result<Result<T, RemoteRefusal>>;

/// Read-only adapter for the shared settings mirror and Host reads used by Models.
#[async_trait]
pub trait ModelsReadHost: Send + Sync {
    async fn list_providers(&self) -> RemoteAnswer<Vec<RegisteredProvider>>;
    async fn list_configurable_providers(&self) -> RemoteAnswer<Vec<ConfigurableProvider>>;
    async fn ensure_settings(&self) -> Result<()>;
    fn settings_snapshot(&self) -> SettingsMirrorSnapshot;
    /// True only for a nonempty deepseek-account group in session.modelCatalog.
    async fn account_catalog_available(&self) -> RemoteAnswer<bool>;
    /// Receives at most 64 distinct credential refs, in first-use order.
    async fn describe_credentials(
        &self,
        refs: &[String],
    ) -> RemoteAnswer<HashMap<String, CredentialInfo>>;
}

/// Host mutations; implementations must not persist or log a draft discovery key.
#[async_trait]
pub trait ModelsWriteHost: Send + Sync {
    async fn set_credential(&self, reference: &str, literal: &str) -> RemoteAnswer<()>;
    async fn unset_credential(&self, reference: &str) -> RemoteAnswer<()>;
    async fn mutate(
        &self,
        ns: &str,
        ops: &[SettingsPathOp],
        expected_revision: Option<u64>,
    ) -> RemoteAnswer<SettingsNamespaceView>;
    async fn discover_models(
        &self,
        ns: &str,
        request: ModelDiscoveryRequest,
    ) -> RemoteAnswer<Vec<DiscoveredModel>>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum SettingsWriteOutcome {
    Written(Box<SettingsNamespaceView>),
    Conflict(String),
    Refused(String),
}

#[derive(Debug, PartialEq)]
pub enum ModelDiscoveryOutcome {
    Found(Vec<DiscoveredModel>),
    Refused(String),
}

/// Context-free write callbacks for the page and its editors.
pub struct ModelsOperations<H>(pub H);

impl<H: ModelsWriteHost> ModelsOperations<H> {
    pub async fn store_credential(&self, reference: &str, literal: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .set_credential(reference, literal)
            .await?
            .err()
            .map(|e| e.message))
    }

    pub async fn remove_credential(&self, reference: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .unset_credential(reference)
            .await?
            .err()
            .map(|e| e.message))
    }

    pub async fn write_settings(
        &self,
        ns: &str,
        ops: &[SettingsPathOp],
        revision: Option<u64>,
    ) -> Result<SettingsWriteOutcome> {
        Ok(match self.0.mutate(ns, ops, revision).await? {
            Ok(view) => SettingsWriteOutcome::Written(Box::new(view)),
            Err(error) if error.code == "settings/conflict" => {
                SettingsWriteOutcome::Conflict(error.message)
            }
            Err(error) => SettingsWriteOutcome::Refused(error.message),
        })
    }

    pub async fn discover_models(
        &self,
        ns: &str,
        request: ModelDiscoveryRequest,
    ) -> Result<ModelDiscoveryOutcome> {
        Ok(match self.0.discover_models(ns, request).await? {
            Ok(models) => ModelDiscoveryOutcome::Found(models),
            Err(error) => ModelDiscoveryOutcome::Refused(error.message),
        })
    }
}

/// Settings-owned callbacks for rehydration, validation and immutable draft path operations.
pub trait SettingsSchemaOperations: Send + Sync {
    fn rehydrate(&self, serialized: &Value) -> Value;
    fn validate(&self, schema: &Value, draft: &Value) -> Option<String>;
    fn node_at_path<'a>(&self, root: &'a Value, path: &[&str]) -> Option<&'a Value>;
    fn get_path<'a>(&self, root: &'a Value, path: &[String]) -> Option<&'a Value>;
    fn has_path(&self, root: &Value, path: &[String]) -> bool;
    fn set_path(&self, root: &Value, path: &[String], value: Value) -> Result<Value>;
    fn delete_path(&self, root: &Value, path: &[String]) -> Result<Value>;
}
