//! Native Models settings section.
//!
//! The visual row/catalog controls come from `dsh-client-ui-settings-models`;
//! this module owns the desktop Host bridge, settings-schema adapter, provider
//! editor state machine, and the section composition that the TypeScript oracle
//! distributes across Cordis slots.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use dsh_client_ui_settings_models::units::u150a::{
    self as model_list, ModelListEvent, ModelListOptions, ProbeTarget,
};
use dsh_client_ui_settings_models::units::u155b::{
    self as deepseek_editor, ApiKeyField, CatalogOptions, CustomProviderCard, CustomProviderEvent,
    CustomProviderHost, CustomProviderOptions, DeepSeekModelsEditor, DiscoveryRequest, FieldChange,
    FieldInput, InputField, ModelDraft, ModelFailure, ModelsCopy, NewProviderProfile,
    ProviderWrite, RetryKind, RetryNode, RetryPolicyEditor, RetrySchemaValidator, validate_models,
    validate_reasoning,
};
use dsh_client_ui_settings_models::units::u155c::{
    self as projection, ConfigurableProvider, CredentialInfo, ModelDiscoveryRequest, NativeAuth,
    RegisteredProvider, SettingsDescription, SettingsNamespaceView, SettingsPathOp,
    SettingsSchemaOperations, api_key_failure, derive_key_ref, join_provider_directory,
    protocol_choices, protocol_needs_key, protocol_reasoning_levels, provider_usable,
    reasoning_level_choices,
};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, Context, Div, Entity, EventEmitter, FocusHandle, MouseButton, Render, SharedString,
    Subscription, Window,
};
use dsh_ui_prelude::serde_json::{Map, Value, json};
use dsh_ui_prelude::{ActiveTheme, div, icon, metrics::radius, px};

use crate::{HostBridge, HostRpcError};

const PI_AI: &str = "llm-pi-ai";
const DEEPSEEK: &str = "llm-deepseek";
const ACCOUNT: &str = "deepseek-account";
const PROBE_ROUTE: &str = "\0probe";

#[derive(Clone)]
struct NativeHost {
    bridge: HostBridge,
}

impl NativeHost {
    async fn rpc(&self, method: &'static str, args: Vec<Value>) -> Result<Value, HostRpcError> {
        self.bridge.rpc_local(method, args).await
    }
}

/// Settings-schema service port. Schemastery serializes object graphs as a
/// uid/ref envelope; rehydration expands the graph into ordinary JSON nodes
/// because the native editors need synchronous, cheap traversal only.
struct NativeSchemaOps;

impl NativeSchemaOps {
    fn resolve_schema(value: &Value, refs: Option<&Map<String, Value>>, depth: usize) -> Value {
        if depth > 128 {
            return value.clone();
        }
        if let Some(object) = value.as_object() {
            if let (Some(uid), Some(refs)) = (
                object.get("uid").and_then(Value::as_u64),
                refs.or_else(|| object.get("refs").and_then(Value::as_object)),
            ) {
                if object.contains_key("refs") {
                    let key = uid.to_string();
                    if let Some(node) = refs.get(&key) {
                        return Self::resolve_schema(node, Some(refs), depth + 1);
                    }
                } else if object.len() == 1 {
                    let key = uid.to_string();
                    if let Some(node) = refs.get(&key) {
                        return Self::resolve_schema(node, Some(refs), depth + 1);
                    }
                }
            }
            let local_refs = object
                .get("refs")
                .and_then(Value::as_object)
                .or_else(|| refs);
            let mut out = Map::new();
            for (key, child) in object {
                if key == "refs" {
                    continue;
                }
                out.insert(
                    key.clone(),
                    match key.as_str() {
                        "dict" => Value::Object(
                            child
                                .as_object()
                                .map(|dict| {
                                    dict.iter()
                                        .map(|(name, node)| {
                                            (
                                                name.clone(),
                                                Self::resolve_schema(node, local_refs, depth + 1),
                                            )
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                        ),
                        "list" => Value::Array(
                            child
                                .as_array()
                                .map(|items| {
                                    items
                                        .iter()
                                        .map(|node| {
                                            Self::resolve_schema(node, local_refs, depth + 1)
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                        ),
                        "inner" | "sKey" if child.is_number() => {
                            if let Some(refs) = local_refs {
                                child
                                    .as_u64()
                                    .and_then(|uid| refs.get(&uid.to_string()))
                                    .map(|node| Self::resolve_schema(node, Some(refs), depth + 1))
                                    .unwrap_or_else(|| child.clone())
                            } else {
                                child.clone()
                            }
                        }
                        _ => Self::resolve_schema(child, local_refs, depth + 1),
                    },
                );
            }
            return Value::Object(out);
        }
        if let (Some(uid), Some(refs)) = (value.as_u64(), refs) {
            if let Some(node) = refs.get(&uid.to_string()) {
                return Self::resolve_schema(node, Some(refs), depth + 1);
            }
        }
        value.clone()
    }
}

fn get_path<'a>(value: &'a Value, path: &[String]) -> Option<&'a Value> {
    let mut current = value;
    for key in path {
        if let Some(array) = current.as_array() {
            current = array.get(key.parse::<usize>().ok()?)?;
        } else {
            current = current.as_object()?.get(key)?;
        }
    }
    Some(current)
}

fn has_path(value: &Value, path: &[String]) -> bool {
    if path.is_empty() {
        return !value.is_null();
    }
    let Some(parent) = get_path(value, &path[..path.len() - 1]) else {
        return false;
    };
    let key = &path[path.len() - 1];
    if let Some(array) = parent.as_array() {
        key.parse::<usize>().is_ok_and(|index| index < array.len())
    } else {
        parent
            .as_object()
            .is_some_and(|object| object.contains_key(key))
    }
}

fn clone_container(container: Option<&Value>, next_key: &str) -> Value {
    match container {
        Some(Value::Object(object)) => Value::Object(object.clone()),
        Some(Value::Array(array)) => Value::Array(array.clone()),
        _ if next_key.parse::<usize>().is_ok() => json!([]),
        _ => json!({}),
    }
}

fn mutate_path(
    root: &Value,
    path: &[String],
    value: Option<Value>,
    delete_missing_ok: bool,
) -> Result<Value, String> {
    if path.is_empty() {
        return Err("settings path operation needs a non-empty path".into());
    }
    fn write(
        target: &mut Value,
        path: &[String],
        value: Option<Value>,
        delete_missing_ok: bool,
    ) -> Result<(), String> {
        if path.len() == 1 {
            let key = &path[0];
            if let Some(array) = target.as_array_mut() {
                let index = key
                    .parse::<usize>()
                    .map_err(|_| format!("invalid array index {key}"))?;
                if value.is_some() {
                    if index > array.len() {
                        return Err(format!("array index {index} is out of range"));
                    }
                    if index == array.len() {
                        array.push(value.expect("checked"));
                    } else {
                        array[index] = value.expect("checked");
                    }
                } else if index < array.len() {
                    array.remove(index);
                } else if !delete_missing_ok {
                    return Err(format!("array index {index} is absent"));
                }
                return Ok(());
            }
            let object = target
                .as_object_mut()
                .ok_or("settings path parent is not an object")?;
            if let Some(value) = value {
                object.insert(key.clone(), value);
            } else {
                object.remove(key);
            }
            return Ok(());
        }
        let key = &path[0];
        let next_key = &path[1];
        if let Some(array) = target.as_array_mut() {
            let index = key
                .parse::<usize>()
                .map_err(|_| format!("invalid array index {key}"))?;
            if index >= array.len() {
                array.resize_with(index + 1, || Value::Null);
            }
            if array[index].is_null() {
                array[index] = clone_container(None, next_key);
            }
            return write(&mut array[index], &path[1..], value, delete_missing_ok);
        }
        let object = target
            .as_object_mut()
            .ok_or("settings path parent is not an object")?;
        let child = object
            .entry(key.clone())
            .or_insert_with(|| clone_container(None, next_key));
        if child.is_null() {
            *child = clone_container(None, next_key);
        }
        write(child, &path[1..], value, delete_missing_ok)
    }
    let mut result = root.clone();
    if result.is_null() {
        result = if path[0].parse::<usize>().is_ok() {
            json!([])
        } else {
            json!({})
        };
    }
    write(&mut result, path, value, delete_missing_ok)?;
    Ok(result)
}

fn validate_node(schema: &Value, draft: &Value, path: &str) -> Result<(), String> {
    let kind = schema.get("type").and_then(Value::as_str).unwrap_or("any");
    let meta = schema.get("meta");
    if draft.is_null() {
        if meta
            .and_then(|meta| meta.get("required"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            return Err(format!("missing required value at {path}"));
        }
        let mut current = schema;
        let mut fallback = meta.and_then(|meta| meta.get("default"));
        while fallback.is_none_or(Value::is_null)
            && current.get("type").and_then(Value::as_str) == Some("intersect")
        {
            let Some(next) = current
                .get("list")
                .and_then(Value::as_array)
                .and_then(|list| list.first())
            else {
                break;
            };
            current = next;
            fallback = current.get("meta").and_then(|meta| meta.get("default"));
        }
        if fallback.is_none_or(Value::is_null) {
            return Ok(());
        }
        return validate_node(schema, fallback.unwrap_or(&Value::Null), path);
    }
    match kind {
        "any" | "lazy" => Ok(()),
        "const" => {
            if schema.get("value") == Some(draft) {
                Ok(())
            } else {
                Err(format!("invalid constant at {path}"))
            }
        }
        "string" => {
            if draft.as_str().is_some() {
                Ok(())
            } else {
                Err(format!("expected string at {path}"))
            }
        }
        "number" => {
            let Some(number) = draft.as_f64() else {
                return Err(format!("expected number at {path}"));
            };
            if let Some(min) = meta.and_then(|m| m.get("min")).and_then(Value::as_f64)
                && number < min
            {
                return Err(format!("number below minimum at {path}"));
            }
            if let Some(max) = meta.and_then(|m| m.get("max")).and_then(Value::as_f64)
                && number > max
            {
                return Err(format!("number above maximum at {path}"));
            }
            if meta.and_then(|m| m.get("step")).and_then(Value::as_f64) == Some(1.)
                && number.fract() != 0.
            {
                return Err(format!("expected integer at {path}"));
            }
            Ok(())
        }
        "boolean" => {
            if draft.is_boolean() {
                Ok(())
            } else {
                Err(format!("expected boolean at {path}"))
            }
        }
        "object" => {
            let Some(object) = draft.as_object() else {
                return Err(format!("expected object at {path}"));
            };
            if let Some(dict) = schema.get("dict").and_then(Value::as_object) {
                for (key, child) in dict {
                    let value = object.get(key).unwrap_or(&Value::Null);
                    validate_node(child, value, &format!("{path}.{key}"))?;
                }
            }
            Ok(())
        }
        "dict" => {
            let Some(object) = draft.as_object() else {
                return Err(format!("expected dict at {path}"));
            };
            if let Some(inner) = schema.get("inner") {
                for (key, value) in object {
                    validate_node(inner, value, &format!("{path}.{key}"))?;
                }
            }
            Ok(())
        }
        "array" => {
            let Some(array) = draft.as_array() else {
                return Err(format!("expected array at {path}"));
            };
            if let Some(min) = meta.and_then(|m| m.get("min")).and_then(Value::as_u64)
                && array.len() < min as usize
            {
                return Err(format!("array below minimum length at {path}"));
            }
            if let Some(inner) = schema.get("inner") {
                for (index, value) in array.iter().enumerate() {
                    validate_node(inner, value, &format!("{path}.{index}"))?;
                }
            }
            Ok(())
        }
        "tuple" => {
            let Some(array) = draft.as_array() else {
                return Err(format!("expected tuple at {path}"));
            };
            if let Some(items) = schema.get("list").and_then(Value::as_array) {
                for (index, (child, value)) in items.iter().zip(array).enumerate() {
                    validate_node(child, value, &format!("{path}.{index}"))?;
                }
            }
            Ok(())
        }
        "union" => {
            let choices = schema
                .get("list")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if choices
                .iter()
                .any(|choice| validate_node(choice, draft, path).is_ok())
            {
                Ok(())
            } else {
                Err(format!("no union variant accepts value at {path}"))
            }
        }
        "intersect" => {
            if let Some(choices) = schema.get("list").and_then(Value::as_array) {
                for choice in choices {
                    validate_node(choice, draft, path)?;
                }
            }
            Ok(())
        }
        "transform" => schema
            .get("inner")
            .map_or(Ok(()), |inner| validate_node(inner, draft, path)),
        _ => Ok(()),
    }
}

impl SettingsSchemaOperations for NativeSchemaOps {
    fn rehydrate(&self, serialized: &Value) -> Value {
        Self::resolve_schema(serialized, None, 0)
    }

    fn validate(&self, schema: &Value, draft: &Value) -> Option<String> {
        validate_node(schema, draft, "$").err()
    }

    fn node_at_path<'a>(&self, root: &'a Value, path: &[&str]) -> Option<&'a Value> {
        let mut node = root;
        for key in path {
            match node.get("type").and_then(Value::as_str) {
                Some("object") => node = node.get("dict")?.as_object()?.get(*key)?,
                Some("dict") | Some("array") => node = node.get("inner")?,
                _ => return None,
            }
        }
        Some(node)
    }

    fn get_path<'a>(&self, root: &'a Value, path: &[String]) -> Option<&'a Value> {
        get_path(root, path)
    }

    fn has_path(&self, root: &Value, path: &[String]) -> bool {
        has_path(root, path)
    }

    fn set_path(
        &self,
        root: &Value,
        path: &[String],
        value: Value,
    ) -> dsh_ui_prelude::anyhow::Result<Value> {
        mutate_path(root, path, Some(value), true).map_err(dsh_ui_prelude::anyhow::Error::msg)
    }

    fn delete_path(&self, root: &Value, path: &[String]) -> dsh_ui_prelude::anyhow::Result<Value> {
        if !has_path(root, path) {
            return Ok(root.clone());
        }
        mutate_path(root, path, None, true).map_err(dsh_ui_prelude::anyhow::Error::msg)
    }
}

struct NativeRetryValidator {
    schema: Arc<NativeSchemaOps>,
}

impl RetrySchemaValidator for NativeRetryValidator {
    fn validate(&self, schema: &RetryNode, draft: &Value) -> Option<String> {
        self.schema.validate(&schema.source, draft)
    }
}

fn model_drafts(value: Option<&Value>) -> Vec<ModelDraft> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|entry| {
            entry
                .as_object()
                .map(|fields| ModelDraft {
                    fields: fields.clone(),
                    efforts: None,
                })
                .unwrap_or_default()
        })
        .collect()
}

fn drafts_value(models: &[ModelDraft]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|model| dsh_ui_prelude::serde_json::to_value(model).unwrap_or(Value::Null))
            .collect(),
    )
}

