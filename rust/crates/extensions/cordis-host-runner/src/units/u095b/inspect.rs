//! Host registry for model-visible, read-only Cordis capability queries.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsh_prelude::tokio;

use super::json_schema::{validate_json_schema_value, validate_supported_json_schema};
use super::runtime::{AgentHandle, CancellationToken, EventSink, emit_json};
use crate::units::u095c::types::{
    CordisInspectFailureReason, CordisInspectMethodManifest, CordisInspectPlatform,
    CordisInspectProviderManifest, CordisInspectProviderView, CordisInspectQueryRequest,
    CordisInspectQueryResolution, CordisInspectQueryResolved, CordisInspectRequestId,
    CordisInspectResolveAck, JsonValue, SessionId,
};

/// Every typed inspect failure code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InspectErrorCode {
    #[serde(rename = "INSPECT_PROVIDER_NOT_FOUND")]
    ProviderNotFound,
    #[serde(rename = "INSPECT_METHOD_NOT_FOUND")]
    MethodNotFound,
    #[serde(rename = "INSPECT_TARGET_NOT_FOUND")]
    TargetNotFound,
    #[serde(rename = "INSPECT_INVALID_INPUT")]
    InvalidInput,
    #[serde(rename = "INSPECT_INVALID_OUTPUT")]
    InvalidOutput,
    #[serde(rename = "INSPECT_CLIENT_UNAVAILABLE")]
    ClientUnavailable,
    #[serde(rename = "INSPECT_TIMEOUT")]
    Timeout,
    #[serde(rename = "INSPECT_FAILED")]
    Failed,
}

/// Typed Cordis inspect query failure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct InspectError {
    pub message: String,
    pub code: InspectErrorCode,
}

impl InspectError {
    pub fn new(message: impl Into<String>, code: InspectErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

/// Failure returned by a Host provider before registry classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderQueryFailure {
    pub message: String,
    pub code: Option<InspectErrorCode>,
    pub cancellation: bool,
}

impl ProviderQueryFailure {
    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            cancellation: false,
        }
    }
    pub fn inspect(error: InspectError) -> Self {
        Self {
            message: error.message,
            code: Some(error.code),
            cancellation: false,
        }
    }
    pub fn cancelled(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            cancellation: true,
        }
    }
}

/// Public query failure: typed inspect errors plus caller cancellation, mirroring the
/// cancellation passthrough distinction in the TypeScript implementation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InspectQueryFailure {
    #[error("{0}")]
    Inspect(#[from] InspectError),
    #[error("This operation was aborted")]
    Cancelled,
}

/// Context supplied to a Host inspect query.
#[derive(Debug, Clone)]
pub struct HostCordisInspectQueryContext {
    pub signal: CancellationToken,
    pub agent: AgentHandle,
}

pub type ProviderQueryFuture =
    Pin<Box<dyn Future<Output = Result<JsonValue, ProviderQueryFailure>> + Send>>;
pub type ProviderQuery = Arc<
    dyn Fn(String, Option<JsonValue>, HostCordisInspectQueryContext) -> ProviderQueryFuture
        + Send
        + Sync,
>;

/// Local registration paired with its serializable manifest.
#[derive(Clone)]
pub struct HostCordisInspectProviderRegistration {
    pub manifest: CordisInspectProviderManifest,
    pub query: ProviderQuery,
}

impl std::fmt::Debug for HostCordisInspectProviderRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostCordisInspectProviderRegistration")
            .field("manifest", &self.manifest)
            .finish_non_exhaustive()
    }
}

struct PendingClientQuery {
    request: CordisInspectQueryRequest,
    method: CordisInspectMethodManifest,
    failure: Option<String>,
    settle: Option<tokio::sync::oneshot::Sender<CordisInspectQueryResolution>>,
}

pub type SharedCallback<T> = Arc<dyn Fn() -> T + Send + Sync>;

/// Registry and cross-page router behind the model-facing inspection tool.
pub struct CordisInspectRegistryService {
    providers: Arc<Mutex<Vec<(String, HostCordisInspectProviderRegistration)>>>,
    pending: Mutex<HashMap<CordisInspectRequestId, PendingClientQuery>>,
    client_manifest: Mutex<Option<Vec<CordisInspectProviderManifest>>>,
    next_request: AtomicU64,
    client_query_timeout_ms: u64,
    events: Arc<dyn EventSink>,
    client_available: SharedCallback<bool>,
}

impl std::fmt::Debug for CordisInspectRegistryService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CordisInspectRegistryService")
            .field("client_query_timeout_ms", &self.client_query_timeout_ms)
            .finish_non_exhaustive()
    }
}

