//! Remote Models settings facades for the native shell.
//!
//! The adapter translates GPUI-local trait calls into the same typed Host RPC
//! namespaces used by the browser settings page. Secret values only travel in
//! credential set and endpoint-discovery requests; no read path retains one.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use dsh_client_ui_settings_models::units::{
    u150a::{DiscoveryOutcome, ModelListHost, ModelListReply},
    u155b::{
        CustomProviderHost, DiscoveredModel as EditorDiscoveredModel, DiscoveryRequest,
        ModelsReply, NewProviderProfile, ProviderWrite,
    },
    u155c::{
        ConfigurableProvider, CredentialInfo, ModelDiscoveryRequest, ModelsReadHost,
        ModelsSettingsStore, ModelsWriteHost, NativeSettingsSchemaOperations, RegisteredProvider,
        RemoteAnswer, RemoteRefusal, SettingsDescription, SettingsMirrorSnapshot,
        SettingsNamespaceView, SettingsPathOp,
    },
};
use dsh_client_ui_workspace::units::u163a::text_search::{SearchKeys, TextSearchIndex};
use futures::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::{HostBridge, HostRpcError, host_rpc_typed};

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

fn enforce_remote_json_budget(value: &Value, method: &str) -> dsh_prelude::anyhow::Result<()> {
    let mut nodes = 0;
    let mut text = 0;
    if json_within_budget(value, &mut nodes, &mut text) {
        Ok(())
    } else {
        Err(dsh_prelude::anyhow::anyhow!(
            "{method} exceeded the shell settings memory budget"
        ))
    }
}

fn fold_settings_answer(
    mirror: &mut SettingsMirrorSnapshot,
    answer: RemoteAnswer<SettingsDescription>,
) {
    match answer {
        Ok(Ok(view)) => {
            mirror.view = Some(view);
            mirror.error = None;
        }
        Ok(Err(refusal)) => {
            mirror.error = Some(refusal.message);
        }
        Err(error) => {
            mirror.error = Some(error.to_string());
        }
    }
}

/// Shared mirror and RPC access used by the Models store and editor cards.
pub struct NativeModelsHost {
    bridge: HostBridge,
    mirror: Arc<Mutex<SettingsMirrorSnapshot>>,
}

impl Clone for NativeModelsHost {
    fn clone(&self) -> Self {
        Self {
            bridge: self.bridge.clone(),
            mirror: self.mirror.clone(),
        }
    }
}

impl NativeModelsHost {
    pub fn new(bridge: HostBridge) -> Self {
        Self {
            bridge,
            mirror: Arc::new(Mutex::new(SettingsMirrorSnapshot::default())),
        }
    }

    async fn rpc<T: DeserializeOwned>(
        &self,
        method: &'static str,
        args: Vec<Value>,
    ) -> RemoteAnswer<T> {
        let Some(backend) = self.bridge.backend.clone() else {
            return Err(dsh_prelude::anyhow::anyhow!(
                "desktop backend is unavailable"
            ));
        };
        let task = self
            .bridge
            .runtime
            .spawn(async move { host_rpc_typed(&backend, method, args).await });
        let value = task
            .await
            .map_err(|error| dsh_prelude::anyhow::anyhow!("Host task failed: {error}"))?;
        let value = match value {
            Ok(value) => value,
            Err(error) => return Ok(Err(refusal(error))),
        };
        enforce_remote_json_budget(&value, method)?;
        Ok(Ok(serde_json::from_value(value).map_err(|error| {
            dsh_prelude::anyhow::anyhow!("invalid response for {method}: {error}")
        })?))
    }

    async fn rpc_unit(&self, method: &'static str, args: Vec<Value>) -> RemoteAnswer<()> {
        self.rpc::<Value>(method, args)
            .await
            .map(|answer| answer.map(|_| ()))
    }
}

#[async_trait]
impl ModelsReadHost for NativeModelsHost {
    async fn list_providers(&self) -> RemoteAnswer<Vec<RegisteredProvider>> {
        self.rpc("llm/listProviders", Vec::new()).await
    }

    async fn list_configurable_providers(&self) -> RemoteAnswer<Vec<ConfigurableProvider>> {
        self.rpc("llm/listConfigurableProviders", Vec::new()).await
    }