fn string_at(value: Option<&Value>, key: &str) -> Option<String> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

fn node_from_json(schema: &Value) -> RetryNode {
    let meta = schema.get("meta");
    let kind = match schema.get("type").and_then(Value::as_str) {
        Some("object") => RetryKind::Object(
            schema
                .get("dict")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(key, child)| (key.clone(), node_from_json(child)))
                .collect(),
        ),
        Some("union") => RetryKind::Union(
            schema
                .get("list")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(node_from_json)
                .collect(),
        ),
        Some("array") => {
            RetryKind::Array(Box::new(schema.get("inner").map(node_from_json).unwrap_or(
                RetryNode {
                    kind: RetryKind::Other,
                    source: Value::Null,
                    default: None,
                },
            )))
        }
        Some("const") => RetryKind::Const(schema.get("value").cloned().unwrap_or(Value::Null)),
        Some("number") => RetryKind::Number {
            min: meta
                .and_then(|meta| meta.get("min"))
                .and_then(Value::as_f64),
            max: meta
                .and_then(|meta| meta.get("max"))
                .and_then(Value::as_f64),
            step: meta
                .and_then(|meta| meta.get("step"))
                .and_then(Value::as_f64),
        },
        _ => RetryKind::Other,
    };
    RetryNode {
        kind,
        source: schema.clone(),
        default: meta.and_then(|meta| meta.get("default")).cloned(),
    }
}

fn path_ops(base: &[String], before: Option<&Value>, after: &Value) -> Vec<SettingsPathOp> {
    let previous = before.and_then(Value::as_object);
    let after_object = after.as_object().cloned().unwrap_or_default();
    let mut ops = Vec::new();
    for (key, value) in &after_object {
        let prior = previous.and_then(|object| object.get(key));
        if prior == Some(value) {
            continue;
        }
        let mut path = base.to_vec();
        path.push(key.clone());
        if value.is_object() && prior.is_none_or(Value::is_object) {
            ops.extend(path_ops(&path, prior, value));
        } else {
            ops.push(SettingsPathOp::Set {
                path,
                value: value.clone(),
            });
        }
    }
    if let Some(previous) = previous {
        for key in previous.keys() {
            if !after_object.contains_key(key) {
                let mut path = base.to_vec();
                path.push(key.clone());
                ops.push(SettingsPathOp::Unset { path });
            }
        }
    }
    ops
}

fn discovered_to_native(model: projection::DiscoveredModel) -> deepseek_editor::DiscoveredModel {
    deepseek_editor::DiscoveredModel {
        id: model.id,
        name: model.name,
        context_window: model.context_window.map(|value| value as u64),
        max_tokens: model.max_tokens.map(|value| value as u64),
        input_modalities: model.input_modalities,
    }
}

fn fuzzy_candidates(candidates: &[deepseek_editor::DiscoveredModel], query: &str) -> Vec<usize> {
    fn score(text: &str, query: &str) -> Option<usize> {
        let text = text.to_ascii_lowercase();
        let query = query.to_ascii_lowercase();
        if let Some(position) = text.find(&query) {
            return Some(position);
        }
        let mut cost = 0usize;
        let mut chars = text.chars();
        for wanted in query.chars() {
            let mut advanced = 0usize;
            loop {
                match chars.next() {
                    Some(ch) if ch == wanted => break,
                    Some(_) => advanced += 1,
                    None => return None,
                }
            }
            cost += advanced + 20;
        }
        Some(cost)
    }
    let mut scored: Vec<_> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            let id = score(&candidate.id, query);
            let name = candidate
                .name
                .as_deref()
                .and_then(|name| score(name, query));
            id.or(name).map(|value| (value, index))
        })
        .collect();
    scored.sort();
    scored.into_iter().map(|(_, index)| index).collect()
}

struct NativeCustomProviderHost {
    host: NativeHost,
}

impl CustomProviderHost for NativeCustomProviderHost {
    fn is_http_url(&self, value: &str) -> bool {
        reqwest::Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
    }

    fn write_profile(
        &self,
        namespace: &str,
        path: [&str; 2],
        profile: NewProviderProfile,
        revision: u64,
    ) -> deepseek_editor::ModelsReply<ProviderWrite> {
        let host = self.host.clone();
        let namespace = namespace.to_owned();
        let profile = dsh_ui_prelude::serde_json::to_value(profile).unwrap_or(Value::Null);
        let path = vec![path[0].to_owned(), path[1].to_owned()];
        Box::pin(async move {
            let ops = json!([{ "op": "set", "path": path, "value": profile }]);
            match host
                .rpc(
                    "settings/mutate",
                    vec![json!(namespace), ops, json!(revision)],
                )
                .await
            {
                Ok(_) => ProviderWrite::Written,
                Err(error) if error.code == "settings/conflict" => ProviderWrite::Conflict,
                Err(error) => ProviderWrite::Refused(error.message),
            }
        })
    }

    fn store_credential(
        &self,
        reference: String,
        value: String,
    ) -> deepseek_editor::ModelsReply<Result<(), String>> {
        let host = self.host.clone();
        Box::pin(async move {
            host.rpc("credentials/set", vec![json!(reference), json!(value)])
                .await
                .map(|_| ())
                .map_err(|error| error.message)
        })
    }

    fn discover(
        &self,
        namespace: &str,
        request: DiscoveryRequest,
    ) -> deepseek_editor::ModelsReply<Result<Vec<deepseek_editor::DiscoveredModel>, String>> {
        let host = self.host.clone();
        let namespace = namespace.to_owned();
        let mut body = Map::new();
        body.insert("baseURL".into(), json!(request.base_url));
        body.insert("api".into(), json!(request.api));
        if let Some(key) = request.api_key {
            body.insert("apiKey".into(), json!(key));
        }
        Box::pin(async move {
            let value = host
                .rpc(
                    "llm/discoverModels",
                    vec![json!(namespace), Value::Object(body)],
                )
                .await
                .map_err(|error| error.message)?;
            let models: Vec<projection::DiscoveredModel> =
                dsh_ui_prelude::serde_json::from_value(value).map_err(|error| error.to_string())?;
            Ok(models.into_iter().map(discovered_to_native).collect())
        })
    }