impl CordisInspectRegistryService {
    pub fn new(
        client_query_timeout_ms: u64,
        events: Arc<dyn EventSink>,
        client_available: SharedCallback<bool>,
    ) -> Self {
        Self {
            providers: Arc::new(Mutex::new(Vec::new())),
            pending: Mutex::new(HashMap::new()),
            client_manifest: Mutex::new(None),
            next_request: AtomicU64::new(1),
            client_query_timeout_ms,
            events,
            client_available,
        }
    }

    /// Register one Host provider. The returned closure removes only this exact registration.
    pub fn register(
        &self,
        registration: HostCordisInspectProviderRegistration,
    ) -> Result<impl Fn() + Send + 'static, String> {
        let manifest = validate_manifest(&registration.manifest)?;
        let mut providers = self.providers.lock().expect("inspect providers poisoned");
        if providers.iter().any(|(id, _)| id == &manifest.id) {
            return Err(format!(
                "Host Cordis inspect provider \"{}\" is already registered",
                manifest.id
            ));
        }
        let id = manifest.id.clone();
        let stored = HostCordisInspectProviderRegistration {
            manifest,
            query: registration.query,
        };
        let stored_query = stored.query.clone();
        providers.push((id.clone(), stored));
        let registrations = self.providers_ptr();
        Ok(move || {
            let mut providers = registrations.lock().expect("inspect providers poisoned");
            if let Some(index) = providers.iter().position(|(candidate, registration)| {
                candidate == &id && Arc::ptr_eq(&registration.query, &stored_query)
            }) {
                providers.remove(index);
            }
        })
    }

    fn providers_ptr(&self) -> Arc<Mutex<Vec<(String, HostCordisInspectProviderRegistration)>>> {
        self.providers.clone()
    }

    /// Replace the mirrored Client provider directory.
    pub fn sync_client_manifest(
        &self,
        providers: &[CordisInspectProviderManifest],
    ) -> Result<(), String> {
        let mut validated = Vec::with_capacity(providers.len());
        for provider in providers {
            let manifest = validate_manifest(provider)?;
            if validated
                .iter()
                .any(|candidate: &CordisInspectProviderManifest| candidate.id == manifest.id)
            {
                return Err(format!(
                    "Client Cordis inspect manifest repeats provider \"{}\"",
                    manifest.id
                ));
            }
            validated.push(manifest);
        }
        *self
            .client_manifest
            .lock()
            .expect("inspect client manifest poisoned") = Some(validated);
        Ok(())
    }

    /// Complete known Host and Client provider directory, Host rows first.
    pub fn list(&self) -> Vec<CordisInspectProviderView> {
        let providers = self.providers.lock().expect("inspect providers poisoned");
        let mut rows = providers
            .iter()
            .map(|(_, registration)| {
                CordisInspectProviderView::new(
                    CordisInspectPlatform::Host,
                    registration.manifest.clone(),
                )
            })
            .collect::<Vec<_>>();
        drop(providers);
        if let Some(client) = self
            .client_manifest
            .lock()
            .expect("inspect client manifest poisoned")
            .clone()
        {
            rows.extend(client.into_iter().map(|manifest| {
                CordisInspectProviderView::new(CordisInspectPlatform::Client, manifest)
            }));
        }
        rows
    }

    /// Execute one provider query on its owning platform.
    pub async fn query(
        &self,
        platform: CordisInspectPlatform,
        provider_id: &str,
        method_name: &str,
        input: Option<JsonValue>,
        agent: AgentHandle,
        signal: CancellationToken,
    ) -> Result<JsonValue, InspectQueryFailure> {
        if platform == CordisInspectPlatform::Host {
            let registration = {
                self.providers
                    .lock()
                    .expect("inspect providers poisoned")
                    .iter()
                    .find(|(id, _)| id == provider_id)
                    .map(|(_, registration)| registration.clone())
            };
            let Some(registration) = registration else {
                return Err(InspectError::new(
                    format!("Host Cordis inspect provider \"{provider_id}\" is not registered"),
                    InspectErrorCode::ProviderNotFound,
                )
                .into());
            };
            let method = find_method(&registration.manifest, method_name)?;
            validate_input(platform, provider_id, &method, input.as_ref())?;
            if signal.is_aborted() {
                return Err(InspectQueryFailure::Cancelled);
            }
            let context = HostCordisInspectQueryContext {
                signal: signal.clone(),
                agent,
            };
            let data = (registration.query)(method_name.to_owned(), input, context)
                .await
                .map_err(|failure| {
                    if failure.cancellation {
                        InspectQueryFailure::Cancelled
                    } else if let Some(code) = failure.code {
                        InspectQueryFailure::Inspect(InspectError::new(failure.message, code))
                    } else {
                        InspectQueryFailure::Inspect(InspectError::new(
                            format!(
                                "Host Cordis inspect {provider_id}.{method_name} failed: {}",
                                failure.message
                            ),
                            InspectErrorCode::Failed,
                        ))
                    }
                })?;
            if signal.is_aborted() {
                return Err(InspectQueryFailure::Cancelled);
            }
            return Ok(validate_output(platform, provider_id, &method, data)?);
        }
        self.query_client(provider_id, method_name, input, agent, signal)
            .await
    }

    /// Accept the first valid Client response for a pending query. A failure is diagnostic-only;
    /// a later successful page may still settle the same query.
    pub fn resolve_client_query(
        &self,
        session_id: &SessionId,
        request_id: &CordisInspectRequestId,
        resolution: CordisInspectQueryResolution,
    ) -> CordisInspectResolveAck {
        let mut pending = self.pending.lock().expect("inspect pending poisoned");
        let Some(row) = pending.get_mut(request_id) else {
            return CordisInspectResolveAck { accepted: false };
        };
        if &row.request.agent_id != session_id {
            return CordisInspectResolveAck { accepted: false };
        }
        let data = match resolution {
            CordisInspectQueryResolution::Ok { data, .. } => match validate_output(
                CordisInspectPlatform::Client,
                &row.request.provider,
                &row.method,
                data,
            ) {
                Ok(data) => data,
                Err(error) => {
                    if row.failure.is_none() {
                        row.failure = Some(error.to_string());
                    }
                    return CordisInspectResolveAck { accepted: false };
                }
            },
            CordisInspectQueryResolution::Err {
                reason, message, ..
            } => {
                if row.failure.is_none() {
                    row.failure = Some(format!(
                        "{}: {}",
                        serde_json::to_string(&reason)
                            .unwrap_or_default()
                            .trim_matches('"'),
                        message
                    ));
                }
                return CordisInspectResolveAck { accepted: false };
            }
        };
        let settle = row.settle.take();
        let request_id = row.request.request_id.clone();
        pending.remove(&request_id);
        drop(pending);
        if let Some(settle) = settle {
            let _ = settle.send(CordisInspectQueryResolution::ok(data));
        }
        emit_json(
            self.events.as_ref(),
            "cordis/inspect-query-resolved",
            &CordisInspectQueryResolved { request_id },
        );
        CordisInspectResolveAck { accepted: true }
    }

    /// Dispose the registry, settling every pending Client query as unavailable.
    pub fn dispose(&self) {
        let rows = {
            let mut pending = self.pending.lock().expect("inspect pending poisoned");
            pending
                .drain()
                .map(|(id, mut row)| (id, row.settle.take()))
                .collect::<Vec<_>>()
        };
        for (request_id, settle) in rows {
            if let Some(settle) = settle {
                let _ = settle.send(CordisInspectQueryResolution::err(
                    CordisInspectFailureReason::Cancelled,
                    "Client inspect registry was disposed",
                ));
            }
            emit_json(
                self.events.as_ref(),
                "cordis/inspect-query-resolved",
                &CordisInspectQueryResolved { request_id },
            );
        }
    }

    async fn query_client(
        &self,
        provider_id: &str,
        method_name: &str,
        input: Option<JsonValue>,
        agent: AgentHandle,
        signal: CancellationToken,
    ) -> Result<JsonValue, InspectQueryFailure> {
        let provider = self
            .client_manifest
            .lock()
            .expect("inspect client manifest poisoned")
            .as_ref()
            .and_then(|providers| {
                providers
                    .iter()
                    .find(|provider| provider.id == provider_id)
                    .cloned()
            });
        let Some(provider) = provider else {
            return Err(InspectError::new(
                format!("Client Cordis inspect provider \"{provider_id}\" is not registered"),
                InspectErrorCode::ProviderNotFound,
            )
            .into());
        };
        let method = find_method(&provider, method_name)?;
        validate_input(
            CordisInspectPlatform::Client,
            provider_id,
            &method,
            input.as_ref(),
        )?;
        if signal.is_aborted() {
            return Err(InspectQueryFailure::Cancelled);
        }
        if !(self.client_available)() {
            return Err(InspectError::new(
                format!(
                    "Client inspect query {provider_id}.{method_name} has no connected Harness page. Open or reconnect the Harness page, then retry."
                ),
                InspectErrorCode::ClientUnavailable,
            )
            .into());
        }
        let number = self.next_request.fetch_add(1, Ordering::Relaxed);
        let request_id = CordisInspectRequestId::new(format!("inspect-{number}"));
        let request = CordisInspectQueryRequest {
            request_id: request_id.clone(),
            agent_id: agent.id.clone(),
            provider: provider_id.to_owned(),
            method: method_name.to_owned(),
            input,
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.pending
            .lock()
            .expect("inspect pending poisoned")
            .insert(
                request_id.clone(),
                PendingClientQuery {
                    request: request.clone(),
                    method: method.clone(),
                    failure: None,
                    settle: Some(tx),
                },
            );
        emit_json(self.events.as_ref(), "cordis/inspect-query", &request);
        let timeout = tokio::time::sleep(Duration::from_millis(self.client_query_timeout_ms));
        tokio::pin!(timeout);
        let resolution = tokio::select! {
            resolution = rx => resolution.map_err(|_| InspectQueryFailure::Cancelled)?,
            _ = signal.cancelled() => {
                self.settle_local(&request_id, CordisInspectQueryResolution::err(
                    CordisInspectFailureReason::Cancelled,
                    format!("Client inspect query {provider_id}.{method_name} was cancelled"),
                ));
                return Err(InspectQueryFailure::Cancelled);
            }
            _ = &mut timeout => {
                let failure = self.pending_failure(&request_id);
                let detail = failure.map_or_else(
                    || "Open or reconnect the Harness page, then retry.".to_owned(),
                    |failure| format!("Client failure: {failure}"),
                );
                self.settle_local(&request_id, CordisInspectQueryResolution::err(
                    CordisInspectFailureReason::ProviderError,
                    format!("Client inspect query {provider_id}.{method_name} timed out after {}ms. {detail}", self.client_query_timeout_ms),
                ));
                return Err(InspectError::new(
                    format!("{provider_id}.{method_name}: Client inspect query {provider_id}.{method_name} timed out after {}ms. {detail}", self.client_query_timeout_ms),
                    InspectErrorCode::Timeout,
                ).into());
            }
        };
        match resolution {
            CordisInspectQueryResolution::Ok { data, .. } => Ok(data),
            CordisInspectQueryResolution::Err {
                reason, message, ..
            } => {
                if signal.is_aborted() {
                    return Err(InspectQueryFailure::Cancelled);
                }
                let code = if reason == CordisInspectFailureReason::Cancelled {
                    InspectErrorCode::ClientUnavailable
                } else {
                    InspectErrorCode::Timeout
                };
                Err(
                    InspectError::new(format!("{provider_id}.{method_name}: {message}"), code)
                        .into(),
                )
            }
        }
    }

    fn pending_failure(&self, request_id: &CordisInspectRequestId) -> Option<String> {
        self.pending
            .lock()
            .expect("inspect pending poisoned")
            .get(request_id)
            .and_then(|row| row.failure.clone())
    }

    fn settle_local(
        &self,
        request_id: &CordisInspectRequestId,
        resolution: CordisInspectQueryResolution,
    ) {
        let settle = {
            let mut pending = self.pending.lock().expect("inspect pending poisoned");
            pending
                .remove(request_id)
                .and_then(|mut row| row.settle.take())
        };
        if let Some(settle) = settle {
            let _ = settle.send(resolution);
        }
        emit_json(
            self.events.as_ref(),
            "cordis/inspect-query-resolved",
            &CordisInspectQueryResolved {
                request_id: request_id.clone(),
            },
        );
    }
}

