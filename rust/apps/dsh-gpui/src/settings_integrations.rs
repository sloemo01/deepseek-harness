//! Host Remote adapters for settings-owned feature controllers.
//!
//! These adapters preserve generated positional arguments and Remote error
//! codes/details. Secret values are never represented here; credential writes
//! and redacted account/model metadata use the owning endpoints directly.

use std::rc::Rc;

use async_trait::async_trait;
use dsh_client_ui_agent_preset::units::u154b::remote::{
    AgentPresetsRemote, SettingsRemote as AgentPresetSettingsRemote,
};
use dsh_client_ui_agent_preset::units::u154b::types::{
    AgentPresetDocument, AgentPresetRoster, RemoteError,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{HostBridge, HostRpcError};

fn remote_error(error: HostRpcError) -> RemoteError {
    RemoteError {
        code: error.code,
        message: error.message,
        details: error.details,
    }
}

fn wire_result_invalid(message: impl Into<String>) -> RemoteError {
    RemoteError {
        code: "gateway/result-invalid".into(),
        message: message.into(),
        details: json!({}),
    }
}

fn decode<T: DeserializeOwned>(value: Value, method: &str) -> Result<T, RemoteError> {
    serde_json::from_value(value).map_err(|error| RemoteError {
        code: "gateway/result-invalid".into(),
        message: format!("{method} returned an invalid result: {error}"),
        details: json!({}),
    })
}

/// `remote.agentPresets` over the authenticated positional Host transport.
#[derive(Clone)]
pub(crate) struct NativeAgentPresetsRemote {
    bridge: HostBridge,
}

impl NativeAgentPresetsRemote {
    pub(crate) fn new(bridge: HostBridge) -> Rc<Self> {
        Rc::new(Self { bridge })
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: &'static str,
        args: Value,
    ) -> Result<T, RemoteError> {
        let value = self
            .bridge
            .rpc_local_object(method, args)
            .await
            .map_err(remote_error)?;
        decode(value, method)
    }
}

#[async_trait(?Send)]
impl AgentPresetsRemote for NativeAgentPresetsRemote {
    async fn list(&self) -> Result<AgentPresetRoster, RemoteError> {
        let roster: AgentPresetRoster = self.call("agentPresets/list", json!({})).await?;
        if roster.presets.len() > 256 {
            return Err(wire_result_invalid(
                "agentPresets/list exceeded the shell roster memory budget",
            ));
        }
        if roster.presets.iter().any(|row| {
            row.id.len() > 512
                || row.name.as_ref().is_some_and(|text| text.len() > 4096)
                || row
                    .description
                    .as_ref()
                    .is_some_and(|text| text.len() > 8192)
                || row.broken.as_ref().is_some_and(|text| text.len() > 8192)
        }) {
            return Err(wire_result_invalid(
                "agentPresets/list exceeded the shell text memory budget",
            ));
        }
        Ok(roster)
    }

    async fn read(&self, id: &str) -> Result<AgentPresetDocument, RemoteError> {
        let document: AgentPresetDocument = self
            .call("agentPresets/read", json!({ "agentPreset": id }))
            .await?;
        if document.content.len() > 256 * 1024 {
            return Err(wire_result_invalid(
                "agentPresets/read exceeded the shell composition memory budget",
            ));
        }
        Ok(document)
    }

    async fn select(
        &self,
        session_id: &dsh_client_ui_agent_preset::units::u154b::types::SessionId,
        agent_preset: &str,
    ) -> Result<String, RemoteError> {
        self.call(
            "agentPresets/select",
            json!({ "agent": session_id.as_str(), "agentPreset": agent_preset }),
        )
        .await
    }
}

/// `remote.settings.update` for the preset registry. Arguments use their
/// generated wire field names; the revision is omitted only when unfenced. The
/// successful namespace view carries the next revision; the sink keeps the
/// config-form snapshot current because this shell has no settings event stream.
#[derive(Clone)]
pub(crate) struct NativeSettingsUpdateRemote {
    bridge: HostBridge,
    revision_sink: Rc<dyn Fn(&str, u64)>,
}

impl NativeSettingsUpdateRemote {
    pub(crate) fn new(bridge: HostBridge, revision_sink: Rc<dyn Fn(&str, u64)>) -> Rc<Self> {
        Rc::new(Self {
            bridge,
            revision_sink,
        })
    }
}

#[async_trait(?Send)]
impl AgentPresetSettingsRemote for NativeSettingsUpdateRemote {
    async fn update(
        &self,
        namespace: &str,
        patch: Value,
        expected_revision: Option<u64>,
    ) -> Result<Value, RemoteError> {
        let mut args = json!({ "ns": namespace, "patch": patch });
        if let Some(revision) = expected_revision {
            args["expectedRevision"] = json!(revision);
        }
        let value = self
            .bridge
            .rpc_local_object("settings/update", args)
            .await
            .map_err(remote_error)?;
        if let Some(revision) = value.get("revision").and_then(Value::as_u64) {
            (self.revision_sink)(namespace, revision);
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_error_preserves_code_message_and_details() {
        let error = remote_error(HostRpcError {
            code: "settings/conflict".into(),
            message: "revision changed".into(),
            details: json!({"ns":"agent-preset-registry","expected":7,"actual":8}),
        });
        assert_eq!(error.code, "settings/conflict");
        assert_eq!(error.message, "revision changed");
        assert_eq!(error.details["actual"], 8);
    }
}

// -----------------------------------------------------------------------------
// Models settings host

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use dsh_client_ui_settings::units::u155a::SettingsSchemaService;
use dsh_client_ui_settings_models::units::u155c::{
    ConfigurableProvider, CredentialInfo, DiscoveredModel, ModelDiscoveryRequest, ModelsReadHost,
    ModelsWriteHost, RegisteredProvider, RemoteAnswer, RemoteRefusal, SettingsMirrorSnapshot,
    SettingsNamespaceView, SettingsPathOp, SettingsSchemaOperations,
};
use dsh_prelude::anyhow::{Result as AnyhowResult, anyhow};

fn refusal(error: HostRpcError) -> RemoteRefusal {
    RemoteRefusal {
        code: error.code,
        message: error.message,
    }
}

const REMOTE_JSON_NODE_BUDGET: usize = 20_000;
const REMOTE_JSON_TEXT_BUDGET: usize = 2 * 1024 * 1024;

fn json_within_budget(value: &Value, nodes: &mut usize, text: &mut usize) -> bool {
    *nodes = nodes.saturating_add(1);
    if *nodes > REMOTE_JSON_NODE_BUDGET {
        return false;
    }
    match value {
        Value::String(text_value) => {
            *text = text.saturating_add(text_value.len());
            *text <= REMOTE_JSON_TEXT_BUDGET
        }
        Value::Array(values) => values
            .iter()
            .all(|value| json_within_budget(value, nodes, text)),
        Value::Object(object) => object
            .values()
            .all(|value| json_within_budget(value, nodes, text)),
        _ => true,
    }
}

fn enforce_remote_json_budget(value: &Value, method: &str) -> AnyhowResult<()> {
    let mut nodes = 0;
    let mut text = 0;
    if json_within_budget(value, &mut nodes, &mut text) {
        Ok(())
    } else {
        Err(anyhow!(
            "{method} exceeded the shell settings memory budget"
        ))
    }
}

async fn models_rpc<T: DeserializeOwned>(
    bridge: &HostBridge,
    method: &'static str,
    args: Vec<Value>,
) -> RemoteAnswer<T> {
    let Some(backend) = bridge.backend.clone() else {
        return Err(anyhow!("desktop backend is unavailable"));
    };
    let task = bridge
        .runtime
        .spawn(async move { crate::host_rpc_typed(&backend, method, args).await });
    let value = task
        .await
        .map_err(|error| anyhow!("Host task failed: {error}"))?;
    let value = match value {
        Ok(value) => value,
        Err(error) => return Ok(Err(refusal(error))),
    };
    enforce_remote_json_budget(&value, method)?;
    serde_json::from_value(value)
        .map_err(|error| anyhow!("{method} returned an invalid result: {error}"))
        .map(Ok)
}

/// Shared redacted settings mirror and Models Host facade. Credential literals
/// cross only the write endpoints; reads receive the redacted `CredentialInfo`.
pub(crate) struct NativeModelsHost {
    bridge: HostBridge,
    settings: Arc<RwLock<SettingsMirrorSnapshot>>,
}

impl NativeModelsHost {
    pub(crate) fn new(bridge: HostBridge) -> Arc<Self> {
        Arc::new(Self {
            bridge,
            settings: Arc::new(RwLock::new(SettingsMirrorSnapshot::default())),
        })
    }
}

#[async_trait::async_trait]
impl ModelsReadHost for NativeModelsHost {
    async fn list_providers(&self) -> RemoteAnswer<Vec<RegisteredProvider>> {
        models_rpc(&self.bridge, "llm/listProviders", Vec::new()).await
    }

    async fn list_configurable_providers(&self) -> RemoteAnswer<Vec<ConfigurableProvider>> {
        models_rpc(&self.bridge, "llm/listConfigurableProviders", Vec::new()).await
    }

    async fn ensure_settings(&self) -> AnyhowResult<()> {
        let Some(backend) = self.bridge.backend.clone() else {
            return Err(anyhow!("desktop backend is unavailable"));
        };
        let task = self.bridge.runtime.spawn(async move {
            crate::host_rpc_typed(&backend, "settings/describe", Vec::new()).await
        });
        let result = task
            .await
            .map_err(|error| anyhow!("Host task failed: {error}"))?
            .map_err(|error| anyhow!(error.message))
            .and_then(|value| {
                serde_json::from_value(value)
                    .map_err(|error| anyhow!("settings/describe invalid: {error}"))
            });
        let mut mirror = self.settings.write().unwrap();
        match result {
            Ok(view) => {
                mirror.view = Some(view);
                mirror.error = None;
                Ok(())
            }
            Err(error) => {
                mirror.error = Some(error.to_string());
                Err(error)
            }
        }
    }

    fn settings_snapshot(&self) -> SettingsMirrorSnapshot {
        self.settings.read().unwrap().clone()
    }

    async fn account_catalog_available(&self) -> RemoteAnswer<bool> {
        let value: Value =
            match models_rpc(&self.bridge, "session/modelCatalog", Vec::new()).await? {
                Ok(value) => value,
                Err(error) => return Ok(Err(error)),
            };
        Ok(Ok(value
            .get("groups")
            .and_then(Value::as_array)
            .is_some_and(|groups| {
                groups.iter().any(|group| {
                    group.get("id").and_then(Value::as_str) == Some("deepseek-account")
                        && group
                            .get("models")
                            .and_then(Value::as_array)
                            .is_some_and(|models| !models.is_empty())
                })
            })))
    }

    async fn describe_credentials(
        &self,
        refs: &[String],
    ) -> RemoteAnswer<HashMap<String, CredentialInfo>> {
        models_rpc(&self.bridge, "credentials/describe", vec![json!(refs)]).await
    }
}

#[async_trait::async_trait]
impl ModelsWriteHost for NativeModelsHost {
    async fn set_credential(&self, reference: &str, literal: &str) -> RemoteAnswer<()> {
        models_rpc(
            &self.bridge,
            "credentials/set",
            vec![json!(reference), json!(literal)],
        )
        .await
    }

    async fn unset_credential(&self, reference: &str) -> RemoteAnswer<()> {
        models_rpc(&self.bridge, "credentials/unset", vec![json!(reference)]).await
    }

    async fn mutate(
        &self,
        ns: &str,
        ops: &[SettingsPathOp],
        expected_revision: Option<u64>,
    ) -> RemoteAnswer<SettingsNamespaceView> {
        let mut args = vec![json!(ns), json!(ops)];
        if let Some(revision) = expected_revision {
            args.push(json!(revision));
        }
        models_rpc(&self.bridge, "settings/mutate", args).await
    }

    async fn discover_models(
        &self,
        ns: &str,
        request: ModelDiscoveryRequest,
    ) -> RemoteAnswer<Vec<DiscoveredModel>> {
        models_rpc(
            &self.bridge,
            "llm/discoverModels",
            vec![json!(ns), json!(request)],
        )
        .await
    }
}

/// Schema adapter exposing the rehydrated introspection shape the Models store
/// consumes while delegating validation semantics to the settings schema service.
pub(crate) struct NativeSettingsSchema;

impl NativeSettingsSchema {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self)
    }

    fn resolve_schema(
        value: &Value,
        refs: Option<&serde_json::Map<String, Value>>,
        depth: usize,
    ) -> Value {
        if depth > 64 {
            return json!({"type":"invalid-recursive-schema"});
        }
        if let Some(index) = value
            .as_u64()
            .map(|n| n.to_string())
            .or_else(|| value.as_str().map(str::to_owned))
        {
            if !value.is_object() {
                if let Some(node) = refs.and_then(|refs| refs.get(&index)) {
                    return Self::resolve_schema(node, refs, depth + 1);
                }
            }
        }
        match value {
            Value::Object(object) => {
                if let Some(envelope_refs) = object.get("refs").and_then(Value::as_object) {
                    if let Some(uid) = object.get("uid") {
                        return Self::resolve_schema(uid, Some(envelope_refs), depth + 1);
                    }
                }
                Value::Object(
                    object
                        .iter()
                        .map(|(key, value)| {
                            (key.clone(), Self::resolve_schema(value, refs, depth + 1))
                        })
                        .collect(),
                )
            }
            Value::Array(values) => Value::Array(
                values
                    .iter()
                    .map(|value| Self::resolve_schema(value, refs, depth + 1))
                    .collect(),
            ),
            scalar => scalar.clone(),
        }
    }

    fn schema_child<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
        match node.get("type").and_then(Value::as_str)? {
            "object" => node.get("dict")?.get(key),
            "dict" | "array" => node.get("inner"),
            _ => None,
        }
    }

    fn json_child<'a>(root: &'a Value, key: &str) -> Option<&'a Value> {
        match root {
            Value::Object(object) => object.get(key),
            Value::Array(values) => key
                .parse::<usize>()
                .ok()
                .and_then(|index| values.get(index)),
            _ => None,
        }
    }

    fn set_json_path(root: &Value, path: &[String], value: Option<Value>) -> AnyhowResult<Value> {
        if path.is_empty() {
            return Ok(value.unwrap_or(Value::Null));
        }
        let mut out = root.clone();
        if !out.is_object() {
            out = json!({});
        }
        let key = &path[0];
        if path.len() == 1 {
            if let Value::Object(object) = &mut out {
                if let Some(value) = value {
                    object.insert(key.clone(), value);
                } else {
                    object.remove(key);
                }
            }
            return Ok(out);
        }
        let child = Self::json_child(&out, key)
            .cloned()
            .unwrap_or_else(|| json!({}));
        let next = Self::set_json_path(&child, &path[1..], value)?;
        if let Value::Object(object) = &mut out {
            object.insert(key.clone(), next);
        }
        Ok(out)
    }
}