    fn search_candidates(
        &self,
        candidates: &[deepseek_editor::DiscoveredModel],
        query: &str,
    ) -> Vec<usize> {
        fuzzy_candidates(candidates, query)
    }
}

struct NativeModelListHost {
    host: NativeHost,
}

impl model_list::ModelListHost for NativeModelListHost {
    fn discover_models(
        &self,
        settings_ns: &str,
        request: ModelDiscoveryRequest,
    ) -> model_list::ModelListReply<model_list::DiscoveryOutcome> {
        let host = self.host.clone();
        let settings_ns = settings_ns.to_owned();
        Box::pin(async move {
            let value = match host
                .rpc(
                    "llm/discoverModels",
                    vec![
                        json!(settings_ns),
                        dsh_ui_prelude::serde_json::to_value(request).unwrap_or(Value::Null),
                    ],
                )
                .await
            {
                Ok(value) => value,
                Err(error) if error.code == "llm/model-discovery-rejected" => {
                    return model_list::DiscoveryOutcome::Refused(error.message);
                }
                Err(error) => return model_list::DiscoveryOutcome::Failed(error.message),
            };
            match dsh_ui_prelude::serde_json::from_value::<Vec<projection::DiscoveredModel>>(value)
            {
                Ok(models) => model_list::DiscoveryOutcome::Found(models),
                Err(error) => model_list::DiscoveryOutcome::Failed(error.to_string()),
            }
        })
    }

    fn search_candidates(
        &self,
        candidates: &[projection::DiscoveredModel],
        query: &str,
    ) -> Vec<usize> {
        let converted: Vec<_> = candidates
            .iter()
            .cloned()
            .map(discovered_to_native)
            .collect();
        fuzzy_candidates(&converted, query)
    }
}

async fn load_models_state(host: NativeHost) -> Result<projection::ModelsSettingsState, String> {
    let registered_value = host
        .rpc("llm/listProviders", Vec::new())
        .await
        .map_err(|error| error.message)?;
    let declared_value = host
        .rpc("llm/listConfigurableProviders", Vec::new())
        .await
        .map_err(|error| error.message)?;
    let settings_value = host
        .rpc("settings/describe", Vec::new())
        .await
        .map_err(|error| error.message)?;
    let catalog_value = host
        .rpc("session/modelCatalog", Vec::new())
        .await
        .unwrap_or(Value::Null);

    let registered: Vec<RegisteredProvider> =
        dsh_ui_prelude::serde_json::from_value(registered_value)
            .map_err(|error| format!("invalid llm/listProviders answer: {error}"))?;
    let declared: Vec<ConfigurableProvider> =
        dsh_ui_prelude::serde_json::from_value(declared_value)
            .map_err(|error| format!("invalid llm/listConfigurableProviders answer: {error}"))?;
    let settings: SettingsDescription = dsh_ui_prelude::serde_json::from_value(settings_value)
        .map_err(|error| format!("invalid settings/describe answer: {error}"))?;
    let schema = NativeSchemaOps;
    let namespaces: HashMap<_, _> = settings
        .namespaces
        .into_iter()
        .map(|namespace| (namespace.ns.clone(), namespace))
        .collect();
    let account_available = catalog_value
        .get("groups")
        .and_then(Value::as_array)
        .is_some_and(|groups| {
            groups.iter().any(|group| {
                group.get("id").and_then(Value::as_str) == Some(ACCOUNT)
                    && group
                        .get("models")
                        .and_then(Value::as_array)
                        .is_some_and(|models| !models.is_empty())
            })
        });

    let mut rows: Vec<_> = join_provider_directory(&registered, declared)
        .into_iter()
        .map(|entry| {
            let route = &entry.declaration.clone();
            let namespace = namespaces.get(&route.settings_ns);
            let path = &route.settings_path;
            let profile = namespace.and_then(|view| schema.get_path(&view.value, path));
            let configured = namespace.is_some() && (path.is_empty() || profile.is_some());
            let removable = namespace.is_some_and(|view| {
                !path.is_empty()
                    && view
                        .user
                        .as_ref()
                        .is_some_and(|value| schema.has_path(value, path))
                    && !view
                        .base
                        .as_ref()
                        .is_some_and(|value| schema.has_path(value, path))
            });
            let api_key_env = (route.provider != ACCOUNT)
                .then(|| {
                    profile
                        .and_then(|value| value.get("apiKeyEnv"))
                        .and_then(Value::as_str)
                        .filter(|reference| !reference.is_empty())
                        .map(str::to_owned)
                })
                .flatten();
            projection::ProviderRow {
                entry,
                account_available: (route.provider == ACCOUNT).then_some(account_available),
                configured,
                removable,
                api_key_env,
                credential: None,
                derived_credential: None,
                credential_checks: None,
            }
        })
        .collect();
    rows.retain(|row| {
        row.entry.declaration.provider != ACCOUNT || row.account_available == Some(true)
    });

    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for row in rows
        .iter()
        .filter(|row| row.entry.declaration.provider != ACCOUNT)
    {
        let first = row
            .api_key_env
            .clone()
            .unwrap_or_else(|| derive_key_ref(&row.entry.declaration.provider));
        let native: Vec<String> = if row.api_key_env.is_some() {
            row.api_key_env.clone().into_iter().collect()
        } else {
            row.entry
                .declaration
                .native_auth
                .as_ref()
                .map_or(Vec::new(), |auth| auth.env.clone())
        };
        for reference in std::iter::once(first).chain(native) {
            if seen.insert(reference.clone()) {
                refs.push(reference);
            }
        }
    }
    let mut credential_error = None;
    let mut credentials = HashMap::new();
    for batch in refs.chunks(64) {
        match host.rpc("credentials/describe", vec![json!(batch)]).await {
            Ok(value) => match dsh_ui_prelude::serde_json::from_value::<
                HashMap<String, CredentialInfo>,
            >(value)
            {
                Ok(found) => credentials.extend(found),
                Err(error) => {
                    credential_error =
                        Some(format!("invalid credentials/describe answer: {error}"));
                    break;
                }
            },
            Err(error) => {
                credential_error = Some(error.message);
                break;
            }
        }
    }
    for row in rows
        .iter_mut()
        .filter(|row| row.entry.declaration.provider != ACCOUNT)
    {
        if let Some(reference) = &row.api_key_env {
            row.credential = credentials.get(reference).cloned();
        } else {
            row.derived_credential = credentials
                .get(&derive_key_ref(&row.entry.declaration.provider))
                .cloned();
        }
        if credential_error.is_none() {
            let refs: Vec<String> = if let Some(reference) = &row.api_key_env {
                vec![reference.clone()]
            } else {
                row.entry
                    .declaration
                    .native_auth
                    .as_ref()
                    .map_or(Vec::new(), |auth| auth.env.clone())
            };
            row.credential_checks = Some(
                refs.into_iter()
                    .filter_map(|reference| {
                        credentials
                            .get(&reference)
                            .map(|info| (reference, info.clone()))
                    })
                    .collect(),
            );
        }
    }

    Ok(projection::ModelsSettingsState {
        status: projection::ModelsStatus::Ready,
        error: None,
        credential_error,
        writable: settings.writable,
        rows,
        namespaces,
    })
}

#[derive(Clone)]
struct ProviderIdentity {
    provider: String,
    display_name: String,
}

#[derive(Clone)]
struct EditorTarget {
    identity: ProviderIdentity,
    settings_ns: String,
    settings_path: Vec<String>,
    credential_ref: Option<String>,
    declared: bool,
    default_base_url: Option<String>,
    base_url_env: Vec<String>,
    native_auth: Option<NativeAuth>,
}

fn target_of(row: &projection::ProviderRow) -> EditorTarget {
    let managed_ref = derive_key_ref(&row.entry.declaration.provider);
    let credential_ref = (row.api_key_env.as_deref() == Some(managed_ref.as_str())
        && row
            .credential
            .as_ref()
            .is_some_and(|credential| credential.configured && credential.writable))
    .then_some(managed_ref);
    EditorTarget {
        identity: ProviderIdentity {
            provider: row.entry.declaration.provider.clone(),
            display_name: row.entry.declaration.display_name.clone(),
        },
        settings_ns: row.entry.declaration.settings_ns.clone(),
        settings_path: row.entry.declaration.settings_path.clone(),
        credential_ref,
        declared: row.entry.declaration.declared == Some(true),
        default_base_url: row.entry.declaration.default_base_url.clone(),
        base_url_env: row
            .entry
            .declaration
            .base_url_env
            .clone()
            .unwrap_or_default(),
        native_auth: row.entry.declaration.native_auth.clone(),
    }
}

fn provider_target_label(identity: &ProviderIdentity) -> String {
    if identity.provider == identity.display_name {
        identity.provider.clone()
    } else {
        format!("{} ({})", identity.display_name, identity.provider)
    }
}

fn provider_copy(template: &str, identity: &ProviderIdentity) -> String {
    template.replacen("{provider}", &provider_target_label(identity), 1)
}

fn key_configured(row: &projection::ProviderRow) -> bool {
    if row.api_key_env.is_some() {
        row.credential.as_ref().is_some_and(|key| key.configured)
    } else {
        row.derived_credential
            .as_ref()
            .is_some_and(|key| key.configured)
    }
}

fn needs_setup(row: &projection::ProviderRow, any_usable: bool) -> bool {
    if any_usable || row.entry.declaration.provider == ACCOUNT {
        return false;
    }
    if !row.entry.declaration.settings_path.is_empty() {
        return false;
    }
    row.credential.as_ref().is_none_or(|key| !key.configured)
}

#[derive(Clone)]
enum ProviderEditorEvent {
    Close(bool),
    Busy(bool),
}

struct ProviderEditorConfig {
    target: EditorTarget,
    namespace: SettingsNamespaceView,
    credential: Option<CredentialInfo>,
    credential_checks: Option<HashMap<String, CredentialInfo>>,
    read_only: bool,
}