/// Validate and freeze-copy one manifest. Error strings match the TypeScript validation messages.
pub fn validate_manifest(
    manifest: &CordisInspectProviderManifest,
) -> Result<CordisInspectProviderManifest, String> {
    if manifest.id.trim().is_empty() {
        return Err("Cordis inspect provider id must not be empty".into());
    }
    if manifest.description.trim().is_empty() {
        return Err(format!(
            "Cordis inspect provider \"{}\" needs a description",
            manifest.id
        ));
    }
    let mut methods = Vec::with_capacity(manifest.methods.len());
    for method in &manifest.methods {
        if method.name.trim().is_empty() {
            return Err(format!(
                "Cordis inspect provider \"{}\" has an empty method name",
                manifest.id
            ));
        }
        if methods
            .iter()
            .any(|candidate: &CordisInspectMethodManifest| candidate.name == method.name)
        {
            return Err(format!(
                "Cordis inspect provider \"{}\" repeats method \"{}\"",
                manifest.id, method.name
            ));
        }
        if method.description.trim().is_empty() {
            return Err(format!(
                "Cordis inspect method {}.{} needs a description",
                manifest.id, method.name
            ));
        }
        for schema in [&method.input_schema, &method.output_schema] {
            let violations = validate_supported_json_schema(schema);
            if !violations.is_empty() {
                return Err(format!(
                    "unsupported JSON schema: {}",
                    violations.join("; ")
                ));
            }
        }
        methods.push(method.clone());
    }
    Ok(CordisInspectProviderManifest {
        id: manifest.id.clone(),
        description: manifest.description.clone(),
        methods,
    })
}

