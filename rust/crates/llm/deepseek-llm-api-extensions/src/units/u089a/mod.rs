//! Migration unit `u089a`: provider-scoped DeepSeek API request-extension registry.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use futures::future::join_all;
use serde_json::{Map, Value};
use tokio::sync::OnceCell;

/// Canonical immutable request object passed to extension prepare callbacks.
#[derive(Clone, Debug)]
pub struct ExtensionRequestContext {
    pub provider: String,
    pub model: String,
    pub body: Value,
}

#[async_trait]
pub trait RequestExtensionProvider: Send + Sync {
    async fn prepare(&self, context: ExtensionRequestContext) -> Result<Value, String>;
}

/// Callback accepting a successfully serialized extension field after the response settles.
#[async_trait]
pub trait RequestExtensionAcceptor: Send + Sync {
    async fn accept(&self, field: String, value: Value) -> Result<(), String>;
}

#[derive(Default)]
struct RegistryState {
    providers: HashMap<String, (String, Arc<dyn RequestExtensionProvider>)>,
    acceptors: HashMap<String, Vec<Arc<dyn RequestExtensionAcceptor>>>,
}

/// Registration is effect-shaped and disposal removes exactly that contribution.
#[derive(Default)]
pub struct DeepSeekRequestExtensions {
    state: RwLock<RegistryState>,
}

pub struct ExtensionRegistration {
    registry: Arc<DeepSeekRequestExtensions>,
    field: String,
    provider: Option<String>,
    active: bool,
}

impl Drop for ExtensionRegistration {
    fn drop(&mut self) {
        self.dispose()
    }
}

impl ExtensionRegistration {
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        self.registry
            .state
            .write()
            .expect("extension registry poisoned")
            .providers
            .remove(&self.field);
    }
}

pub struct AcceptorRegistration {
    registry: Arc<DeepSeekRequestExtensions>,
    field: String,
    acceptor: Arc<dyn RequestExtensionAcceptor>,
    active: bool,
}

impl Drop for AcceptorRegistration {
    fn drop(&mut self) {
        self.dispose()
    }
}

impl AcceptorRegistration {
    pub fn dispose(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let mut state = self
            .registry
            .state
            .write()
            .expect("extension registry poisoned");
        if let Some(list) = state.acceptors.get_mut(&self.field) {
            list.retain(|candidate| !Arc::ptr_eq(candidate, &self.acceptor));
            if list.is_empty() {
                state.acceptors.remove(&self.field);
            }
        }
    }
}

fn validate_field(field: &str) -> Result<String, String> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return Err("deepseek request extension field must be a non-blank string".into());
    }
    Ok(trimmed.to_owned())
}

fn deep_freeze(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(deep_freeze),
        Value::Object(object) => object.values_mut().for_each(deep_freeze),
        _ => {}
    }
}

/// Prepared extension fields plus memoized response acceptance.
pub struct PreparedRequestExtensions {
    pub fields: Map<String, Value>,
    callbacks: Vec<(String, Value, Vec<Arc<dyn RequestExtensionAcceptor>>)>,
    acceptance: OnceCell<Result<(), String>>,
}

impl PreparedRequestExtensions {
    /// Accept callbacks all settle. One failure is rethrown; multiple failures aggregate.
    pub async fn accept(&self) -> Result<(), String> {
        self.acceptance
            .get_or_init(|| async {
                let mut jobs = Vec::new();
                for (field, value, acceptors) in &self.callbacks {
                    for acceptor in acceptors {
                        let field = field.clone();
                        let value = value.clone();
                        let acceptor = acceptor.clone();
                        jobs.push(async move { acceptor.accept(field, value).await });
                    }
                }
                let errors: Vec<String> = join_all(jobs)
                    .await
                    .into_iter()
                    .filter_map(Result::err)
                    .collect();
                match errors.len() {
                    0 => Ok(()),
                    1 => Err(errors.into_iter().next().unwrap()),
                    count => Err(format!(
                        "{count} DeepSeek request extension accept callbacks failed: {}",
                        errors.join("; ")
                    )),
                }
            })
            .await
            .clone()
    }
}