struct NativeProviderEditor {
    host: NativeHost,
    schema: Arc<NativeSchemaOps>,
    target: EditorTarget,
    namespace: SettingsNamespaceView,
    draft: Value,
    committed_original: Option<Value>,
    expected_revision: u64,
    credential: Option<CredentialInfo>,
    credential_checks: Option<HashMap<String, CredentialInfo>>,
    read_only: bool,
    busy: bool,
    list_busy: bool,
    failure: Option<String>,
    customized_open: bool,
    key_removal: Option<String>,
    key: Entity<ApiKeyField>,
    display_name: Entity<FieldInput>,
    base_url: Entity<FieldInput>,
    protocol: Entity<FieldInput>,
    retry: Option<Entity<RetryPolicyEditor>>,
    deepseek_models: Option<Entity<DeepSeekModelsEditor>>,
    pi_ai_models: Option<Entity<model_list::ModelListEditor>>,
    focuses: [FocusHandle; 4],
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ProviderEditorEvent> for NativeProviderEditor {}

impl NativeProviderEditor {
    fn new(
        config: ProviderEditorConfig,
        host: NativeHost,
        schema: Arc<NativeSchemaOps>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let target = config.target;
        let namespace = config.namespace;
        let root = schema.rehydrate(&namespace.schema);
        let original = schema.get_path(
            namespace.user.as_ref().unwrap_or(&Value::Null),
            &target.settings_path,
        );
        let mut draft = original.cloned().unwrap_or_else(|| json!({}));
        if !draft.is_object() {
            draft = json!({});
        }
        if let Some(policy) = draft.get_mut("retryPolicy")
            && policy.is_object()
            && policy.get("mode").is_none()
        {
            let mut retry_path = target.settings_path.clone();
            retry_path.push("retryPolicy".into());
            if let Some(node) = schema.node_at_path(
                &root,
                &retry_path.iter().map(String::as_str).collect::<Vec<_>>(),
            ) {
                let retry_node = node_from_json(node);
                let inherited =
                    schema.get_path(namespace.base.as_ref().unwrap_or(&Value::Null), &retry_path);
                let defaults = deepseek_editor::RetryPolicyDefaults::new(&retry_node, inherited);
                if let Some(object) = policy.as_object_mut() {
                    object.insert("mode".into(), json!(defaults.mode()));
                }
            }
        }

        let key = cx.new(|cx| ApiKeyField::new(window, cx));
        if let Some(credential) = config.credential.as_ref().filter(|credential| {
            credential.configured && credential.source.as_deref() == Some("file")
        }) {
            let preview = Some((
                credential.masked.clone().unwrap_or_default(),
                credential.writable,
            ));
            key.update(cx, |key, cx| key.set_saved_preview(preview, cx));
        }
        let display_name = cx.new(|cx| {
            FieldInput::new(
                &string_at(Some(&draft), "displayName").unwrap_or_default(),
                window,
                cx,
            )
        });
        let base_url = cx.new(|cx| {
            FieldInput::new(
                &string_at(Some(&draft), "baseURL").unwrap_or_default(),
                window,
                cx,
            )
        });
        let protocol = cx.new(|cx| {
            FieldInput::new(
                &string_at(Some(&draft), "api").unwrap_or_default(),
                window,
                cx,
            )
        });

        let layout = layout_of(&namespace.ns);
        let fallback = schema.get_path(&namespace.value, &target.settings_path);
        let inherited_models = inherited_models(&schema, &namespace, &root, &target.settings_path);
        let models_overridden = has_path(&draft, &["models".into()]);
        let override_models =
            models_overridden.then(|| model_drafts(get_path(&draft, &["models".into()])));
        let inherited = model_drafts(inherited_models);
        let reasoning_levels = if layout == EditorLayout::PiAi {
            reasoning_level_choices(Some(&namespace), schema.as_ref())
        } else {
            Vec::new()
        };
        let probe_api = string_at(Some(&draft), "api").or_else(|| string_at(fallback, "api"));
        let (levels, levels_only_refs) =
            protocol_reasoning_levels(probe_api.as_deref(), &reasoning_levels);
        let levels: Vec<String> = levels.into_iter().map(str::to_owned).collect();
        let disabled = config.read_only;

        let deepseek_models = (layout == EditorLayout::DeepSeek).then(|| {
            cx.new(|cx| {
                DeepSeekModelsEditor::new(
                    inherited.clone(),
                    override_models.clone(),
                    true,
                    CatalogOptions {
                        input_field: InputField::DeepSeek,
                        default_context_window: fallback
                            .and_then(|value| value.get("defaultContextWindow"))
                            .and_then(Value::as_f64),
                        default_max_tokens: fallback
                            .and_then(|value| value.get("maxTokens"))
                            .and_then(Value::as_f64),
                        reasoning_levels: Vec::new(),
                        reasoning_levels_only: false,
                        disabled,
                    },
                    window,
                    cx,
                )
            })
        });
        let pi_ai_models = (layout == EditorLayout::PiAi).then(|| {
            let default_input = fallback
                .and_then(|value| value.get("defaultInput"))
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                });
            let host = NativeModelListHost { host: host.clone() };
            cx.new(|cx| {
                model_list::ModelListEditor::new(
                    inherited.clone(),
                    override_models.clone(),
                    true,
                    ModelListOptions {
                        catalog_provider: (!target.declared)
                            .then(|| target.identity.provider.clone()),
                        reasoning_levels: levels.clone(),
                        reasoning_levels_only: levels_only_refs,
                        default_input,
                        probe: ProbeTarget {
                            settings_ns: namespace.ns.clone(),
                            provider: Some(target.identity.provider.clone()),
                            base_url: string_at(Some(&draft), "baseURL")
                                .or_else(|| string_at(fallback, "baseURL")),
                            api: probe_api.clone(),
                            api_key: None,
                        },
                        probe_blocked: None,
                        disabled,
                    },
                    Rc::new(host),
                    window,
                    cx,
                )
            })
        });