fn find_method(
    manifest: &CordisInspectProviderManifest,
    name: &str,
) -> Result<CordisInspectMethodManifest, InspectQueryFailure> {
    manifest
        .methods
        .iter()
        .find(|method| method.name == name)
        .cloned()
        .ok_or_else(|| {
            InspectError::new(
                format!(
                    "Cordis inspect provider \"{}\" has no method \"{name}\"",
                    manifest.id
                ),
                InspectErrorCode::MethodNotFound,
            )
            .into()
        })
}

fn validate_input(
    platform: CordisInspectPlatform,
    provider: &str,
    method: &CordisInspectMethodManifest,
    input: Option<&JsonValue>,
) -> Result<(), InspectQueryFailure> {
    let empty = Value::Object(serde_json::Map::new());
    let input = input.unwrap_or(&empty);
    let violations = validate_json_schema_value(&method.input_schema, input, "input");
    if violations.is_empty() {
        Ok(())
    } else {
        Err(InspectError::new(
            format!(
                "{} Cordis inspect {provider}.{} rejected input: {}",
                platform.label(),
                method.name,
                violations.join("; ")
            ),
            InspectErrorCode::InvalidInput,
        )
        .into())
    }
}

fn validate_output(
    platform: CordisInspectPlatform,
    provider: &str,
    method: &CordisInspectMethodManifest,
    data: JsonValue,
) -> Result<JsonValue, InspectQueryFailure> {
    let violations = validate_json_schema_value(&method.output_schema, &data, "output");
    if violations.is_empty() {
        Ok(data)
    } else {
        Err(InspectError::new(
            format!(
                "{} Cordis inspect {provider}.{} returned invalid output: {}",
                platform.label(),
                method.name,
                violations.join("; ")
            ),
            InspectErrorCode::InvalidOutput,
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u095b::runtime::RecordingEventSink;
    use serde_json::json;

    fn method() -> CordisInspectMethodManifest {
        CordisInspectMethodManifest {
            name: "read".into(),
            description: "read state".into(),
            input_schema: json!({"type":"object"}),
            output_schema: json!({"type":"object"}),
        }
    }

    fn manifest(id: &str) -> CordisInspectProviderManifest {
        CordisInspectProviderManifest {
            id: id.into(),
            description: "provider".into(),
            methods: vec![method()],
        }
    }

    fn service(available: bool) -> (CordisInspectRegistryService, Arc<RecordingEventSink>) {
        let events = Arc::new(RecordingEventSink::default());
        (
            CordisInspectRegistryService::new(5, events.clone(), Arc::new(move || available)),
            events,
        )
    }

    #[test]
    fn host_provider_registration_queries_and_disposes() {
        let runtime = dsh_prelude::tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let (service, _) = service(false);
            let dispose = service
                .register(HostCordisInspectProviderRegistration {
                    manifest: manifest("host-memory"),
                    query: Arc::new(|_method, _input, _context| -> ProviderQueryFuture {
                        Box::pin(async { Ok(json!({"answer": 42})) })
                    }),
                })
                .unwrap();
            assert_eq!(service.list()[0].id, "host-memory");
            let value = service
                .query(
                    CordisInspectPlatform::Host,
                    "host-memory",
                    "read",
                    None,
                    AgentHandle::new("S"),
                    CancellationToken::new(),
                )
                .await
                .unwrap();
            assert_eq!(value, json!({"answer": 42}));
            dispose();
            assert!(service.list().is_empty());
        });
    }

    #[test]
    fn unavailable_client_fails_before_dispatching() {
        let runtime = dsh_prelude::tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let (service, events) = service(false);
            service
                .sync_client_manifest(&[manifest("client-page")])
                .unwrap();
            let failure = service
                .query(
                    CordisInspectPlatform::Client,
                    "client-page",
                    "read",
                    None,
                    AgentHandle::new("S"),
                    CancellationToken::new(),
                )
                .await
                .unwrap_err();
            assert!(matches!(
                failure,
                InspectQueryFailure::Inspect(InspectError {
                    code: InspectErrorCode::ClientUnavailable,
                    ..
                })
            ));
            assert!(events.events().is_empty());
        });
    }
}