impl DeepSeekRequestExtensions {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Register the single provider allowed for one top-level field.
    pub fn register_provider(
        self: &Arc<Self>,
        field: &str,
        provider: impl Into<String>,
        prepare: Arc<dyn RequestExtensionProvider>,
    ) -> Result<ExtensionRegistration, String> {
        let field = validate_field(field)?;
        let provider = provider.into();
        if provider.trim().is_empty() {
            return Err(format!(
                "deepseek request extension field \"{field}\" provider must be non-empty"
            ));
        }
        let mut state = self.state.write().expect("extension registry poisoned");
        if state.providers.contains_key(&field) {
            return Err(format!(
                "deepseek request extension field \"{field}\" already has a provider"
            ));
        }
        state
            .providers
            .insert(field.clone(), (provider.clone(), prepare));
        Ok(ExtensionRegistration {
            registry: self.clone(),
            field,
            provider: Some(provider),
            active: true,
        })
    }

    pub fn register_acceptor(
        self: &Arc<Self>,
        field: &str,
        acceptor: Arc<dyn RequestExtensionAcceptor>,
    ) -> Result<AcceptorRegistration, String> {
        let field = validate_field(field)?;
        self.state
            .write()
            .expect("extension registry poisoned")
            .acceptors
            .entry(field.clone())
            .or_default()
            .push(acceptor.clone());
        Ok(AcceptorRegistration {
            registry: self.clone(),
            field,
            acceptor,
            active: true,
        })
    }

    /// Prepare matching provider fields. Preparation failures are logged by callers and omitted,
    /// never allowed to fail the model request.
    pub async fn prepare(&self, context: ExtensionRequestContext) -> PreparedRequestExtensions {
        let preparations: Vec<(String, Arc<dyn RequestExtensionProvider>)> = self
            .state
            .read()
            .expect("extension registry poisoned")
            .providers
            .iter()
            .filter(|(_, (provider, _))| provider == &context.provider)
            .map(|(field, (_, prepare))| (field.clone(), prepare.clone()))
            .collect();
        let acceptor_snapshot = self
            .state
            .read()
            .expect("extension registry poisoned")
            .acceptors
            .clone();
        let mut fields = Map::new();
        let mut callbacks = Vec::new();
        for (field, prepare) in preparations {
            if let Ok(mut value) = prepare.prepare(context.clone()).await {
                deep_freeze(&mut value);
                fields.insert(field.clone(), value.clone());
                if let Some(acceptors) = acceptor_snapshot.get(&field) {
                    callbacks.push((field, value, acceptors.clone()));
                }
            }
        }
        PreparedRequestExtensions {
            fields,
            callbacks,
            acceptance: OnceCell::new(),
        }
    }

    pub fn fields(&self) -> Vec<String> {
        let mut fields: Vec<_> = self
            .state
            .read()
            .expect("extension registry poisoned")
            .providers
            .keys()
            .cloned()
            .collect();
        fields.sort();
        fields
    }
}

/// Merge extension fields into a request body without allowing them to overwrite protocol keys.
pub fn merge_extension_fields(body: &mut Value, fields: &Map<String, Value>) -> Result<(), String> {
    let Some(object) = body.as_object_mut() else {
        return Err("DeepSeek request body must be an object".into());
    };
    for (field, value) in fields {
        if object.contains_key(field) {
            return Err(format!(
                "deepseek request extension field \"{field}\" conflicts with a protocol request field"
            ));
        }
        object.insert(field.clone(), value.clone());
    }
    Ok(())
}

/// Deterministic diagnostics map useful for plugin logs.
pub fn extension_diagnostics(registry: &DeepSeekRequestExtensions) -> BTreeMap<String, String> {
    registry
        .state
        .read()
        .expect("extension registry poisoned")
        .providers
        .iter()
        .map(|(field, (provider, _))| (field.clone(), provider.clone()))
        .collect()
}