        let mut retry_path = target.settings_path.clone();
        retry_path.push("retryPolicy".into());
        let retry = (layout != EditorLayout::Unknown)
            .then(|| {
                schema
                    .node_at_path(
                        &root,
                        &retry_path.iter().map(String::as_str).collect::<Vec<_>>(),
                    )
                    .map(|node| {
                        let validator = Rc::new(NativeRetryValidator {
                            schema: schema.clone(),
                        });
                        cx.new(|cx| {
                            RetryPolicyEditor::new(
                                node_from_json(node),
                                validator,
                                schema
                                    .get_path(
                                        namespace.base.as_ref().unwrap_or(&Value::Null),
                                        &retry_path,
                                    )
                                    .cloned(),
                                get_path(&draft, &["retryPolicy".into()]).cloned(),
                                window,
                                cx,
                            )
                        })
                    })
            })
            .flatten();

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe(&key, |view, _, event, cx| {
            match event {
                FieldChange::ClearSaved => {
                    let reference = view.key_ref(cx);
                    view.key_removal = Some(reference);
                }
                FieldChange::Changed => view.key_removal = None,
                _ => {}
            }
            cx.notify();
        }));
        subscriptions.push(cx.subscribe(&display_name, |view, input, event, cx| {
            if *event == FieldChange::Changed {
                let text = input.read(cx).value().to_owned();
                view.set_text_field("displayName", &text, cx);
            }
        }));
        subscriptions.push(cx.subscribe(&base_url, |view, input, event, cx| {
            if *event == FieldChange::Changed {
                let text = input.read(cx).value().to_owned();
                view.set_text_field("baseURL", &text, cx);
            }
        }));
        subscriptions.push(cx.subscribe(&protocol, |view, input, event, cx| {
            if *event == FieldChange::Changed {
                let text = input.read(cx).value().to_owned();
                view.set_text_field("api", &text, cx);
            }
        }));
        if let Some(editor) = &deepseek_models {
            subscriptions.push(cx.subscribe(editor, |view, editor, event, cx| match event {
                deepseek_editor::CatalogChange::Changed => {
                    let models = editor.read(cx).models();
                    view.set_models(Some(drafts_value(&models)), cx);
                }
                deepseek_editor::CatalogChange::Reset => view.set_models(None, cx),
            }));
        }
        if let Some(editor) = &pi_ai_models {
            subscriptions.push(cx.subscribe(editor, |view, editor, event, cx| match event {
                ModelListEvent::Changed(models) => {
                    view.set_models(Some(drafts_value(models)), cx);
                }
                ModelListEvent::Reset => view.set_models(None, cx),
                ModelListEvent::Busy(busy) => {
                    view.list_busy = *busy;
                    cx.emit(ProviderEditorEvent::Busy(view.busy || view.list_busy));
                    cx.notify();
                }
            }));
        }
        if let Some(editor) = &retry {
            subscriptions.push(cx.subscribe(editor, |view, editor, _, cx| {
                let next = editor.read(cx).draft().cloned();
                view.set_retry_policy(next, cx);
            }));
        }

        Self {
            host,
            schema,
            committed_original: original.cloned(),
            expected_revision: namespace.revision,
            target,
            namespace,
            draft,
            credential: config.credential,
            credential_checks: config.credential_checks,
            read_only: config.read_only,
            busy: false,
            list_busy: false,
            failure: None,
            customized_open: false,
            key_removal: None,
            key,
            display_name,
            base_url,
            protocol,
            retry,
            deepseek_models,
            pi_ai_models,
            focuses: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            _subscriptions: subscriptions,
        }
    }

    fn key_ref(&self, _cx: &App) -> String {
        let fallback = self
            .schema
            .get_path(&self.namespace.value, &self.target.settings_path);
        string_at(fallback, "apiKeyEnv")
            .unwrap_or_else(|| derive_key_ref(&self.target.identity.provider))
    }

    fn set_text_field(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        let trimmed = text.trim();
        let path = vec![key.to_owned()];
        self.draft = if trimmed.is_empty() {
            self.schema
                .delete_path(&self.draft, &path)
                .unwrap_or_else(|_| self.draft.clone())
        } else {
            self.schema
                .set_path(&self.draft, &path, json!(text))
                .unwrap_or_else(|_| self.draft.clone())
        };
        self.failure = None;
        cx.notify();
    }

    fn set_models(&mut self, models: Option<Value>, cx: &mut Context<Self>) {
        let path = vec!["models".to_owned()];
        self.draft = match models {
            Some(value) => self
                .schema
                .set_path(&self.draft, &path, value)
                .unwrap_or_else(|_| self.draft.clone()),
            None => self
                .schema
                .delete_path(&self.draft, &path)
                .unwrap_or_else(|_| self.draft.clone()),
        };
        cx.notify();
    }

    fn set_retry_policy(&mut self, policy: Option<Value>, cx: &mut Context<Self>) {
        let path = vec!["retryPolicy".to_owned()];
        self.draft = match policy {
            Some(value) => self
                .schema
                .set_path(&self.draft, &path, value)
                .unwrap_or_else(|_| self.draft.clone()),
            None => self
                .schema
                .delete_path(&self.draft, &path)
                .unwrap_or_else(|_| self.draft.clone()),
        };
        cx.notify();
    }

    fn validation_failure(&self, cx: &App) -> Option<String> {
        let copy = ModelsCopy::current(cx);
        let layout = layout_of(&self.namespace.ns);
        if layout == EditorLayout::Unknown {
            return None;
        }
        let fallback = self
            .schema
            .get_path(&self.namespace.value, &self.target.settings_path);
        let probe_api = string_at(Some(&self.draft), "api").or_else(|| string_at(fallback, "api"));
        let schema_levels = if layout == EditorLayout::PiAi {
            reasoning_level_choices(Some(&self.namespace), self.schema.as_ref())
        } else {
            Vec::new()
        };
        let (levels, fixed) = protocol_reasoning_levels(probe_api.as_deref(), &schema_levels);
        let models_value = get_path(&self.draft, &["models".into()]).or_else(|| {
            fixed
                .then(|| {
                    self.schema
                        .get_path(fallback.unwrap_or(&Value::Null), &["models".into()])
                })
                .flatten()
        });
        let models = model_drafts(models_value);
        let owned_levels: Vec<String> = levels.iter().map(|level| (*level).to_owned()).collect();
        let failure = validate_models(&models)
            .or_else(|| validate_reasoning(&models, fixed.then_some(owned_levels.as_slice())));
        if let Some(ModelFailure { index, key }) = failure {
            return Some(format!(
                "{} {}: {}",
                copy.text("model"),
                index + 1,
                copy.text(key)
            ));
        }
        let key_text = self.key.read(cx).value(cx);
        let key_trimmed = key_text.trim();
        let protocol_missing = layout == EditorLayout::PiAi
            && protocol_needs_key(probe_api.as_deref())
            && string_at(Some(&self.draft), "apiKeyEnv").is_none()
            && string_at(fallback, "apiKeyEnv").is_none()
            && key_trimmed.is_empty();
        if protocol_missing {
            return Some(copy.text("keyRequired"));
        }
        if let Some(failure) = api_key_failure(&key_text) {
            return Some(copy.text(failure.copy_key()));
        }
        if let Some(retry) = &self.retry {
            let retry_node_valid = retry.read(cx).failure(copy);
            if let Some(failure) = retry_node_valid {
                return Some(failure.message);
            }
        }
        None
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.read_only || self.validation_failure(cx).is_some() {
            return;
        }
        let layout = layout_of(&self.namespace.ns);
        let mut draft = self.draft.clone();
        let key_ref = self.key_ref(cx);
        let key_value = self.key.read(cx).value(cx).trim().to_owned();
        let fallback = self
            .schema
            .get_path(&self.namespace.value, &self.target.settings_path);
        let clears_derived = self.key_removal.is_some()
            && layout == EditorLayout::PiAi
            && self.target.native_auth.is_some()
            && string_at(Some(&draft), "apiKeyEnv").as_deref() == Some(key_ref.as_str());
        if clears_derived {
            draft = self
                .schema
                .delete_path(&draft, &["apiKeyEnv".into()])
                .unwrap_or(draft);
        }
        if layout == EditorLayout::PiAi
            && string_at(Some(&draft), "apiKeyEnv").is_none()
            && string_at(
                self.schema.get_path(
                    self.namespace.base.as_ref().unwrap_or(&Value::Null),
                    &self.target.settings_path,
                ),
                "apiKeyEnv",
            )
            .is_none()
            && !key_value.is_empty()
        {
            draft = self
                .schema
                .set_path(&draft, &["apiKeyEnv".into()], json!(key_ref.clone()))
                .unwrap_or(draft);
        }
        let materializes_native_profile = layout == EditorLayout::PiAi
            && fallback.is_none()
            && self.committed_original.is_none()
            && draft.as_object().is_some_and(|object| object.is_empty());
        if self.target.settings_path.is_empty() {
            let root = self.schema.rehydrate(&self.namespace.schema);
            if let Some(failure) = self.schema.validate(&root, &draft) {
                self.failure = Some(failure);
                self.busy = false;
                cx.notify();
                return;
            }
        }

        let mut ops = if materializes_native_profile {
            vec![SettingsPathOp::Set {
                path: self.target.settings_path.clone(),
                value: json!({}),
            }]
        } else {
            path_ops(
                &self.target.settings_path,
                self.committed_original.as_ref(),
                &draft,
            )
        };
        if layout == EditorLayout::Unknown {
            ops.clear();
        }
        let host = self.host.clone();
        let ns = self.namespace.ns.clone();
        let expected_revision = self.expected_revision;
        let key_removal = self.key_removal.clone();
        let key_ref_for_write = key_ref.clone();
        let copy_keys = (
            self.target.identity.provider.clone(),
            self.target.identity.display_name.clone(),
        );
        let _ = copy_keys;
        self.busy = true;
        self.failure = None;
        cx.emit(ProviderEditorEvent::Busy(true));
        cx.notify();
        cx.spawn(async move |view, cx| {
            let mut failure = None;
            if let Some(reference) = key_removal.clone() {
                if let Err(error) = host.rpc("credentials/unset", vec![json!(reference)]).await {
                    failure = Some(error.message);
                }
            }
            let mut written_view = None;
            if failure.is_none() && !ops.is_empty() {
                let wire_ops = dsh_ui_prelude::serde_json::to_value(&ops).unwrap_or(Value::Null);
                let mut args = vec![json!(ns.clone()), wire_ops];
                args.push(json!(expected_revision));
                match host.rpc("settings/mutate", args).await {
                    Ok(value) => {
                        match dsh_ui_prelude::serde_json::from_value::<SettingsNamespaceView>(value)
                        {
                            Ok(view) => written_view = Some(view),
                            Err(error) => failure = Some(error.to_string()),
                        }
                    }
                    Err(error) => {
                        failure = Some(if error.code == "settings/conflict" {
                            ModelsCopy::default().text("conflict")
                        } else {
                            error.message
                        });
                    }
                }
            }
            if let Some(view_value) = written_view {
                let _ = view.update(cx, |view, cx| {
                    view.expected_revision = view_value.revision;
                    view.committed_original = view_value
                        .user
                        .as_ref()
                        .and_then(|user| get_path(user, &view.target.settings_path))
                        .cloned();
                });
            }
            if failure.is_none() && !key_value.is_empty() {
                if let Err(error) = host
                    .rpc(
                        "credentials/set",
                        vec![json!(key_ref_for_write), json!(key_value)],
                    )
                    .await
                {
                    failure = Some(error.message);
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                if let Some(failure) = failure {
                    view.failure = Some(failure);
                } else {
                    view.key.update(cx, |key, cx| {
                        key.set_saved_preview(None, cx);
                    });
                    cx.emit(ProviderEditorEvent::Close(true));
                }
                cx.emit(ProviderEditorEvent::Busy(view.busy || view.list_busy));
                cx.notify();
            });
        })
        .detach();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorLayout {
    DeepSeek,
    PiAi,
    Unknown,
}

fn layout_of(ns: &str) -> EditorLayout {
    match ns {
        DEEPSEEK => EditorLayout::DeepSeek,
        PI_AI => EditorLayout::PiAi,
        _ => EditorLayout::Unknown,
    }
}

fn inherited_models<'a>(
    schema: &NativeSchemaOps,
    namespace: &'a SettingsNamespaceView,
    root: &'a Value,
    settings_path: &[String],
) -> Option<&'a Value> {
    let mut path = settings_path.to_vec();
    path.push("models".into());
    schema
        .get_path(namespace.base.as_ref().unwrap_or(&Value::Null), &path)
        .or_else(|| {
            schema
                .node_at_path(root, &path.iter().map(String::as_str).collect::<Vec<_>>())
                .and_then(|node| node.get("meta"))
                .and_then(|meta| meta.get("default"))
        })
}

fn field_label(text: String, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(cx.theme().palette.alias_label_secondary)
        .child(text)
}

fn hint(text: String, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(text)
}

fn error_text(text: String, cx: &App) -> Div {
    hint(text, cx).text_color(cx.theme().palette.alias_state_error_primary)
}

fn card_button(
    id: impl Into<gpui::ElementId>,
    label: String,
    primary: bool,
    disabled: bool,
    cx: &App,
) -> gpui::Stateful<Div> {
    let p = cx.theme().palette;
    let mut node = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(34.))
        .px(px(13.))
        .rounded(px(radius::MD))
        .text_size(px(13.))
        .line_height(px(20.))
        .child(label);
    node = if primary {
        node.bg(p.alias_button_primary_fill)
            .text_color(p.alias_label_primary_foreground)
    } else {
        node.border(px(0.5))
            .border_color(p.alias_border_l3)
            .text_color(p.alias_label_primary)
    };
    if disabled {
        node.opacity(0.45)
    } else {
        node.cursor_pointer().hover(move |style| {
            if primary {
                style.bg(p.alias_button_primary_hover)
            } else {
                style.bg(p.alias_interactive_bg_hover_solid)
            }
        })
    }
}