impl SettingsSchemaOperations for NativeSettingsSchema {
    fn rehydrate(&self, serialized: &Value) -> Value {
        Self::resolve_schema(serialized, None, 0)
    }

    fn validate(&self, schema: &Value, draft: &Value) -> Option<String> {
        let service = SettingsSchemaService::default();
        service
            .rehydrate(schema)
            .and_then(|schema| service.validate(&schema, draft))
            .err()
    }

    fn node_at_path<'a>(&self, root: &'a Value, path: &[&str]) -> Option<&'a Value> {
        path.iter()
            .try_fold(root, |node, key| Self::schema_child(node, key))
    }

    fn get_path<'a>(&self, root: &'a Value, path: &[String]) -> Option<&'a Value> {
        path.iter()
            .try_fold(root, |node, key| Self::json_child(node, key))
    }

    fn has_path(&self, root: &Value, path: &[String]) -> bool {
        self.get_path(root, path).is_some()
    }

    fn set_path(&self, root: &Value, path: &[String], value: Value) -> AnyhowResult<Value> {
        Self::set_json_path(root, path, Some(value))
    }

    fn delete_path(&self, root: &Value, path: &[String]) -> AnyhowResult<Value> {
        if path.is_empty() {
            return Err(anyhow!("cannot delete the settings root"));
        }
        Self::set_json_path(root, path, None)
    }
}