    async fn ensure_settings(&self) -> dsh_prelude::anyhow::Result<()> {
        let answer: RemoteAnswer<SettingsDescription> =
            self.rpc("settings/describe", Vec::new()).await;
        fold_settings_answer(&mut self.mirror.lock().unwrap(), answer);
        Ok(())
    }

    fn settings_snapshot(&self) -> SettingsMirrorSnapshot {
        self.mirror.lock().unwrap().clone()
    }

    async fn account_catalog_available(&self) -> RemoteAnswer<bool> {
        self.rpc::<Value>("session/modelCatalog", Vec::new())
            .await
            .map(|answer| {
                answer.map(|catalog| {
                    catalog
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
                        })
                })
            })
    }

    async fn describe_credentials(
        &self,
        refs: &[String],
    ) -> RemoteAnswer<HashMap<String, CredentialInfo>> {
        self.rpc("credentials/describe", vec![json!(refs)]).await
    }
}

#[async_trait]
impl ModelsWriteHost for NativeModelsHost {
    async fn set_credential(&self, reference: &str, literal: &str) -> RemoteAnswer<()> {
        self.rpc_unit("credentials/set", vec![json!(reference), json!(literal)])
            .await
    }

    async fn unset_credential(&self, reference: &str) -> RemoteAnswer<()> {
        self.rpc_unit("credentials/unset", vec![json!(reference)])
            .await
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
        self.rpc("settings/mutate", args).await
    }

    async fn discover_models(
        &self,
        ns: &str,
        request: ModelDiscoveryRequest,
    ) -> RemoteAnswer<Vec<dsh_client_ui_settings_models::units::u155c::DiscoveredModel>> {
        self.rpc("llm/discoverModels", vec![json!(ns), json!(request)])
            .await
    }
}

fn refresh_loaded(store: &Arc<ModelsSettingsStore>) {
    if let Some(load) = store.refresh_if_loaded() {
        tokio::spawn(load.refresh);
    }
}

fn remote_mux_url(base_url: &str) -> String {
    let mut url = format!("{}/api/remote.mux", base_url.trim_end_matches('/'));
    if let Some(rest) = url.strip_prefix("https://") {
        url = format!("wss://{rest}");
    } else if let Some(rest) = url.strip_prefix("http://") {
        url = format!("ws://{rest}");
    }
    url
}

fn is_model_invalidation(event: &str) -> bool {
    matches!(
        event,
        "settings/document-updated"
            | "credentials/record-updated"
            | "credentials/reference-updated"
            | "llm/adapters-updated"
    )
}