impl Render for NativeProviderEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = ModelsCopy::current(cx);
        let p = cx.theme().palette;
        let layout = layout_of(&self.namespace.ns);
        let disabled = self.read_only || self.busy;
        let validation = self.validation_failure(cx);
        let fallback = self
            .schema
            .get_path(&self.namespace.value, &self.target.settings_path);
        let owns_identity = layout == EditorLayout::PiAi && self.target.declared;
        let key_text = self.key.read(cx).value(cx).to_owned();
        let key_invalid = validation.as_deref() == Some(copy.text("keyIllegalCharacters").as_str())
            || validation.as_deref() == Some(copy.text("keyBlank").as_str());
        self.key.update(cx, |key, cx| {
            key.configure(copy.text("keyPlaceholder"), disabled, key_invalid, cx)
        });
        self.display_name.update(cx, |field, cx| {
            let placeholder = string_at(
                self.schema.get_path(
                    self.namespace.base.as_ref().unwrap_or(&Value::Null),
                    &self.target.settings_path,
                ),
                "displayName",
            )
            .unwrap_or_else(|| self.target.identity.provider.clone());
            field.configure(placeholder, disabled, false, false, cx)
        });
        let default_base =
            string_at(fallback, "baseURL").or_else(|| self.target.default_base_url.clone());
        self.base_url.update(cx, |field, cx| {
            let placeholder = if layout == EditorLayout::DeepSeek {
                copy.text("deepSeekBaseUrl")
            } else if let Some(base) = default_base.clone() {
                copy.text("baseUrlPlaceholder").replacen("{url}", &base, 1)
            } else if self.target.base_url_env.is_empty() {
                copy.text("baseUrlDefault")
            } else {
                copy.text("baseUrlConfigured")
            };
            field.configure(placeholder, disabled, false, false, cx)
        });
        self.protocol.update(cx, |field, cx| {
            field.configure(copy.text("customApiUnset"), disabled, false, false, cx)
        });
        if let Some(editor) = &self.deepseek_models {
            editor.update(cx, |editor, cx| {
                editor.configure(
                    CatalogOptions {
                        input_field: InputField::DeepSeek,
                        default_context_window: fallback
                            .and_then(|value| value.get("defaultContextWindow"))
                            .and_then(Value::as_f64),
                        default_max_tokens: fallback
                            .and_then(|value| value.get("maxTokens"))
                            .and_then(Value::as_f64),
                        reasoning_levels: Vec::new(),
                        reasoning_levels_only: false,
                        disabled,
                    },
                    cx,
                )
            });
        }
        if let Some(editor) = &self.pi_ai_models {
            let reasoning_levels =
                reasoning_level_choices(Some(&self.namespace), self.schema.as_ref());
            let probe_api =
                string_at(Some(&self.draft), "api").or_else(|| string_at(fallback, "api"));
            let (levels, fixed) =
                protocol_reasoning_levels(probe_api.as_deref(), &reasoning_levels);
            let key_value = key_text.trim();
            let default_input = fallback
                .and_then(|value| value.get("defaultInput"))
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                });
            editor.update(cx, |editor, cx| {
                editor.configure(
                    ModelListOptions {
                        catalog_provider: (!self.target.declared)
                            .then(|| self.target.identity.provider.clone()),
                        reasoning_levels: levels.iter().map(|level| (*level).to_owned()).collect(),
                        reasoning_levels_only: fixed,
                        default_input,
                        probe: ProbeTarget {
                            settings_ns: self.namespace.ns.clone(),
                            provider: Some(self.target.identity.provider.clone()),
                            base_url: string_at(Some(&self.draft), "baseURL")
                                .or_else(|| string_at(fallback, "baseURL")),
                            api: probe_api.clone(),
                            api_key: (!key_value.is_empty()).then(|| key_value.to_owned()),
                        },
                        probe_blocked: if self.key_removal.is_some() {
                            Some("keyRemovePending")
                        } else if api_key_failure(&key_text).is_some() {
                            Some(api_key_failure(&key_text).expect("checked").copy_key())
                        } else {
                            None
                        },
                        disabled,
                    },
                    cx,
                )
            });
        }
        if let Some(retry) = &self.retry {
            let mut retry_path = self.target.settings_path.clone();
            retry_path.push("retryPolicy".into());
            let inherited = self
                .schema
                .get_path(
                    self.namespace.base.as_ref().unwrap_or(&Value::Null),
                    &retry_path,
                )
                .cloned();
            retry.update(cx, |retry, cx| {
                retry.configure(inherited, disabled, self.customized_open, cx)
            });
        }

        let mut body = div().flex().flex_col().gap(px(12.)).w_full();
        if !owns_identity || layout != EditorLayout::Unknown {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field_label(copy.text("keyInput"), cx))
                    .child(self.key.clone())
                    .children(self.credential_help(cx).map(|text| hint(text, cx))),
            );
        }

        if layout != EditorLayout::Unknown {
            let fold_title = if self.customized_open { "▾" } else { "▸" };
            body = body.child(
                div()
                    .id("provider-customized-toggle")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_color(p.alias_label_secondary)
                    .text_size(px(13.))
                    .child(format!("{fold_title} {}", copy.text("customized")))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.customized_open = !view.customized_open;
                        cx.notify();
                    })),
            );
            let mut customized = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .pl(px(2.))
                .when(!self.customized_open, |node| node.hidden());
            if owns_identity {
                customized = customized.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(field_label(copy.text("customDisplayName"), cx))
                        .child(self.display_name.clone()),
                );
            }
            customized = customized.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field_label(copy.text("baseUrl"), cx))
                    .child(self.base_url.clone())
                    .children(self.endpoint_help(layout, cx).map(|text| hint(text, cx))),
            );
            if owns_identity {
                customized = customized.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(field_label(copy.text("customApi"), cx))
                        .child(self.protocol.clone())
                        .child(hint(self.protocol_choices_text(cx), cx)),
                );
            }
            if let Some(retry) = &self.retry {
                customized = customized.child(retry.clone());
            }
            if let Some(models) = &self.deepseek_models {
                customized = customized.child(models.clone());
            }
            if let Some(models) = &self.pi_ai_models {
                customized = customized.child(models.clone());
            }
            body = body.child(customized);
        } else {
            body = body.child(hint(
                format!("{} ({})", copy.text("advancedHint"), self.namespace.ns),
                cx,
            ));
        }

        if let Some(failure) = self.failure.clone().or(validation.clone()) {
            body = body.child(error_text(failure, cx));
        }
        let submit_disabled = disabled || layout == EditorLayout::Unknown || validation.is_some();
        let mut footer = div().flex().justify_end().gap(px(8.));
        footer = footer.child(
            card_button(
                "provider-editor-cancel",
                copy.text("cancel"),
                false,
                self.busy,
                cx,
            )
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(ProviderEditorEvent::Close(false));
            })),
        );
        footer = footer.child(
            card_button(
                "provider-editor-apply",
                copy.text(if self.busy { "applying" } else { "apply" }),
                true,
                submit_disabled,
                cx,
            )
            .on_click(cx.listener(|view, _, _, cx| view.apply(cx))),
        );
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w_full()
            .pt(px(12.))
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(self.target.identity.display_name.clone()),
                    )
                    .when(
                        self.target.identity.provider != self.target.identity.display_name,
                        |node| {
                            node.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.alias_label_tertiary)
                                    .child(self.target.identity.provider.clone()),
                            )
                        },
                    ),
            )
            .child(body)
            .child(footer)
    }
}

impl NativeProviderEditor {
    fn credential_help(&self, cx: &App) -> Option<String> {
        let copy = ModelsCopy::current(cx);
        if self.key_removal.is_some() {
            return Some(copy.text("keyRemovePending"));
        }
        let key_text = self.key.read(cx).value(cx);
        if !key_text.is_empty()
            && self.credential.as_ref().is_some_and(|credential| {
                credential.configured && credential.source.as_deref() == Some("file")
            })
        {
            return Some(copy.text("keyReplacePending"));
        }
        let fallback = self
            .schema
            .get_path(&self.namespace.value, &self.target.settings_path);
        let named = string_at(fallback, "apiKeyEnv");
        let native_refs = if named.is_none() {
            self.target
                .native_auth
                .as_ref()
                .map_or(Vec::new(), |auth| auth.env.clone())
        } else {
            Vec::new()
        };
        let reference = named.or_else(|| native_refs.first().cloned())?;
        let info = self
            .credential_checks
            .as_ref()
            .and_then(|checks| checks.get(&reference))
            .or(self.credential.as_ref());
        if info.is_some_and(|info| info.configured) {
            if info.and_then(|info| info.source.as_deref()) == Some("file") {
                Some(copy.text("keySaved"))
            } else {
                Some(
                    copy.text("keyFallbackDetected")
                        .replacen("{hint}", &reference, 1),
                )
            }
        } else {
            Some(
                copy.text("keyFallbackMissing")
                    .replacen("{hint}", &reference, 1),
            )
        }
    }

    fn endpoint_help(&self, layout: EditorLayout, cx: &App) -> Option<String> {
        let copy = ModelsCopy::current(cx);
        if layout == EditorLayout::DeepSeek {
            Some(copy.text("deepSeekEndpointHint"))
        } else {
            let fallback = self
                .schema
                .get_path(&self.namespace.value, &self.target.settings_path);
            let base =
                string_at(fallback, "baseURL").or_else(|| self.target.default_base_url.clone());
            (base.is_none() && !self.target.base_url_env.is_empty()).then(|| {
                copy.text("baseUrlEnvironment").replacen(
                    "{env}",
                    &self.target.base_url_env.join(", "),
                    1,
                )
            })
        }
    }

    fn protocol_choices_text(&self, cx: &App) -> String {
        let copy = ModelsCopy::current(cx);
        let choices = protocol_choices(Some(&self.namespace), self.schema.as_ref());
        if choices.is_empty() {
            copy.text("customApiUnset")
        } else {
            choices.join(" / ")
        }
    }
}

pub(crate) struct NativeModelsSection {
    host: NativeHost,
    schema: Arc<NativeSchemaOps>,
    state: projection::ModelsSettingsState,
    loading: bool,
    editing: Option<EditorTarget>,
    editor: Option<Entity<NativeProviderEditor>>,
    editor_is_add: bool,
    add_open: bool,
    add_mode: AddMode,
    visited: HashSet<AddMode>,
    catalog_busy: bool,
    custom_busy: bool,
    custom_editor: Option<Entity<deepseek_editor::CustomProviderCard>>,
    delete_target: Option<EditorTarget>,
    deleting: bool,
    delete_failure: Option<String>,
    saved_target: Option<ProviderIdentity>,
    dismissed_setup: HashSet<String>,
    focuses: [FocusHandle; 5],
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum AddMode {
    Catalog,
    Custom,
}

impl NativeModelsSection {
    pub(crate) fn new(bridge: HostBridge, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = NativeHost { bridge };
        let this = Self {
            host,
            schema: Arc::new(NativeSchemaOps),
            state: projection::ModelsSettingsState::default(),
            loading: false,
            editing: None,
            editor: None,
            editor_is_add: false,
            add_open: false,
            add_mode: AddMode::Catalog,
            visited: HashSet::new(),
            catalog_busy: false,
            custom_busy: false,
            custom_editor: None,
            delete_target: None,
            deleting: false,
            delete_failure: None,
            saved_target: None,
            dismissed_setup: HashSet::new(),
            focuses: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            _subscriptions: Vec::new(),
        };
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.state.status = projection::ModelsStatus::Loading;
        cx.notify();
        let host = self.host.clone();
        cx.spawn(async move |view, cx| {
            let result = load_models_state(host).await;
            let _ = view.update(cx, |view, cx| {
                view.loading = false;
                match result {
                    Ok(state) => view.state = state,
                    Err(error) => {
                        view.state.status = projection::ModelsStatus::Error;
                        view.state.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close_editor(&mut self, changed: bool, cx: &mut Context<Self>) {
        let identity = self.editing.as_ref().map(|target| target.identity.clone());
        if !self.editor_is_add
            && !changed
            && let Some(target) = &self.editing
        {
            let any_usable = self.state.rows.iter().any(provider_usable);
            if let Some(row) = self
                .state
                .rows
                .iter()
                .find(|row| row.entry.declaration.provider == target.identity.provider)
                && needs_setup(row, any_usable)
            {
                self.dismissed_setup
                    .insert(target.identity.provider.clone());
            }
        }
        self.editing = None;
        self.editor = None;
        self.editor_is_add = false;
        self.add_open = false;
        self.catalog_busy = false;
        if changed {
            if let Some(identity) = identity {
                self.saved_target = Some(identity);
            }
            self.load(cx);
        }
        cx.notify();
    }

    fn open_provider_editor(
        &mut self,
        target: EditorTarget,
        row: projection::ProviderRow,
        namespace: SettingsNamespaceView,
        is_add: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config = ProviderEditorConfig {
            read_only: !self.state.writable,
            credential: row.credential.clone(),
            credential_checks: row.credential_checks.clone(),
            target: target.clone(),
            namespace,
        };
        let editor = cx.new(|cx| {
            NativeProviderEditor::new(config, self.host.clone(), self.schema.clone(), window, cx)
        });
        let subscription = cx.subscribe(&editor, |view, _, event, cx| match event {
            ProviderEditorEvent::Close(changed) => view.close_editor(*changed, cx),
            ProviderEditorEvent::Busy(busy) => {
                if view.editor_is_add {
                    view.catalog_busy = *busy;
                }
                cx.notify();
            }
        });
        self._subscriptions.push(subscription);
        self.editing = Some(target);
        self.editor = Some(editor);
        self.editor_is_add = is_add;
        cx.notify();
    }

    fn open_custom_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.custom_editor.is_some() {
            return;
        }
        let Some(pi_ai) = self.state.namespaces.get(PI_AI) else {
            return;
        };
        let options = CustomProviderOptions {
            taken: self
                .state
                .rows
                .iter()
                .map(|row| row.entry.declaration.provider.clone())
                .collect(),
            protocols: protocol_choices(Some(pi_ai), self.schema.as_ref()),
            reasoning_levels: reasoning_level_choices(Some(pi_ai), self.schema.as_ref()),
            revision: pi_ai.revision,
            read_only: !self.state.writable,
        };
        let host = Rc::new(NativeCustomProviderHost {
            host: self.host.clone(),
        });
        let editor = cx.new(|cx| CustomProviderCard::new(options, host, window, cx));
        let subscription = cx.subscribe(&editor, |view, _, event, cx| {
            match event {
                CustomProviderEvent::Close(changed) => {
                    view.custom_editor = None;
                    view.add_open = false;
                    view.custom_busy = false;
                    if *changed {
                        view.load(cx);
                    }
                }
                CustomProviderEvent::Busy(busy) => view.custom_busy = *busy,
            }
            cx.notify();
        });
        self._subscriptions.push(subscription);
        self.custom_editor = Some(editor);
        cx.notify();
    }

    fn begin_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let addable = self.addable_rows();
        let initial = if !addable.is_empty() {
            AddMode::Catalog
        } else {
            AddMode::Custom
        };
        self.add_mode = initial;
        self.visited = HashSet::from([initial]);
        self.add_open = true;
        self.saved_target = None;
        if initial == AddMode::Custom {
            self.open_custom_editor(window, cx);
        } else if let Some((row, namespace)) = addable.first().cloned() {
            self.open_provider_editor(target_of(&row), row, namespace, true, window, cx);
        }
        cx.notify();
    }

    fn addable_rows(&self) -> Vec<(projection::ProviderRow, SettingsNamespaceView)> {
        self.state
            .rows
            .iter()
            .filter(|row| !row.configured)
            .filter_map(|row| {
                self.state
                    .namespaces
                    .get(&row.entry.declaration.settings_ns)
                    .map(|namespace| (row.clone(), namespace.clone()))
            })
            .collect()
    }

    fn switch_add_mode(&mut self, mode: AddMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.catalog_busy || self.custom_busy || self.add_mode == mode {
            return;
        }
        self.add_mode = mode;
        self.visited.insert(mode);
        if mode == AddMode::Custom {
            self.open_custom_editor(window, cx);
        } else if self.editor.is_none()
            && let Some((row, namespace)) = self.addable_rows().first().cloned()
        {
            self.open_provider_editor(target_of(&row), row, namespace, true, window, cx);
        }
        cx.notify();
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.delete_target.clone() else {
            return;
        };
        if self.deleting {
            return;
        }
        self.deleting = true;
        self.delete_failure = None;
        cx.notify();
        let host = self.host.clone();
        cx.spawn(async move |view, cx| {
            let mut failure = None;
            if let Some(reference) = target.credential_ref.clone() {
                if let Err(error) = host.rpc("credentials/unset", vec![json!(reference)]).await {
                    failure = Some(error.message);
                }
            }
            if failure.is_none() {
                let ops = json!([{ "op": "unset", "path": target.settings_path }]);
                if let Err(error) = host
                    .rpc("settings/mutate", vec![json!(target.settings_ns), ops])
                    .await
                {
                    failure = Some(error.message);
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.deleting = false;
                if let Some(failure) = failure {
                    view.delete_failure = Some(failure);
                } else {
                    view.delete_target = None;
                    view.load(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn section_button(
    id: impl Into<gpui::ElementId>,
    label: String,
    danger: bool,
    disabled: bool,
    cx: &App,
) -> gpui::Stateful<Div> {
    let p = cx.theme().palette;
    let mut node = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(radius::MD))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(if danger {
            p.alias_state_error_primary
        } else {
            p.alias_label_primary
        })
        .border(px(0.5))
        .border_color(if danger {
            p.alias_state_error_primary
        } else {
            p.alias_border_l3
        })
        .child(label);
    if disabled {
        node.opacity(0.45)
    } else {
        node.cursor_pointer()
            .hover(move |style| style.bg(p.alias_interactive_bg_hover_solid))
    }
}

impl Render for NativeModelsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = ModelsCopy::current(cx);
        let p = cx.theme().palette;
        if self.state.status == projection::ModelsStatus::Idle && !self.loading {
            self.load(cx);
        }
        if self.state.status == projection::ModelsStatus::Error {
            let mut out = div().flex().flex_col().gap(px(12.)).child(error_text(
                format!(
                    "{}: {}",
                    copy.text("loadFailed"),
                    self.state.error.clone().unwrap_or_default()
                ),
                cx,
            ));
            out = out.child(
                section_button("models-retry", copy.text("retry"), false, false, cx)
                    .on_click(cx.listener(|view, _, _, cx| view.load(cx))),
            );
            return out;
        }
        if self.state.status != projection::ModelsStatus::Ready {
            return div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(15.))
                        .line_height(px(22.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(copy.text("title")),
                )
                .child(hint(copy.text("intro"), cx));
        }

        let mut rows: Vec<projection::ProviderRow> = self.state.rows.clone();
        for row in &mut rows {
            if row.entry.declaration.provider == ACCOUNT {
                row.entry.declaration.display_name = copy.text("deepSeekAccount");
            }
        }
        let any_usable = rows.iter().any(provider_usable);
        let configured: Vec<_> = rows.into_iter().filter(|row| row.configured).collect();
        let addable = self.addable_rows();
        let pi_ai = self.state.namespaces.get(PI_AI).cloned();
        let protocols = pi_ai
            .as_ref()
            .map(|ns| protocol_choices(Some(ns), self.schema.as_ref()))
            .unwrap_or_default();
        let reasoning_levels = pi_ai
            .as_ref()
            .map(|ns| reasoning_level_choices(Some(ns), self.schema.as_ref()))
            .unwrap_or_default();
        let catalog_offered = self.state.rows.iter().any(|row| {
            self.state
                .namespaces
                .contains_key(&row.entry.declaration.settings_ns)
        });
        let custom_offered = pi_ai.is_some();
        let catalog_enabled = !addable.is_empty();
        let custom_enabled = !protocols.is_empty();
        let both_offered = catalog_offered && custom_offered;
        let mode = if both_offered {
            self.add_mode
        } else if custom_offered {
            AddMode::Custom
        } else {
            AddMode::Catalog
        };

        // First-run setup mounts as soon as a ready snapshot identifies the row.
        if !self.add_open && self.editor.is_none() {
            if let Some(row) = configured.iter().find(|row| {
                needs_setup(row, any_usable)
                    && !self
                        .dismissed_setup
                        .contains(&row.entry.declaration.provider)
            }) {
                if let Some(namespace) = self
                    .state
                    .namespaces
                    .get(&row.entry.declaration.settings_ns)
                    .cloned()
                {
                    self.open_provider_editor(
                        target_of(row),
                        row.clone(),
                        namespace,
                        false,
                        window,
                        cx,
                    );
                }
            }
        }

        let mut body = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(14.))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(22.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(copy.text("title")),
                    )
                    .child(hint(copy.text("intro"), cx)),
            );
        if !self.state.writable {
            body = body.child(hint(copy.text("readOnly"), cx));
        }
        if let Some(identity) = &self.saved_target {
            body = body.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(p.alias_state_success_primary)
                    .child(provider_copy(&copy.text("savedProvider"), identity)),
            );
        }
        if let Some(error) = &self.state.credential_error {
            body = body.child(error_text(error.clone(), cx));
        }

        // Render copies stay bounded no matter how large the joined provider
        // catalog is: rows past the budget are retained only in the redacted
        // Host projection, never as per-frame GPUI elements.
        const PROVIDER_ROW_BUDGET: usize = 64;
        let configured_total = configured.len();
        let mut list = div().flex().flex_col().gap(px(10.)).w_full();
        for row in configured.into_iter().take(PROVIDER_ROW_BUDGET) {
            let target = target_of(&row);
            let namespace = self.state.namespaces.get(&target.settings_ns).cloned();
            let is_setup = needs_setup(&row, any_usable)
                && !self
                    .dismissed_setup
                    .contains(&row.entry.declaration.provider);
            let open = !self.add_open
                && self.editing.as_ref().is_some_and(|editing| {
                    editing.identity.provider == row.entry.declaration.provider
                });
            let mut card = div()
                .flex()
                .flex_col()
                .w_full()
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_module_platform)
                .px(px(14.))
                .py(px(10.));
            if !is_setup {
                let mut head = div().flex().items_center().justify_between().gap(px(10.));
                let mut identity_row = div().flex().items_center().gap(px(8.)).min_w_0().child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(row.entry.declaration.display_name.clone()),
                );
                if row.entry.declaration.declared == Some(true) {
                    identity_row = identity_row.child(
                        div()
                            .px(px(5.))
                            .rounded(px(radius::SM))
                            .bg(p.alias_bg_base)
                            .text_size(px(11.))
                            .text_color(p.alias_label_tertiary)
                            .child(copy.text("customTag")),
                    );
                }
                if row.entry.declaration.provider == ACCOUNT {
                    identity_row = identity_row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(12.))
                            .text_color(p.alias_state_success_primary)
                            .child("●")
                            .child(copy.text("accountSignedIn")),
                    );
                } else if row.api_key_env.is_some() {
                    let configured_key = key_configured(&row);
                    identity_row = identity_row.child(
                        div()
                            .text_size(px(12.))
                            .text_color(if configured_key {
                                p.alias_state_success_primary
                            } else {
                                p.alias_state_error_primary
                            })
                            .child("●"),
                    );
                }
                head = head.child(identity_row);
                let mut actions = div().flex().items_center().gap(px(8.));
                if row.entry.declaration.provider != ACCOUNT {
                    let row_for_edit = row.clone();
                    let namespace_for_edit = namespace.clone();
                    actions = actions.child(
                        section_button(
                            SharedString::from(format!("edit-{}", row.entry.declaration.provider)),
                            copy.text("edit"),
                            false,
                            !open && self.state.status != projection::ModelsStatus::Ready,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                if open {
                                    view.close_editor(false, cx);
                                } else if let Some(namespace) = namespace_for_edit.clone() {
                                    view.add_open = false;
                                    view.custom_editor = None;
                                    view.open_provider_editor(
                                        target_of(&row_for_edit),
                                        row_for_edit.clone(),
                                        namespace,
                                        false,
                                        window,
                                        cx,
                                    );
                                }
                            },
                        )),
                    );
                }
                if row.removable {
                    let target_for_delete = target.clone();
                    actions = actions.child(
                        section_button(
                            SharedString::from(format!(
                                "remove-{}",
                                row.entry.declaration.provider
                            )),
                            copy.text("remove"),
                            true,
                            !self.state.writable,
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.delete_target = Some(target_for_delete.clone());
                            view.delete_failure = None;
                            cx.notify();
                        })),
                    );
                }
                card = card.child(head.child(actions));
            }
            if let Some(error) = &row.entry.declaration.error {
                card = card.child(error_text(error.clone(), cx));
            }
            if (is_setup || open) && self.editor.is_some() {
                card = card.child(self.editor.clone().expect("checked"));
            }
            list = list.child(card);
        }
        if configured_total > PROVIDER_ROW_BUDGET {
            list = list.child(hint(
                format!(
                    "+{} more providers retained only on the Host",
                    configured_total - PROVIDER_ROW_BUDGET
                ),
                cx,
            ));
        }
        body = body.child(list);