async fn event_connection(
    backend: &Arc<dsh_host::supervisor::BackendController<dsh_host::supervisor::ProcessBackend>>,
    store: &Arc<ModelsSettingsStore>,
) -> Result<(), String> {
    let ready = super::host_ready(backend)
        .await
        .map_err(|error| error.message)?;
    let base_url = ready.url;
    let request = tokio_tungstenite::tungstenite::http::Request::builder()
        .uri(remote_mux_url(&base_url))
        .header("cookie", ready.authentication_cookie)
        .header("origin", base_url)
        .body(())
        .map_err(|error| format!("remote events request failed: {error}"))?;
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|error| format!("remote events transport failed: {error}"))?;
    let (mut writer, mut reader) = socket.split();
    let stream_id = uuid::Uuid::new_v4().to_string();
    writer
        .send(Message::Text(
            json!({
                "type": "open",
                "streamId": stream_id,
                "endpoint": "$events",
                "payload": { "args": {} },
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|error| format!("remote events open failed: {error}"))?;
    while let Some(message) = reader.next().await {
        let message = message.map_err(|error| format!("remote events receive failed: {error}"))?;
        let Message::Text(text) = message else {
            if matches!(message, Message::Close(_)) {
                break;
            }
            continue;
        };
        let frame: Value = serde_json::from_str(&text)
            .map_err(|error| format!("remote events frame is invalid: {error}"))?;
        match frame.get("type").and_then(Value::as_str) {
            Some("item") => {
                let value = frame.get("value").cloned().unwrap_or(Value::Null);
                match value.get("type").and_then(Value::as_str) {
                    Some("ready") => {
                        // A ready event is the native connection/reset boundary: the Host
                        // listener set is attached before this frame, so reloading now cannot
                        // miss an incremental invalidation.
                        refresh_loaded(store);
                    }
                    Some("emit") => {
                        if value
                            .get("event")
                            .and_then(Value::as_str)
                            .is_some_and(is_model_invalidation)
                        {
                            refresh_loaded(store);
                        }
                    }
                    _ => {}
                }
            }
            Some("error") => {
                return Err(frame
                    .get("error")
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("remote events stream failed")
                    .to_owned());
            }
            Some("end") => return Err("remote events stream ended".into()),
            _ => {}
        }
    }
    Err("remote events carrier disconnected".into())
}

async fn invalidation_loop(
    backend: Arc<dsh_host::supervisor::BackendController<dsh_host::supervisor::ProcessBackend>>,
    store: std::sync::Weak<ModelsSettingsStore>,
) {
    let store_weak = store.clone();
    let mut failures = 0u32;
    loop {
        let Some(store) = store.upgrade() else {
            break;
        };
        let result = event_connection(&backend, &store).await;
        drop(store);
        if store_weak.upgrade().is_none() {
            break;
        }
        let _ = result;
        failures = failures.saturating_add(1).min(5);
        let delay = std::time::Duration::from_millis(500 * u64::from(failures));
        tokio::time::sleep(delay).await;
    }
}

fn spawn_invalidation_bridge(bridge: &HostBridge, store: &Arc<ModelsSettingsStore>) {
    let Some(backend) = bridge.backend.clone() else {
        return;
    };
    let weak = Arc::downgrade(store);
    bridge
        .runtime
        .spawn(async move { invalidation_loop(backend, weak).await });
}

fn editor_candidate(
    model: dsh_client_ui_settings_models::units::u155c::DiscoveredModel,
) -> EditorDiscoveredModel {
    EditorDiscoveredModel {
        id: model.id,
        name: model.name,
        context_window: model.context_window.map(|value| value as u64),
        max_tokens: model.max_tokens.map(|value| value as u64),
        input_modalities: model.input_modalities,
    }
}

fn fuzzy_indices(candidates: &[EditorDiscoveredModel], query: &str) -> Vec<usize> {
    // Candidate rows are positional indices so the ranked hits still refer to the
    // caller's original vector. Keys mirror `ModelListEditor`: readable ids and
    // display names are fuzzy keys, with no opaque substring-only key.
    let positions: Vec<usize> = (0..candidates.len()).collect();
    let index = TextSearchIndex::new(positions, |position| {
        let candidate = &candidates[*position];
        SearchKeys {
            fuzzy: vec![
                candidate.id.clone(),
                candidate.name.clone().unwrap_or_default(),
            ],
            substring: Vec::new(),
        }
    });
    index.search(query)
}

impl CustomProviderHost for NativeModelsHost {
    fn is_http_url(&self, value: &str) -> bool {
        reqwest::Url::parse(value)
            .map(|url| matches!(url.scheme(), "http" | "https"))
            .unwrap_or(false)
    }

    fn write_profile(
        &self,
        namespace: &str,
        path: [&str; 2],
        profile: NewProviderProfile,
        revision: u64,
    ) -> ModelsReply<ProviderWrite> {
        let host = self.clone();
        let namespace = namespace.to_owned();
        let path = path.map(str::to_owned).to_vec();
        Box::pin(async move {
            let op = SettingsPathOp::Set {
                path,
                value: serde_json::to_value(profile).unwrap_or(Value::Null),
            };
            match <Self as ModelsWriteHost>::mutate(&host, &namespace, &[op], Some(revision)).await
            {
                Ok(Ok(_)) => ProviderWrite::Written,
                Ok(Err(RemoteRefusal { code, message })) if code == "settings/conflict" => {
                    let _ = message;
                    ProviderWrite::Conflict
                }
                Ok(Err(RemoteRefusal { message, .. })) => ProviderWrite::Refused(message),
                Err(error) => ProviderWrite::Refused(error.to_string()),
            }
        })
    }

    fn store_credential(
        &self,
        reference: String,
        value: String,
    ) -> ModelsReply<Result<(), String>> {
        let host = self.clone();
        Box::pin(async move {
            match <Self as ModelsWriteHost>::set_credential(&host, &reference, &value).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => Err(error.message),
                Err(error) => Err(error.to_string()),
            }
        })
    }

    fn discover(
        &self,
        namespace: &str,
        request: DiscoveryRequest,
    ) -> ModelsReply<Result<Vec<EditorDiscoveredModel>, String>> {
        let host = self.clone();
        let namespace = namespace.to_owned();
        Box::pin(async move {
            let request = ModelDiscoveryRequest {
                provider: None,
                base_url: Some(request.base_url),
                api: Some(request.api),
                api_key: request.api_key,
            };
            match <Self as ModelsWriteHost>::discover_models(&host, &namespace, request).await {
                Ok(Ok(models)) => Ok(models.into_iter().map(editor_candidate).collect()),
                Ok(Err(error)) => Err(error.message),
                Err(error) => Err(error.to_string()),
            }
        })
    }

    fn search_candidates(&self, candidates: &[EditorDiscoveredModel], query: &str) -> Vec<usize> {
        if query.is_empty() {
            (0..candidates.len()).collect()
        } else {
            fuzzy_indices(candidates, query)
        }
    }
}

impl ModelListHost for NativeModelsHost {
    fn discover_models(
        &self,
        settings_ns: &str,
        request: ModelDiscoveryRequest,
    ) -> ModelListReply<DiscoveryOutcome> {
        let host = self.clone();
        let settings_ns = settings_ns.to_owned();
        Box::pin(async move {
            match <Self as ModelsWriteHost>::discover_models(&host, &settings_ns, request).await {
                Ok(Ok(models)) => DiscoveryOutcome::Found(models),
                Ok(Err(error)) => DiscoveryOutcome::Refused(error.message),
                Err(error) => DiscoveryOutcome::Failed(error.to_string()),
            }
        })
    }

    fn search_candidates(
        &self,
        candidates: &[dsh_client_ui_settings_models::units::u155c::DiscoveredModel],
        query: &str,
    ) -> Vec<usize> {
        let converted: Vec<_> = candidates.iter().cloned().map(editor_candidate).collect();
        fuzzy_indices(&converted, query)
    }
}

/// Build the read/write facades and joined store consumed by the GPUI section.
pub fn build_models_store(
    bridge: HostBridge,
) -> (
    Arc<ModelsSettingsStore>,
    Arc<NativeModelsHost>,
    std::rc::Rc<NativeModelsHost>,
) {
    let host = Arc::new(NativeModelsHost::new(bridge));
    let store = ModelsSettingsStore::new(
        host.clone(),
        Arc::new(NativeSettingsSchemaOperations::default()),
    );
    let custom = std::rc::Rc::new(NativeModelsHost {
        bridge: host.bridge.clone(),
        mirror: host.mirror.clone(),
    });
    spawn_invalidation_bridge(&host.bridge, &store);
    (store, host, custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description() -> SettingsDescription {
        SettingsDescription {
            writable: true,
            has_document: true,
            namespaces: Vec::new(),
        }
    }

    #[test]
    fn settings_describe_failures_settle_the_mirror_and_retain_last_good_view() {
        let mut mirror = SettingsMirrorSnapshot::default();
        fold_settings_answer(
            &mut mirror,
            Ok(Err(RemoteRefusal {
                code: "settings/unavailable".into(),
                message: "settings refused".into(),
            })),
        );
        assert!(mirror.view.is_none());
        assert_eq!(mirror.error.as_deref(), Some("settings refused"));

        fold_settings_answer(&mut mirror, Ok(Ok(description())));
        assert!(mirror.view.is_some());
        assert!(mirror.error.is_none());

        fold_settings_answer(
            &mut mirror,
            Err(dsh_prelude::anyhow::anyhow!("connection lost")),
        );
        assert!(mirror.view.is_some());
        assert_eq!(mirror.error.as_deref(), Some("connection lost"));
    }

    #[test]
    fn remote_json_budget_rejects_oversized_payloads() {
        assert!(enforce_remote_json_budget(&json!({"ok": true}), "test/ok").is_ok());
        assert!(
            enforce_remote_json_budget(&json!("x".repeat(2 * 1024 * 1024 + 1)), "test/large")
                .is_err()
        );
    }
}