        let mut add_block = div().flex().flex_col().w_full();
        if self.add_open {
            let mut add_card = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .w_full()
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_module_platform)
                .p(px(14.));
            if both_offered {
                let switch_locked = self.catalog_busy || self.custom_busy;
                let mut switch = div()
                    .flex()
                    .gap(px(4.))
                    .p(px(2.))
                    .rounded(px(radius::MD))
                    .bg(p.alias_bg_base);
                for (candidate, label) in [
                    (AddMode::Catalog, copy.text("addCatalog")),
                    (AddMode::Custom, copy.text("addCustom")),
                ] {
                    let selected = mode == candidate;
                    let enabled = if candidate == AddMode::Catalog {
                        catalog_enabled
                    } else {
                        custom_enabled
                    };
                    switch = switch.child(
                        div()
                            .id(if candidate == AddMode::Catalog {
                                "add-mode-catalog"
                            } else {
                                "add-mode-custom"
                            })
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(radius::SM))
                            .text_size(px(12.))
                            .text_color(if selected {
                                p.alias_label_primary
                            } else {
                                p.alias_label_tertiary
                            })
                            .when(selected, |node| node.bg(p.alias_bg_module_platform))
                            .when(!enabled || switch_locked, |node| node.opacity(0.45))
                            .when(enabled && !switch_locked, |node| node.cursor_pointer())
                            .child(label)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.switch_add_mode(candidate, window, cx)
                            })),
                    );
                }
                add_card = add_card.child(switch);
            } else {
                add_card = add_card.child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(copy.text(if mode == AddMode::Catalog {
                            "addCatalog"
                        } else {
                            "addCustom"
                        })),
                );
            }
            add_card = add_card.child(hint(
                copy.text(if mode == AddMode::Catalog {
                    "addCatalogHint"
                } else {
                    "addCustomHint"
                }),
                cx,
            ));
            if mode == AddMode::Catalog || self.visited.contains(&AddMode::Catalog) {
                let mut panel = div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(mode != AddMode::Catalog, |node| node.hidden());
                if addable.len() > 1 {
                    let mut picker = div().flex().flex_wrap().gap(px(6.));
                    for (row, namespace) in addable.clone() {
                        let selected = self.editing.as_ref().is_some_and(|target| {
                            target.identity.provider == row.entry.declaration.provider
                        });
                        picker = picker.child(
                            section_button(
                                SharedString::from(format!(
                                    "addable-{}",
                                    row.entry.declaration.provider
                                )),
                                row.entry.declaration.display_name.clone(),
                                false,
                                self.catalog_busy,
                                cx,
                            )
                            .when(selected, |node| node.border_color(p.alias_brand_primary))
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.open_provider_editor(
                                        target_of(&row),
                                        row.clone(),
                                        namespace.clone(),
                                        true,
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        );
                    }
                    panel = panel.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(field_label(copy.text("provider"), cx))
                            .child(picker),
                    );
                }
                if let Some(editor) = &self.editor {
                    panel = panel.child(editor.clone());
                } else {
                    panel = panel.child(hint(copy.text("addCatalogExhausted"), cx));
                }
                add_card = add_card.child(panel);
            }
            if mode == AddMode::Custom || self.visited.contains(&AddMode::Custom) {
                let mut panel = div()
                    .flex()
                    .flex_col()
                    .when(mode != AddMode::Custom, |node| node.hidden());
                if let Some(editor) = &self.custom_editor {
                    panel = panel.child(editor.clone());
                } else if custom_enabled {
                    panel = panel.child(hint(copy.text("loading"), cx));
                } else {
                    panel = panel.child(hint(copy.text("addCustomUnavailable"), cx));
                }
                add_card = add_card.child(panel);
            }
            add_block = add_block.child(add_card);
        } else if catalog_offered || custom_offered {
            add_block = add_block.child(
                div()
                    .id("models-add-provider")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .h(px(38.))
                    .w_full()
                    .rounded(px(radius::MD))
                    .border(px(0.5))
                    .border_color(p.alias_border_l3)
                    .text_size(px(13.))
                    .text_color(p.alias_label_primary)
                    .cursor_pointer()
                    .when(
                        !self.state.writable || (!catalog_enabled && !custom_enabled),
                        |node| node.opacity(0.45),
                    )
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover_solid))
                    .child(icon("plus-outline").size(14.).color(p.alias_label_primary))
                    .child(copy.text("add"))
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.state.writable {
                            view.begin_add(window, cx)
                        }
                    })),
            );
        }
        body = body.child(add_block);

        if let Some(target) = self.delete_target.clone() {
            let title = provider_copy(&copy.text("deleteTitle"), &target.identity);
            let description_key = if target.credential_ref.is_some() {
                "deleteDescriptionWithCredential"
            } else {
                "deleteDescription"
            };
            let description = provider_copy(&copy.text(description_key), &target.identity);
            let confirm = provider_copy(
                &copy.text(if self.deleting {
                    "deleting"
                } else {
                    "deleteConfirm"
                }),
                &target.identity,
            );
            let mut dialog = div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .w(px(420.))
                .max_w_full()
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_module_platform)
                .p(px(16.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(title),
                )
                .child(hint(description, cx));
            if let Some(failure) = &self.delete_failure {
                dialog = dialog.child(error_text(failure.clone(), cx));
            }
            dialog = dialog.child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        section_button(
                            "delete-cancel",
                            copy.text("cancel"),
                            false,
                            self.deleting,
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            if !view.deleting {
                                view.delete_target = None;
                                view.delete_failure = None;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        section_button("delete-confirm", confirm, true, self.deleting, cx)
                            .on_click(cx.listener(|view, _, _, cx| view.confirm_delete(cx))),
                    ),
            );
            body = body.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(p.alias_bg_mask_1)
                    .child(dialog)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    ),
            );
        }
        let _ = reasoning_levels;
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_ops_emit_nested_changes_and_unsets() {
        let before = json!({
            "profile": { "apiKeyEnv": "OLD", "baseURL": "https://old", "stale": true }
        });
        let after = json!({
            "profile": { "apiKeyEnv": "NEW", "baseURL": "https://old" }
        });
        let ops = path_ops(&["root".to_owned()], Some(&before), &after);
        let encoded = serde_json::to_value(&ops).unwrap();
        assert_eq!(
            encoded,
            json!([
                { "op": "set", "path": ["root", "profile", "apiKeyEnv"], "value": "NEW" },
                { "op": "unset", "path": ["root", "profile", "stale"] }
            ])
        );
    }

    #[test]
    fn serialized_schema_rehydrates_union_literals() {
        let serialized = json!({
            "uid": 1,
            "refs": {
                "1": {
                    "uid": 1,
                    "type": "object",
                    "dict": { "api": 2 }
                },
                "2": {
                    "uid": 2,
                    "type": "union",
                    "list": [3, 4],
                    "meta": { "required": true }
                },
                "3": { "uid": 3, "type": "const", "value": "openai-completions" },
                "4": { "uid": 4, "type": "const", "value": "anthropic-messages" }
            }
        });
        let schema = NativeSchemaOps.rehydrate(&serialized);
        assert_eq!(schema["type"], "object");
        assert_eq!(
            schema["dict"]["api"]["list"][1]["value"],
            "anthropic-messages"
        );
        assert_eq!(
            NativeSchemaOps.validate(&schema, &json!({ "api": "openai-completions" })),
            None
        );
        assert!(NativeSchemaOps.validate(&schema, &json!({})).is_some());
    }

    #[test]
    fn path_operations_copy_array_and_object_spines() {
        let root = json!({ "providers": { "acme": { "models": [{ "id": "one" }] } } });
        let path = vec![
            "providers".to_owned(),
            "acme".to_owned(),
            "models".to_owned(),
            "0".to_owned(),
            "id".to_owned(),
        ];
        let changed = NativeSchemaOps
            .set_path(&root, &path, json!("two"))
            .unwrap();
        assert_eq!(changed["providers"]["acme"]["models"][0]["id"], "two");
        assert_eq!(root["providers"]["acme"]["models"][0]["id"], "one");
        let removed = NativeSchemaOps.delete_path(&changed, &path).unwrap();
        assert!(
            removed["providers"]["acme"]["models"][0]
                .get("id")
                .is_none()
        );
    }
}
